//! Per-hunk resolution choices and rendering of the final file.

use std::collections::HashSet;

use crate::conflict::{ConflictFile, Hunk, Segment};
use crate::picks::{self, Change, Pick, SideDiff};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Resolution {
    #[default]
    Unresolved,
    /// Concatenate these sides, in this order.
    Sides(Vec<usize>),
    /// The base with individually picked lines of sides applied in place
    /// (see `picks.rs`).
    Picks(Vec<Pick>),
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
            Resolution::Sides(ids) => Some(join(ids.iter().map(|&i| hunk.sides[i].text.as_str()))),
            Resolution::Picks(p) => Some(join(
                picks::picked_lines(hunk, p).into_iter().map(|l| l.text),
            )),
            Resolution::Base(i) => Some(hunk.bases[*i].text.clone()),
            Resolution::Custom(t) => Some(t.clone()),
        }
    }
}

impl Resolution {
    /// Toggles `changes` of `side`: unpicks them if all are picked, else
    /// picks the missing ones. Taking a single side whole counts as having
    /// picked all its changes, so lines can be added to or dropped from it.
    /// Returns `None` if this hunk doesn't support picking lines.
    pub fn toggle_picks(&self, hunk: &Hunk, side: usize, changes: &[Change]) -> Option<Resolution> {
        picks::common_base(hunk)?;
        let mut current = self.picks(hunk).unwrap_or_default();
        let wanted: Vec<Pick> = changes
            .iter()
            .map(|&change| Pick { side, change })
            .collect();
        if !wanted.is_empty() && wanted.iter().all(|p| current.contains(p)) {
            current.retain(|p| !wanted.contains(p));
        } else {
            for p in wanted {
                if !current.contains(&p) {
                    current.push(p);
                }
            }
        }
        Some(if current.is_empty() {
            Resolution::Unresolved
        } else if let Some(side) = picks::as_whole_side(hunk, &current) {
            Resolution::Sides(vec![side])
        } else {
            Resolution::Picks(current)
        })
    }

    /// The picked changes, if this resolution can be expressed as picks
    /// (taking one side whole is all of that side's changes).
    pub fn picks(&self, hunk: &Hunk) -> Option<Vec<Pick>> {
        match self {
            Resolution::Picks(p) => Some(p.clone()),
            Resolution::Sides(ids) if ids.len() == 1 => picks::whole_side(hunk, ids[0]),
            _ => None,
        }
    }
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
    /// The base line (without newline) this line replaces, when it's an
    /// edit of one rather than an added or untouched line.
    pub replaces: Option<String>,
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
    // Text, where it came from, and per line the base line it replaces
    // (empty if none do).
    let mut chunks: Vec<(String, Origin, Vec<Option<&str>>)> = Vec::new();
    for (i, seg) in file.segments.iter().enumerate() {
        match seg {
            Segment::Text(t) => {
                let origin = if edited_context.contains(&i) {
                    Origin::Edited
                } else {
                    Origin::Context
                };
                chunks.push((t.clone(), origin, Vec::new()))
            }
            Segment::Conflict(h) => {
                let hunk = h.index;
                match &resolutions[hunk] {
                    Resolution::Unresolved => {
                        chunks.push((h.raw.clone(), Origin::Unresolved { hunk }, Vec::new()))
                    }
                    Resolution::Sides(ids) => {
                        for &side in ids {
                            let text = &h.sides[side].text;
                            let diff = SideDiff::new(picks::side_base(h, side), text);
                            // Lines the side didn't change read as base, as
                            // they do when picking lines.
                            for (s, line) in text.split_inclusive('\n').enumerate() {
                                let origin = if diff.is_changed(s) {
                                    Origin::Side { hunk, side }
                                } else {
                                    Origin::Base { hunk }
                                };
                                chunks.push((line.to_string(), origin, vec![diff.replaced(s)]));
                            }
                        }
                    }
                    Resolution::Picks(p) => {
                        for line in picks::picked_lines(h, p) {
                            let origin = match line.side {
                                Some(side) => Origin::Side { hunk, side },
                                None => Origin::Base { hunk },
                            };
                            chunks.push((line.text.to_string(), origin, vec![line.replaces]));
                        }
                    }
                    Resolution::Base(i) => {
                        chunks.push((h.bases[*i].text.clone(), Origin::Base { hunk }, Vec::new()))
                    }
                    Resolution::Custom(t) => {
                        chunks.push((t.clone(), Origin::Custom { hunk }, Vec::new()))
                    }
                }
            }
        }
    }

    let mut text = String::new();
    let mut lines = Vec::new();
    for (chunk, origin, replaces) in chunks {
        if chunk.is_empty() {
            continue;
        }
        if !text.is_empty() && !text.ends_with('\n') {
            // A previous piece ended without a newline but more follows.
            text.push('\n');
        }
        text.push_str(&chunk);
        for (k, l) in chunk.split_inclusive('\n').enumerate() {
            lines.push(Line {
                text: l.strip_suffix('\n').unwrap_or(l).to_string(),
                origin,
                replaces: replaces
                    .get(k)
                    .copied()
                    .flatten()
                    .map(|b| b.strip_suffix('\n').unwrap_or(b).to_string()),
            });
        }
    }
    Rendered { text, lines }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conflict::parse;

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
            &[Resolution::Sides(vec![2, 1]), Resolution::Sides(vec![0])],
            &HashSet::new(),
        );
        assert_eq!(r.text, "a\none\ntwo\nc\nd\ne-three\n");
        assert_eq!(r.lines[1].origin, Origin::Side { hunk: 0, side: 2 });
        assert_eq!(r.lines[2].origin, Origin::Side { hunk: 0, side: 1 });
        assert_eq!(r.lines[3].origin, Origin::Context);
    }

    #[test]
    fn unchanged_lines_of_a_taken_side_read_as_base() {
        let f = parse(include_str!("../tests/fixtures/deps.txt")).unwrap();
        let h = f.hunks().next().unwrap();
        // German bumps tokio and adds regex; anyhow, clap, serde are the base's.
        let german = 2;
        let r = render(&f, &[Resolution::Sides(vec![german])], &HashSet::new());
        let origins: Vec<_> = r
            .lines
            .iter()
            .filter(|l| l.origin.hunk() == Some(h.index))
            .map(|l| (l.text.split(' ').next().unwrap().to_string(), l.origin))
            .collect();
        let side = Origin::Side {
            hunk: 0,
            side: german,
        };
        let base = Origin::Base { hunk: 0 };
        assert_eq!(
            origins,
            [
                ("anyhow".into(), base),
                ("clap".into(), base),
                ("serde".into(), base),
                ("tokio".into(), side),
                ("regex".into(), side),
            ]
        );
    }

    #[test]
    fn edited_lines_know_the_base_line_they_replace() {
        let f = parse(THREE_SIDED).unwrap();
        let r = render(
            &f,
            &[Resolution::Sides(vec![0]), Resolution::Sides(vec![2])],
            &HashSet::new(),
        );
        let replaced: Vec<_> = r.lines.iter().map(|l| l.replaces.as_deref()).collect();
        assert_eq!(r.text, "a\nthree\nc\nd\ne-one\n");
        assert_eq!(replaced, [None, Some("b"), None, None, Some("e")]);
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
        let r = render(&f, &[Resolution::Sides(vec![0, 1])], &HashSet::new());
        assert_eq!(r.text, "x\n<<<<<<< one\ny-one\n<<<<<<< two\ny-two");
    }

    #[test]
    fn partially_resolved_keeps_markers_parseable() {
        let f = parse(THREE_SIDED).unwrap();
        let r = render(
            &f,
            &[Resolution::Sides(vec![0]), Resolution::Unresolved],
            &HashSet::new(),
        );
        let again = parse(&r.text).unwrap();
        assert_eq!(again.hunk_count(), 1);
    }
}
