//! Parser for jj's `snapshot`-style conflict markers.
//!
//! ```text
//! <<<<<<< conflict 1 of 2
//! +++++++ qpnrztuu 2d1bfe66 "side three"
//! three
//! ------- ytrrtszr 015d18a6 "base"
//! b
//! +++++++ vopvpxqu 96a62c79 "side two"
//! two
//! >>>>>>> conflict 1 of 2 ends
//! ```
//!
//! Sides (`+`) and bases (`-`) alternate; an N-sided conflict has N sides and
//! N-1 bases. jj lengthens every marker of a hunk (e.g. to 11 chars) when the
//! content itself contains marker-like lines, so the marker length is taken
//! from the opening `<` line.

const MIN_MARKER_LEN: usize = 7;
const NO_EOL_SUFFIX: &str = " (no terminating newline)";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    pub change_id: Option<String>,
    pub commit_id: Option<String>,
    /// First line of the commit description (or the raw label if it could not be parsed).
    pub summary: String,
}

impl Label {
    fn parse(raw: &str) -> Label {
        let fallback = || Label {
            change_id: None,
            commit_id: None,
            summary: raw.to_string(),
        };
        let mut parts = raw.splitn(3, ' ');
        let (Some(change), Some(commit), Some(rest)) = (parts.next(), parts.next(), parts.next())
        else {
            return fallback();
        };
        let is_id = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric());
        if !is_id(change) || !is_id(commit) || rest.len() < 2 {
            return fallback();
        }
        let Some(summary) = rest.strip_prefix('"').and_then(|r| r.strip_suffix('"')) else {
            return fallback();
        };
        Label {
            change_id: Some(change.to_string()),
            commit_id: Some(commit.to_string()),
            summary: summary.to_string(),
        }
    }

    /// Short human label, e.g. `qpnrztuu "side three"`.
    pub fn display(&self) -> String {
        match &self.change_id {
            Some(id) => format!("{id} \"{}\"", self.summary),
            None => self.summary.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Term {
    pub label: Label,
    /// Exact content of this term for the conflicted region, including the
    /// trailing newline unless the term ends the file without one.
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    /// 0-based position of this hunk among the file's conflicts.
    pub index: usize,
    pub sides: Vec<Term>,
    pub bases: Vec<Term>,
    /// The hunk exactly as jj printed it, markers included. Written back
    /// verbatim when a hunk is left unresolved so jj can re-parse it.
    pub raw: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Segment {
    Text(String),
    Conflict(Hunk),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictFile {
    pub segments: Vec<Segment>,
}

impl ConflictFile {
    pub fn hunks(&self) -> impl Iterator<Item = &Hunk> {
        self.segments.iter().filter_map(|s| match s {
            Segment::Conflict(h) => Some(h),
            Segment::Text(_) => None,
        })
    }

    pub fn hunk_count(&self) -> usize {
        self.hunks().count()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError(pub String);

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ParseError {}

/// Returns `(char, len, rest)` if `line` is a marker line made of at least
/// [`MIN_MARKER_LEN`] repetitions of one of `<>+-`, followed by a space or EOL.
fn marker(line: &str) -> Option<(char, usize, &str)> {
    let line = line.strip_suffix('\n').unwrap_or(line);
    let c = line.chars().next()?;
    if !matches!(c, '<' | '>' | '+' | '-') {
        return None;
    }
    let len = line.chars().take_while(|&x| x == c).count();
    if len < MIN_MARKER_LEN {
        return None;
    }
    let rest = &line[len..];
    if rest.is_empty() {
        return Some((c, len, ""));
    }
    rest.strip_prefix(' ').map(|r| (c, len, r))
}

pub fn parse(input: &str) -> Result<ConflictFile, ParseError> {
    let mut segments = Vec::new();
    let mut text = String::new();
    let mut lines = input.split_inclusive('\n').peekable();
    let mut index = 0;

    while let Some(line) = lines.next() {
        let Some(('<', len, rest)) = marker(line) else {
            text.push_str(line);
            continue;
        };
        if !rest.starts_with("conflict") {
            text.push_str(line);
            continue;
        }
        if !text.is_empty() {
            segments.push(Segment::Text(std::mem::take(&mut text)));
        }

        let mut raw = line.to_string();
        // (is_side, label, no_eol, text)
        let mut terms: Vec<(bool, Label, bool, String)> = Vec::new();
        let mut closed = false;
        for line in lines.by_ref() {
            raw.push_str(line);
            match marker(line) {
                Some(('>', l, _)) if l == len => {
                    closed = true;
                    break;
                }
                Some((c @ ('+' | '-'), l, label)) if l == len => {
                    let (label, no_eol) = match label.strip_suffix(NO_EOL_SUFFIX) {
                        Some(l) => (l, true),
                        None => (label, false),
                    };
                    terms.push((c == '+', Label::parse(label), no_eol, String::new()));
                }
                _ => match terms.last_mut() {
                    Some(t) => t.3.push_str(line),
                    None => {
                        return Err(ParseError(format!(
                            "conflict {} has content before its first side marker",
                            index + 1
                        )));
                    }
                },
            }
        }
        if !closed {
            return Err(ParseError(format!(
                "conflict {} is never closed",
                index + 1
            )));
        }

        let mut sides = Vec::new();
        let mut bases = Vec::new();
        for (is_side, label, no_eol, mut t) in terms {
            if no_eol && t.ends_with('\n') {
                t.pop();
            }
            let term = Term { label, text: t };
            if is_side {
                sides.push(term)
            } else {
                bases.push(term)
            }
        }
        if sides.len() < 2 {
            return Err(ParseError(format!(
                "conflict {} has {} side(s); expected snapshot-style markers",
                index + 1,
                sides.len()
            )));
        }
        segments.push(Segment::Conflict(Hunk {
            index,
            sides,
            bases,
            raw,
        }));
        index += 1;
    }
    if !text.is_empty() {
        segments.push(Segment::Text(text));
    }
    Ok(ConflictFile { segments })
}

#[cfg(test)]
mod tests {
    use super::*;

    const THREE_SIDED: &str = include_str!("../tests/fixtures/three_sided.txt");
    const NO_EOL: &str = include_str!("../tests/fixtures/no_eol_long_markers.txt");
    const DELETION: &str = include_str!("../tests/fixtures/deletion.txt");

    #[test]
    fn parses_three_sided_two_hunks() {
        let f = parse(THREE_SIDED).unwrap();
        assert_eq!(f.hunk_count(), 2);
        let h = f.hunks().next().unwrap();
        assert_eq!(h.sides.len(), 3);
        assert_eq!(h.bases.len(), 2);
        assert_eq!(h.sides[0].text, "three\n");
        assert_eq!(h.sides[1].text, "two\n");
        assert_eq!(h.sides[2].text, "one\n");
        assert_eq!(h.bases[0].text, "b\n");
        assert_eq!(
            h.sides[0].label,
            Label {
                change_id: Some("qpnrztuu".into()),
                commit_id: Some("2d1bfe66".into()),
                summary: "side three".into(),
            }
        );
        assert!(matches!(&f.segments[0], Segment::Text(t) if t == "a\n"));
        assert!(matches!(&f.segments[2], Segment::Text(t) if t == "c\nd\n"));
    }

    #[test]
    fn raw_round_trips() {
        for input in [THREE_SIDED, NO_EOL, DELETION] {
            let f = parse(input).unwrap();
            let joined: String = f
                .segments
                .iter()
                .map(|s| match s {
                    Segment::Text(t) => t.as_str(),
                    Segment::Conflict(h) => h.raw.as_str(),
                })
                .collect();
            assert_eq!(joined, input);
        }
    }

    #[test]
    fn long_markers_and_missing_newline() {
        let f = parse(NO_EOL).unwrap();
        let h = f.hunks().next().unwrap();
        assert_eq!(h.sides.len(), 3);
        // Content that looks like a 7-char marker is kept as content.
        assert_eq!(h.sides[0].text, "<<<<<<< one\ny-one");
        assert_eq!(h.bases[0].text, "<<<<<<< hi\ny");
        assert_eq!(h.sides[2].label.summary, "side three");
    }

    #[test]
    fn deleted_side_is_empty() {
        let f = parse(DELETION).unwrap();
        let h = f.hunks().next().unwrap();
        assert_eq!(h.sides[1].text, "");
        assert_eq!(h.sides[1].label.summary, "side two");
    }

    #[test]
    fn label_with_quotes_in_summary() {
        let l = Label::parse(r#"abc 123 "fix "quoted" thing""#);
        assert_eq!(l.summary, r#"fix "quoted" thing"#);
    }

    #[test]
    fn unparseable_label_falls_back_to_raw() {
        let l = Label::parse("something odd");
        assert_eq!(l.change_id, None);
        assert_eq!(l.summary, "something odd");
    }

    #[test]
    fn unclosed_conflict_is_an_error() {
        assert!(parse("<<<<<<< conflict 1 of 1\n+++++++ a b \"c\"\nx\n").is_err());
    }

    #[test]
    fn plain_file_has_no_hunks() {
        let f = parse("hello\n<<<<<<< not a conflict\n").unwrap();
        assert_eq!(f.hunk_count(), 0);
    }
}
