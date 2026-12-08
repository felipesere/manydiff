//! Picking individual changed lines from sides, placed where they belong.
//!
//! Every side is diffed against the hunk's base. Each added line gets an
//! anchor in the base: a line that replaces a base line (paired up in order
//! within a change) takes that line's place; any extra added lines go after
//! the change's base lines. Removed base lines that no added line replaces
//! can be picked on their own, meaning "apply this deletion".
//!
//! The result of a set of picks is the base, with every base line replaced
//! or deleted by a pick left out and every picked line placed at its anchor.
//! Lines from different sides anchored at the same spot go in the order
//! their sides were first picked there.

use std::collections::{HashMap, HashSet};

use similar::{Algorithm, DiffOp, capture_diff_slices};

use crate::conflict::Hunk;

/// One pickable change of one side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Pick {
    pub side: usize,
    pub change: Change,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Change {
    /// Add this line of the side.
    Add(usize),
    /// Delete this base line (one no added line replaces).
    Drop(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    Same,
    Added,
    Removed,
}

/// One row of a side's diff against the base.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row<'a> {
    pub kind: RowKind,
    /// The line, including its newline if it has one.
    pub text: &'a str,
    /// What picking this row does, if it can be picked on its own.
    pub change: Option<Change>,
    /// For a removed base line: the side line that replaces it, so the row
    /// counts as picked when that line is.
    pub replaced_by: Option<usize>,
}

#[derive(Debug, Clone, Copy)]
struct Anchor {
    /// Added lines go before this base line (or at the end if past it).
    gap: usize,
    replaces: Option<usize>,
}

/// A side diffed against the base, with an anchor for every added line.
pub struct SideDiff<'a> {
    pub rows: Vec<Row<'a>>,
    base_lines: Vec<&'a str>,
    side_lines: Vec<&'a str>,
    anchors: HashMap<usize, Anchor>,
}

impl<'a> SideDiff<'a> {
    pub fn new(base: &'a str, side: &'a str) -> SideDiff<'a> {
        let base_lines: Vec<&str> = base.split_inclusive('\n').collect();
        let side_lines: Vec<&str> = side.split_inclusive('\n').collect();
        let mut rows = Vec::new();
        let mut anchors = HashMap::new();
        // Pending change: base range and side range, merged across adjacent ops.
        let mut pending: Option<(usize, usize, usize, usize)> = None;
        let mut flush = |pending: &mut Option<(usize, usize, usize, usize)>,
                         rows: &mut Vec<Row<'a>>| {
            let Some((b0, b1, s0, s1)) = pending.take() else {
                return;
            };
            let paired = (b1 - b0).min(s1 - s0);
            for (i, &text) in base_lines[b0..b1].iter().enumerate() {
                let b = b0 + i;
                let replaced_by = (i < paired).then_some(s0 + i);
                rows.push(Row {
                    kind: RowKind::Removed,
                    text,
                    change: replaced_by.is_none().then_some(Change::Drop(b)),
                    replaced_by,
                });
            }
            for (i, &text) in side_lines[s0..s1].iter().enumerate() {
                let s = s0 + i;
                let anchor = if i < paired {
                    Anchor {
                        gap: b0 + i,
                        replaces: Some(b0 + i),
                    }
                } else {
                    Anchor {
                        gap: b1,
                        replaces: None,
                    }
                };
                anchors.insert(s, anchor);
                rows.push(Row {
                    kind: RowKind::Added,
                    text,
                    change: Some(Change::Add(s)),
                    replaced_by: None,
                });
            }
        };
        for op in capture_diff_slices(Algorithm::Myers, &base_lines, &side_lines) {
            let (b, s) = match op {
                DiffOp::Equal { new_index, len, .. } => {
                    flush(&mut pending, &mut rows);
                    for k in 0..len {
                        rows.push(Row {
                            kind: RowKind::Same,
                            text: side_lines[new_index + k],
                            change: None,
                            replaced_by: None,
                        });
                    }
                    continue;
                }
                DiffOp::Delete {
                    old_index,
                    old_len,
                    new_index,
                } => ((old_index, old_index + old_len), (new_index, new_index)),
                DiffOp::Insert {
                    old_index,
                    new_index,
                    new_len,
                } => ((old_index, old_index), (new_index, new_index + new_len)),
                DiffOp::Replace {
                    old_index,
                    old_len,
                    new_index,
                    new_len,
                } => (
                    (old_index, old_index + old_len),
                    (new_index, new_index + new_len),
                ),
            };
            pending = Some(match pending {
                None => (b.0, b.1, s.0, s.1),
                Some((b0, _, s0, _)) => (b0, b.1, s0, s.1),
            });
        }
        flush(&mut pending, &mut rows);
        SideDiff {
            rows,
            base_lines,
            side_lines,
            anchors,
        }
    }

    /// Whether side line `s` is a change (added or edited) rather than a
    /// line the base already has.
    pub fn is_changed(&self, s: usize) -> bool {
        self.anchors.contains_key(&s)
    }

    /// The base line that side line `s` replaces, if it's an edit of one
    /// rather than a new line.
    pub fn replaced(&self, s: usize) -> Option<&'a str> {
        let b = self.anchors.get(&s)?.replaces?;
        Some(self.base_lines[b])
    }

    /// Every pickable change: picking them all reproduces the side.
    pub fn all_changes(&self) -> Vec<Change> {
        self.rows.iter().filter_map(|r| r.change).collect()
    }
}

/// The base every side is diffed against, or `None` if the hunk's bases
/// differ (then lines can't be placed reliably and picking is disabled).
pub fn common_base(hunk: &Hunk) -> Option<&str> {
    let first = &hunk.bases.first()?.text;
    hunk.bases
        .iter()
        .all(|b| &b.text == first)
        .then_some(first.as_str())
}

/// The base side `k` is shown against: the common base if there is one,
/// else the base next to it in jj's conflict order.
pub fn side_base(hunk: &Hunk, k: usize) -> &str {
    common_base(hunk).unwrap_or_else(|| {
        let i = k.saturating_sub(1).min(hunk.bases.len().saturating_sub(1));
        hunk.bases.get(i).map_or("", |b| b.text.as_str())
    })
}

/// One line produced by a set of picks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PickedLine<'a> {
    pub text: &'a str,
    /// The side it came from (`None` for base lines).
    pub side: Option<usize>,
    /// The base line it replaces, if it's an edit of one.
    pub replaces: Option<&'a str>,
}

/// Each side of `hunk` diffed against the common base.
pub fn side_diffs(hunk: &Hunk) -> Option<Vec<SideDiff<'_>>> {
    let base = common_base(hunk)?;
    Some(
        hunk.sides
            .iter()
            .map(|s| SideDiff::new(base, &s.text))
            .collect(),
    )
}

/// The lines `picks` produce.
pub fn picked_lines<'a>(hunk: &'a Hunk, picks: &[Pick]) -> Vec<PickedLine<'a>> {
    let Some(diffs) = side_diffs(hunk) else {
        return Vec::new();
    };
    let base: Vec<&str> = hunk.bases[0].text.split_inclusive('\n').collect();
    let mut dropped = HashSet::new();
    // (gap, side, side line, pick index)
    let mut inserts: Vec<(usize, usize, usize, usize)> = Vec::new();
    for (i, p) in picks.iter().enumerate() {
        let Some(d) = diffs.get(p.side) else { continue };
        match p.change {
            Change::Drop(b) => {
                dropped.insert(b);
            }
            Change::Add(s) => {
                let Some(a) = d.anchors.get(&s) else { continue };
                if let Some(r) = a.replaces {
                    dropped.insert(r);
                }
                inserts.push((a.gap, p.side, s, i));
            }
        }
    }
    // Sides sharing a spot go in the order they were first picked there.
    let mut first: HashMap<(usize, usize), usize> = HashMap::new();
    for &(gap, side, _, i) in &inserts {
        let e = first.entry((gap, side)).or_insert(i);
        *e = (*e).min(i);
    }
    inserts.sort_by_key(|&(gap, side, line, _)| (gap, first[&(gap, side)], line));

    let from_side = |side: usize, line: usize| PickedLine {
        text: diffs[side].side_lines[line],
        side: Some(side),
        replaces: diffs[side].replaced(line),
    };
    let mut out = Vec::new();
    let mut ins = inserts.iter().peekable();
    for g in 0..=base.len() {
        while let Some(&&(_, side, line, _)) = ins.peek().filter(|x| x.0 == g) {
            out.push(from_side(side, line));
            ins.next();
        }
        if g < base.len() && !dropped.contains(&g) {
            out.push(PickedLine {
                text: base[g],
                side: None,
                replaces: None,
            });
        }
    }
    // Anchors past the end of the base (shouldn't happen) still show up.
    for &(_, side, line, _) in ins {
        out.push(from_side(side, line));
    }
    out
}

/// The picks equivalent to taking whole `side`.
pub fn whole_side(hunk: &Hunk, side: usize) -> Option<Vec<Pick>> {
    let diffs = side_diffs(hunk)?;
    Some(
        diffs[side]
            .all_changes()
            .into_iter()
            .map(|change| Pick { side, change })
            .collect(),
    )
}

/// The one side `picks` take whole (all of its changes, nothing else).
pub fn as_whole_side(hunk: &Hunk, picks: &[Pick]) -> Option<usize> {
    let side = picks.first()?.side;
    let set: HashSet<_> = picks.iter().copied().collect();
    let whole: HashSet<_> = whole_side(hunk, side)?.into_iter().collect();
    (set == whole).then_some(side)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conflict::parse;
    use crate::resolution::Resolution;

    const DEPS: &str = include_str!("../tests/fixtures/deps.txt");
    const SPANISH: usize = 0;
    const FRENCH: usize = 1;
    const GERMAN: usize = 2;
    const ITALIAN: usize = 3;

    fn hunk() -> Hunk {
        parse(DEPS).unwrap().hunks().next().unwrap().clone()
    }

    /// The side line whose text starts with `prefix`.
    fn add(h: &Hunk, side: usize, prefix: &str) -> Change {
        let ix = h.sides[side]
            .text
            .lines()
            .position(|l| l.starts_with(prefix))
            .unwrap();
        Change::Add(ix)
    }

    fn pick(r: &Resolution, h: &Hunk, side: usize, prefix: &str) -> Resolution {
        r.toggle_picks(h, side, &[add(h, side, prefix)]).unwrap()
    }

    #[test]
    fn picked_lines_land_where_they_belong() {
        let h = hunk();
        let mut r = Resolution::Unresolved;
        // Deliberately out of file order.
        r = pick(&r, &h, GERMAN, "regex");
        r = pick(&r, &h, FRENCH, "serde");
        r = pick(&r, &h, SPANISH, "clap");
        r = pick(&r, &h, GERMAN, "tokio");
        r = pick(&r, &h, SPANISH, "anyhow");
        let Resolution::Picks(p) = &r else {
            panic!("{r:?}")
        };
        let lines = picked_lines(&h, p);
        let text: String = lines.iter().map(|l| l.text).collect();
        assert_eq!(
            text,
            "anyhow = \"1.0.80\"\nclap = \"4.4\"\nserde = \"1.0.190\"\ntokio = \"1.35\"\nregex = \"1.10\"\n"
        );
        let sides: Vec<_> = lines.iter().map(|l| l.side).collect();
        assert_eq!(
            sides,
            [
                Some(SPANISH),
                Some(SPANISH),
                Some(FRENCH),
                Some(GERMAN),
                Some(GERMAN)
            ]
        );
    }

    #[test]
    fn unpicked_lines_stay_as_base() {
        let h = hunk();
        let r = pick(&Resolution::Unresolved, &h, SPANISH, "clap");
        let text = r.text(&h).unwrap();
        assert_eq!(
            text,
            "anyhow = \"1.0.70\"\nclap = \"4.4\"\nserde = \"1.0.160\"\ntokio = \"1.28\"\n"
        );
        let Resolution::Picks(p) = &r else { panic!() };
        assert_eq!(picked_lines(&h, p)[0].side, None);
    }

    #[test]
    fn competing_lines_for_one_spot_go_in_pick_order() {
        let h = hunk();
        let r = pick(&Resolution::Unresolved, &h, ITALIAN, "anyhow");
        let r = pick(&r, &h, SPANISH, "anyhow");
        assert!(
            r.text(&h)
                .unwrap()
                .starts_with("anyhow = \"1.0.75\"\nanyhow = \"1.0.80\"\nclap = \"4.3\"\n")
        );
    }

    #[test]
    fn picking_a_line_again_unpicks_it() {
        let h = hunk();
        let r = pick(&Resolution::Unresolved, &h, FRENCH, "serde");
        let r = pick(&r, &h, FRENCH, "serde");
        assert_eq!(r, Resolution::Unresolved);
    }

    #[test]
    fn all_of_a_side_is_taking_it_and_taking_it_allows_adjustments() {
        let h = hunk();
        let r = pick(&Resolution::Unresolved, &h, GERMAN, "tokio");
        let r = pick(&r, &h, GERMAN, "regex");
        assert_eq!(r, Resolution::Sides(vec![GERMAN]));
        // Took German; also take the French serde bump.
        let r = pick(&r, &h, FRENCH, "serde");
        assert_eq!(
            r.text(&h).unwrap(),
            "anyhow = \"1.0.70\"\nclap = \"4.3\"\nserde = \"1.0.190\"\ntokio = \"1.35\"\nregex = \"1.10\"\n"
        );
    }

    #[test]
    fn deletions_without_a_replacement_are_picked_on_their_own() {
        let h = Hunk {
            index: 0,
            sides: vec![term("a\nc\n"), term("a\nb\nc\nd\n")],
            bases: vec![term("a\nb\nc\n")],
            raw: String::new(),
        };
        let d = SideDiff::new(&h.bases[0].text, &h.sides[0].text);
        let removed: Vec<_> = d
            .rows
            .iter()
            .filter(|r| r.kind == RowKind::Removed)
            .collect();
        assert_eq!(removed[0].change, Some(Change::Drop(1)));
        let r = Resolution::Unresolved
            .toggle_picks(&h, 1, &[Change::Add(3)])
            .unwrap()
            .toggle_picks(&h, 0, &[Change::Drop(1)])
            .unwrap();
        assert_eq!(r.text(&h).unwrap(), "a\nc\nd\n");
    }

    #[test]
    fn replaced_base_lines_follow_their_replacement() {
        let h = hunk();
        let d = SideDiff::new(&h.bases[0].text, &h.sides[GERMAN].text);
        let tokio_base = d.rows.iter().find(|r| r.kind == RowKind::Removed).unwrap();
        assert!(tokio_base.text.starts_with("tokio = \"1.28\""));
        assert_eq!(tokio_base.change, None);
        assert_eq!(
            Some(Change::Add(tokio_base.replaced_by.unwrap())),
            Some(add(&h, GERMAN, "tokio"))
        );
    }

    #[test]
    fn missing_final_newline_is_added_before_more_lines() {
        let h = Hunk {
            index: 0,
            sides: vec![term("x\ny-one"), term("x\ny")],
            bases: vec![term("x\ny")],
            raw: String::new(),
        };
        let r = Resolution::Unresolved
            .toggle_picks(&h, 0, &[Change::Add(1)])
            .unwrap();
        assert_eq!(r.text(&h).unwrap(), "x\ny-one");
    }

    #[test]
    fn differing_bases_disable_picking() {
        let mut h = hunk();
        h.bases[1].text = "something else\n".into();
        assert!(
            Resolution::Unresolved
                .toggle_picks(&h, 0, &[Change::Add(0)])
                .is_none()
        );
    }

    fn term(text: &str) -> crate::conflict::Term {
        crate::conflict::Term {
            label: crate::conflict::Label {
                change_id: None,
                commit_id: None,
                summary: String::new(),
            },
            text: text.into(),
        }
    }
}
