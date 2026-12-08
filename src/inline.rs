//! What changed within an edited line, for highlighting.
//!
//! Lines are split into tokens (runs of word characters, runs of
//! whitespace, and single punctuation characters) and diffed token by
//! token, so `"1.0.70"` → `"1.0.80"` highlights just `70` / `80`.

use std::ops::Range;

use similar::{Algorithm, DiffOp, capture_diff_slices};

/// Byte ranges of `old` that were removed and of `new` that were inserted.
pub fn changed_ranges(old: &str, new: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let a = tokens(old);
    let b = tokens(new);
    let ta: Vec<&str> = a.iter().map(|r| &old[r.clone()]).collect();
    let tb: Vec<&str> = b.iter().map(|r| &new[r.clone()]).collect();
    let mut removed = Vec::new();
    let mut inserted = Vec::new();
    // Covering range of tokens `i..i + len`.
    let span = |toks: &[Range<usize>], i: usize, len: usize| toks[i].start..toks[i + len - 1].end;
    for op in capture_diff_slices(Algorithm::Myers, &ta, &tb) {
        match op {
            DiffOp::Equal { .. } => {}
            DiffOp::Delete {
                old_index, old_len, ..
            } => push(&mut removed, span(&a, old_index, old_len)),
            DiffOp::Insert {
                new_index, new_len, ..
            } => push(&mut inserted, span(&b, new_index, new_len)),
            DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => {
                push(&mut removed, span(&a, old_index, old_len));
                push(&mut inserted, span(&b, new_index, new_len));
            }
        }
    }
    (removed, inserted)
}

/// Appends `r`, merging it into the previous range if they touch.
fn push(ranges: &mut Vec<Range<usize>>, r: Range<usize>) {
    match ranges.last_mut() {
        Some(last) if last.end == r.start => last.end = r.end,
        _ => ranges.push(r),
    }
}

fn tokens(s: &str) -> Vec<Range<usize>> {
    #[derive(PartialEq)]
    enum Class {
        Word,
        Space,
        Other,
    }
    let class = |c: char| {
        if c.is_alphanumeric() || c == '_' {
            Class::Word
        } else if c.is_whitespace() {
            Class::Space
        } else {
            Class::Other
        }
    };
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut prev: Option<Class> = None;
    for (i, c) in s.char_indices() {
        let k = class(c);
        let extend = prev.as_ref().is_some_and(|p| *p == k && k != Class::Other);
        match out.last_mut() {
            Some(last) if extend => last.end = i + c.len_utf8(),
            _ => out.push(i..i + c.len_utf8()),
        }
        prev = Some(k);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(s: &str, ranges: &[Range<usize>]) -> Vec<String> {
        ranges.iter().map(|r| s[r.clone()].to_string()).collect()
    }

    #[test]
    fn only_the_changed_token_is_highlighted() {
        let (old, new) = (r#"anyhow = "1.0.70""#, r#"anyhow = "1.0.80""#);
        let (rem, ins) = changed_ranges(old, new);
        assert_eq!(show(old, &rem), ["70"]);
        assert_eq!(show(new, &ins), ["80"]);
    }

    #[test]
    fn adjacent_changes_merge_and_pure_insertions_have_no_removal() {
        let (old, new) = ("let x = f(a);", "let x = f(a, b.c);");
        let (rem, ins) = changed_ranges(old, new);
        assert!(rem.is_empty());
        assert_eq!(show(new, &ins), [", b.c"]);
    }

    #[test]
    fn identical_lines_have_no_changes() {
        assert_eq!(changed_ranges("same", "same"), (vec![], vec![]));
    }

    #[test]
    fn multibyte_text_keeps_char_boundaries() {
        let (old, new) = ("café = 1", "café = 2");
        let (rem, ins) = changed_ranges(old, new);
        assert_eq!(show(old, &rem), ["1"]);
        assert_eq!(show(new, &ins), ["2"]);
    }
}
