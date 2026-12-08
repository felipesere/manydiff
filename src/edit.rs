//! Editing the whole result file, mapped back onto per-segment state.
//!
//! The result is a concatenation of segments: unconflicted text and one piece
//! per conflict (its chosen text, or its markers while unresolved). After an
//! edit we line-diff old vs new result and hand every new line to the segment
//! its old counterpart came from. A conflict whose text changed becomes
//! `Resolution::Custom`; changed unconflicted text is stored in place.
//! That keeps "stage sides, then tweak on top, then stage more" working:
//! later choices for other conflicts never clobber earlier edits.

use similar::{Algorithm, DiffOp, capture_diff_slices};

use crate::conflict::Segment;
use crate::model::FileState;
use crate::resolution::Resolution;

/// The current text of every segment, normalised the same way `render`
/// joins them (a missing newline is added before any following text).
pub fn segment_texts(file: &FileState) -> Vec<String> {
    let mut texts: Vec<String> = file
        .conflict
        .segments
        .iter()
        .map(|s| match s {
            Segment::Text(t) => t.clone(),
            Segment::Conflict(h) => file.resolutions[h.index]
                .text(h)
                .unwrap_or_else(|| h.raw.clone()),
        })
        .collect();
    for i in 0..texts.len() {
        let more_follows = texts[i + 1..].iter().any(|t| !t.is_empty());
        if !texts[i].is_empty() && !texts[i].ends_with('\n') && more_follows {
            texts[i].push('\n');
        }
    }
    texts
}

/// Splits `new_text` into per-segment texts, given the old per-segment texts.
pub fn redistribute(old: &[String], is_conflict: &[bool], new_text: &str) -> Vec<String> {
    let mut old_lines: Vec<&str> = Vec::new();
    let mut seg_of: Vec<usize> = Vec::new();
    for (i, t) in old.iter().enumerate() {
        for l in t.split_inclusive('\n') {
            old_lines.push(l);
            seg_of.push(i);
        }
    }
    let new_lines: Vec<&str> = new_text.split_inclusive('\n').collect();
    let mut out = vec![String::new(); old.len()];
    if old.is_empty() {
        return out;
    }

    // Where do lines inserted before old line `at` go?
    let insert_target = |at: usize| -> usize {
        let prev = at.checked_sub(1).map(|i| seg_of[i]);
        let next = seg_of.get(at).copied();
        // An empty conflict between the neighbours (e.g. resolved to nothing)
        // is the most likely target.
        let lo = prev.map_or(0, |p| p + 1);
        let hi = next.unwrap_or(old.len());
        if let Some(empty) = (lo..hi).find(|&s| is_conflict[s]) {
            return empty;
        }
        match (prev, next) {
            (Some(p), Some(n)) if !is_conflict[p] && is_conflict[n] => n,
            (Some(p), _) => p,
            (None, Some(n)) => n,
            (None, None) => (0..old.len()).find(|&s| is_conflict[s]).unwrap_or(0),
        }
    };

    for op in capture_diff_slices(Algorithm::Myers, &old_lines, &new_lines) {
        match op {
            DiffOp::Equal {
                old_index,
                new_index,
                len,
            } => {
                for k in 0..len {
                    out[seg_of[old_index + k]].push_str(new_lines[new_index + k]);
                }
            }
            DiffOp::Delete { .. } => {}
            DiffOp::Insert {
                old_index,
                new_index,
                new_len,
            } => {
                let target = insert_target(old_index);
                for k in 0..new_len {
                    out[target].push_str(new_lines[new_index + k]);
                }
            }
            DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => {
                for k in 0..new_len {
                    let o = old_index + k.min(old_len - 1);
                    out[seg_of[o]].push_str(new_lines[new_index + k]);
                }
            }
        }
    }
    out
}

/// Applies a full-result edit to `file`. Returns whether anything changed.
pub fn apply_result_edit(file: &mut FileState, new_text: &str) -> bool {
    let old = segment_texts(file);
    let is_conflict: Vec<bool> = file
        .conflict
        .segments
        .iter()
        .map(|s| matches!(s, Segment::Conflict(_)))
        .collect();
    let new = redistribute(&old, &is_conflict, new_text);
    let mut changed = false;
    for (i, text) in new.into_iter().enumerate() {
        if text == old[i] {
            continue;
        }
        changed = true;
        match &mut file.conflict.segments[i] {
            Segment::Text(t) => {
                *t = text;
                file.edited_context.insert(i);
            }
            Segment::Conflict(h) => {
                file.resolutions[h.index] = if text == h.raw {
                    Resolution::Unresolved
                } else {
                    Resolution::Custom(text)
                };
            }
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conflict::parse;

    const THREE_SIDED: &str = include_str!("../tests/fixtures/three_sided.txt");

    fn file(resolutions: Vec<Resolution>) -> FileState {
        FileState::for_test(parse(THREE_SIDED).unwrap(), resolutions)
    }

    #[test]
    fn segment_texts_concatenate_to_render() {
        let f = file(vec![Resolution::Sides(vec![0]), Resolution::Unresolved]);
        assert_eq!(segment_texts(&f).concat(), f.render().text);
    }

    #[test]
    fn no_op_changes_nothing() {
        let mut f = file(vec![
            Resolution::Sides(vec![0, 1]),
            Resolution::Sides(vec![2]),
        ]);
        let text = f.render().text;
        assert!(!apply_result_edit(&mut f, &text));
    }

    #[test]
    fn tweak_on_top_of_staged_hunk() {
        // a / three,two / c / d / e-one
        let mut f = file(vec![
            Resolution::Sides(vec![0, 1]),
            Resolution::Sides(vec![2]),
        ]);
        let edited = f.render().text.replace("two\n", "two (tweaked)\n");
        assert!(apply_result_edit(&mut f, &edited));
        assert_eq!(
            f.resolutions[0],
            Resolution::Custom("three\ntwo (tweaked)\n".into())
        );
        assert_eq!(f.resolutions[1], Resolution::Sides(vec![2]));
        assert!(f.edited_context.is_empty());
        assert_eq!(f.render().text, edited);
    }

    #[test]
    fn editing_first_line_of_hunk_stays_in_hunk() {
        let mut f = file(vec![Resolution::Sides(vec![0]), Resolution::Sides(vec![0])]);
        let edited = f.render().text.replace("three\n", "THREE\n");
        apply_result_edit(&mut f, &edited);
        assert_eq!(f.resolutions[0], Resolution::Custom("THREE\n".into()));
        assert!(f.edited_context.is_empty());
    }

    #[test]
    fn context_edit_is_kept_and_marked() {
        let mut f = file(vec![Resolution::Sides(vec![0]), Resolution::Sides(vec![0])]);
        let edited = f.render().text.replace("c\n", "c changed\n");
        apply_result_edit(&mut f, &edited);
        assert_eq!(f.resolutions[0], Resolution::Sides(vec![0]));
        assert_eq!(f.edited_context.len(), 1);
        assert_eq!(f.render().text, edited);
        // A later choice for another hunk keeps the context edit.
        f.resolutions[1] = Resolution::Sides(vec![1]);
        assert!(f.render().text.contains("c changed\n"));
    }

    #[test]
    fn line_appended_after_hunk_joins_the_hunk() {
        let mut f = file(vec![Resolution::Sides(vec![0]), Resolution::Sides(vec![0])]);
        let edited = f.render().text.replace("three\nc\n", "three\nextra\nc\n");
        apply_result_edit(&mut f, &edited);
        assert_eq!(
            f.resolutions[0],
            Resolution::Custom("three\nextra\n".into())
        );
    }

    #[test]
    fn text_typed_where_an_empty_resolution_was() {
        let mut f = file(vec![
            Resolution::Custom(String::new()),
            Resolution::Sides(vec![0]),
        ]);
        let edited = f.render().text.replace("a\nc\n", "a\nnew\nc\n");
        apply_result_edit(&mut f, &edited);
        assert_eq!(f.resolutions[0], Resolution::Custom("new\n".into()));
    }

    #[test]
    fn resolving_markers_by_hand() {
        let mut f = file(vec![Resolution::Unresolved, Resolution::Sides(vec![0])]);
        let rendered = f.render().text;
        let h = f.conflict.hunks().next().unwrap().raw.clone();
        let edited = rendered.replace(&h, "merged\n");
        apply_result_edit(&mut f, &edited);
        assert_eq!(f.resolutions[0], Resolution::Custom("merged\n".into()));
    }
}
