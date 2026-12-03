//! Per-hunk resolution choices and rendering of the final file.

use std::collections::HashSet;
use std::ops::Range;

use crate::conflict::{ConflictFile, Hunk, Segment};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Resolution {
    #[default]
    Unresolved,
    /// Concatenate these pieces of sides, in this order.
    Sides(Vec<Piece>),
    /// Take one of the base terms.
    Base(usize),
    /// Hand-written text.
    Custom(String),
}

impl Resolution {
    pub fn is_resolved(&self) -> bool {
        !matches!(self, Resolution::Unresolved)
    }

    /// Text this resolution produces for `hunk`, or `None` if unresolved.
    pub fn text(&self, hunk: &Hunk) -> Option<String> {
        match self {
            Resolution::Unresolved => None,
            Resolution::Sides(pieces) => Some(join(pieces.iter().map(|p| p.text(hunk)))),
            Resolution::Base(i) => Some(hunk.bases[*i].text.clone()),
            Resolution::Custom(t) => Some(t.clone()),
        }
    }
}

impl Resolution {
    /// Whole sides, in this order.
    pub fn sides(ids: &[usize]) -> Resolution {
        Resolution::Sides(ids.iter().map(|&s| Piece::whole(s)).collect())
    }

    /// Picks lines `range` of `side`, or unpicks them if all are already
    /// picked. Newly picked lines go at the end of the result, extending the
    /// last piece when they directly continue it.
    pub fn toggle_lines(&self, hunk: &Hunk, side: usize, range: Range<usize>) -> Resolution {
        let n = line_count(&hunk.sides[side].text);
        let range = range.start.min(n)..range.end.min(n);
        let mut pieces = match self {
            Resolution::Sides(p) => p.clone(),
            _ => Vec::new(),
        };
        let picked = |pieces: &[Piece], l: usize| {
            pieces
                .iter()
                .any(|p| p.side == side && p.range(n).contains(&l))
        };
        if !range.is_empty() && range.clone().all(|l| picked(&pieces, l)) {
            pieces = pieces
                .into_iter()
                .flat_map(|p| {
                    if p.side != side {
                        return vec![p];
                    }
                    let r = p.range(n);
                    [
                        r.start..range.start.clamp(r.start, r.end),
                        range.end.clamp(r.start, r.end)..r.end,
                    ]
                    .into_iter()
                    .filter(|r| !r.is_empty())
                    .map(|r| Piece {
                        side,
                        lines: Some(r),
                    })
                    .collect()
                })
                .collect();
        } else {
            for l in range {
                if picked(&pieces, l) {
                    continue;
                }
                match pieces.last_mut() {
                    Some(Piece {
                        side: s,
                        lines: Some(r),
                    }) if *s == side && r.end == l => r.end += 1,
                    _ => pieces.push(Piece {
                        side,
                        lines: Some(l..l + 1),
                    }),
                }
            }
        }
        for p in &mut pieces {
            if p.lines == Some(0..n) {
                p.lines = None;
            }
        }
        if pieces.is_empty() {
            Resolution::Unresolved
        } else {
            Resolution::Sides(pieces)
        }
    }
}

/// A run of lines from one side of a hunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    pub side: usize,
    /// Line range within the side; `None` is the whole side.
    pub lines: Option<Range<usize>>,
}

impl Piece {
    pub fn whole(side: usize) -> Piece {
        Piece { side, lines: None }
    }

    pub fn is_whole(&self) -> bool {
        self.lines.is_none()
    }

    /// The line range this piece covers, given the side has `n` lines.
    pub fn range(&self, n: usize) -> Range<usize> {
        match &self.lines {
            None => 0..n,
            Some(r) => r.start.min(n)..r.end.min(n),
        }
    }

    pub fn text<'a>(&self, hunk: &'a Hunk) -> &'a str {
        let text = hunk.sides[self.side].text.as_str();
        let Some(r) = &self.lines else { return text };
        // Byte offsets of the start of each line, plus the end.
        let mut starts: Vec<usize> = text
            .split_inclusive('\n')
            .scan(0, |o, l| {
                let s = *o;
                *o += l.len();
                Some(s)
            })
            .collect();
        starts.push(text.len());
        let n = starts.len() - 1;
        &text[starts[r.start.min(n)]..starts[r.end.min(n)]]
    }

    /// Short label: "2" for a whole side, "2:L3–5" for some of its lines.
    pub fn label(&self) -> String {
        match &self.lines {
            None => (self.side + 1).to_string(),
            Some(r) if r.len() == 1 => format!("{}:L{}", self.side + 1, r.start + 1),
            Some(r) => format!("{}:L{}–{}", self.side + 1, r.start + 1, r.end),
        }
    }
}

pub fn line_count(text: &str) -> usize {
    text.split_inclusive('\n').count()
}

/// Concatenates pieces, inserting a newline between them where a piece
/// lacks one (a side may end the file without a trailing newline).
fn join<'a>(pieces: impl Iterator<Item = &'a str>) -> String {
    let mut out = String::new();
    for p in pieces {
        if !out.is_empty() && !out.ends_with('\n') && !p.is_empty() {
            out.push('\n');
        }
        out.push_str(p);
    }
    out
}

/// Where a piece of rendered output came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// Unconflicted text.
    Context,
    /// Unconflicted text that was changed by hand.
    Edited,
    Side {
        hunk: usize,
        side: usize,
    },
    Base {
        hunk: usize,
    },
    Custom {
        hunk: usize,
    },
    /// Conflict markers kept because the hunk is unresolved.
    Unresolved {
        hunk: usize,
    },
}

impl Origin {
    pub fn hunk(&self) -> Option<usize> {
        match *self {
            Origin::Context | Origin::Edited => None,
            Origin::Side { hunk, .. }
            | Origin::Base { hunk }
            | Origin::Custom { hunk }
            | Origin::Unresolved { hunk } => Some(hunk),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub text: String,
    pub origin: Origin,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendered {
    pub text: String,
    pub lines: Vec<Line>,
}

/// `edited_context` holds indices of `Segment::Text`s changed by hand.
pub fn render(
    file: &ConflictFile,
    resolutions: &[Resolution],
    edited_context: &HashSet<usize>,
) -> Rendered {
    let mut chunks: Vec<(String, Origin)> = Vec::new();
    for (i, seg) in file.segments.iter().enumerate() {
        match seg {
            Segment::Text(t) => {
                let origin = if edited_context.contains(&i) {
                    Origin::Edited
                } else {
                    Origin::Context
                };
                chunks.push((t.clone(), origin))
            }
            Segment::Conflict(h) => {
                let hunk = h.index;
                match &resolutions[hunk] {
                    Resolution::Unresolved => {
                        chunks.push((h.raw.clone(), Origin::Unresolved { hunk }))
                    }
                    Resolution::Sides(pieces) => {
                        for p in pieces {
                            let side = p.side;
                            chunks.push((p.text(h).to_string(), Origin::Side { hunk, side }));
                        }
                    }
                    Resolution::Base(i) => {
                        chunks.push((h.bases[*i].text.clone(), Origin::Base { hunk }))
                    }
                    Resolution::Custom(t) => chunks.push((t.clone(), Origin::Custom { hunk })),
                }
            }
        }
    }

    let mut text = String::new();
    let mut lines = Vec::new();
    for (chunk, origin) in chunks {
        if chunk.is_empty() {
            continue;
        }
        if !text.is_empty() && !text.ends_with('\n') {
            // A previous piece ended without a newline but more follows.
            text.push('\n');
        }
        text.push_str(&chunk);
        for l in chunk.split_inclusive('\n') {
            lines.push(Line {
                text: l.strip_suffix('\n').unwrap_or(l).to_string(),
                origin,
            });
        }
    }
    Rendered { text, lines }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conflict::{ConflictFile, parse};

    const THREE_SIDED: &str = include_str!("../tests/fixtures/three_sided.txt");
    const NO_EOL: &str = include_str!("../tests/fixtures/no_eol_long_markers.txt");

    #[test]
    fn all_unresolved_round_trips() {
        for input in [THREE_SIDED, NO_EOL] {
            let f = parse(input).unwrap();
            let r = render(
                &f,
                &vec![Resolution::Unresolved; f.hunk_count()],
                &HashSet::new(),
            );
            assert_eq!(r.text, input);
            assert_eq!(parse(&r.text).unwrap(), f);
        }
    }

    #[test]
    fn take_and_combine_sides() {
        let f = parse(THREE_SIDED).unwrap();
        let r = render(
            &f,
            &[Resolution::sides(&[2, 1]), Resolution::sides(&[0])],
            &HashSet::new(),
        );
        assert_eq!(r.text, "a\none\ntwo\nc\nd\ne-three\n");
        assert_eq!(r.lines[1].origin, Origin::Side { hunk: 0, side: 2 });
        assert_eq!(r.lines[2].origin, Origin::Side { hunk: 0, side: 1 });
        assert_eq!(r.lines[3].origin, Origin::Context);
    }

    #[test]
    fn base_and_custom() {
        let f = parse(THREE_SIDED).unwrap();
        let r = render(
            &f,
            &[Resolution::Base(0), Resolution::Custom("merged\n".into())],
            &HashSet::new(),
        );
        assert_eq!(r.text, "a\nb\nc\nd\nmerged\n");
    }

    #[test]
    fn combining_sides_without_trailing_newline() {
        let f = parse(NO_EOL).unwrap();
        let r = render(&f, &[Resolution::sides(&[0, 1])], &HashSet::new());
        assert_eq!(r.text, "x\n<<<<<<< one\ny-one\n<<<<<<< two\ny-two");
    }

    const MULTI_LINE: &str = "top
<<<<<<< conflict 1 of 1
+++++++ aaaaaaaa 11111111 \"side a\"
a1
a2
a3
------- bbbbbbbb 22222222 \"base\"
b
+++++++ cccccccc 33333333 \"side c\"
c1
c2
>>>>>>> conflict 1 of 1 ends
bottom
";

    fn multi() -> (ConflictFile, Hunk) {
        let f = parse(MULTI_LINE).unwrap();
        let h = f.hunks().next().unwrap().clone();
        (f, h)
    }

    #[test]
    fn picked_lines_render_in_click_order_with_their_side() {
        let (f, h) = multi();
        let r = Resolution::Unresolved
            .toggle_lines(&h, 0, 1..2)
            .toggle_lines(&h, 1, 0..1)
            .toggle_lines(&h, 0, 0..1);
        let out = render(&f, &[r], &HashSet::new());
        assert_eq!(out.text, "top\na2\nc1\na1\nbottom\n");
        let origins: Vec<_> = out.lines.iter().map(|l| l.origin).collect();
        assert_eq!(
            origins[1..4],
            [
                Origin::Side { hunk: 0, side: 0 },
                Origin::Side { hunk: 0, side: 1 },
                Origin::Side { hunk: 0, side: 0 },
            ]
        );
    }

    #[test]
    fn consecutive_picks_extend_one_piece_and_full_range_is_whole() {
        let (_, h) = multi();
        let r = Resolution::Unresolved
            .toggle_lines(&h, 0, 0..1)
            .toggle_lines(&h, 0, 1..2);
        assert_eq!(
            r,
            Resolution::Sides(vec![Piece {
                side: 0,
                lines: Some(0..2)
            }])
        );
        assert_eq!(r.toggle_lines(&h, 0, 2..3), Resolution::sides(&[0]));
    }

    #[test]
    fn unpicking_a_line_splits_a_whole_side() {
        let (_, h) = multi();
        let r = Resolution::sides(&[0, 1]).toggle_lines(&h, 0, 1..2);
        assert_eq!(
            r,
            Resolution::Sides(vec![
                Piece {
                    side: 0,
                    lines: Some(0..1)
                },
                Piece {
                    side: 0,
                    lines: Some(2..3)
                },
                Piece::whole(1),
            ])
        );
        assert_eq!(r.text(&h).unwrap(), "a1\na3\nc1\nc2\n");
    }

    #[test]
    fn range_toggle_adds_missing_then_removes_all() {
        let (_, h) = multi();
        let r = Resolution::Unresolved.toggle_lines(&h, 0, 1..2);
        let r = r.toggle_lines(&h, 0, 0..3);
        // Line 2 was already picked, so only lines 1 and 3 are added.
        assert_eq!(r.text(&h).unwrap(), "a2\na1\na3\n");
        assert_eq!(r.toggle_lines(&h, 0, 0..3), Resolution::Unresolved);
    }

    #[test]
    fn picked_line_without_trailing_newline_gets_one_before_more() {
        let f = parse(NO_EOL).unwrap();
        let h = f.hunks().next().unwrap().clone();
        let r = Resolution::Unresolved
            .toggle_lines(&h, 0, 1..2)
            .toggle_lines(&h, 1, 0..2);
        assert_eq!(
            render(&f, &[r], &HashSet::new()).text,
            "x\ny-one\n<<<<<<< two\ny-two"
        );
    }

    #[test]
    fn partially_resolved_keeps_markers_parseable() {
        let f = parse(THREE_SIDED).unwrap();
        let r = render(
            &f,
            &[Resolution::sides(&[0]), Resolution::Unresolved],
            &HashSet::new(),
        );
        let again = parse(&r.text).unwrap();
        assert_eq!(again.hunk_count(), 1);
    }
}
