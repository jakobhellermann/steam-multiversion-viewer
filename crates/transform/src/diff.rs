// TODO(ai-review): review for style and correctness
//! Generic text-level diff helpers shared across formats.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::ops::Range;

use similar::ChangeTag;

use crate::structured::DiffSide;

/// One file's path on the base and on the target side of a diff; they differ where the two
/// manifests keep it under different folders (e.g. per-platform build folders).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffPaths {
    pub base: String,
    pub target: String,
}

impl DiffPaths {
    pub fn same(path: impl Into<String>) -> Self {
        let path = path.into();
        Self {
            base: path.clone(),
            target: path,
        }
    }
}

/// Unified diff in the exact wire format the `/file/structured-diff/
/// node` route returns: `target` on the `-` side, `base` on the `+`
/// side, three lines of context. Callers pass human-readable labels
/// (depot/manifest + creation date) that land in the `--- …` /
/// `+++ …` header — same shape as `/file/diff`.
pub fn unified_diff_text(base: &str, target: &str, base_label: &str, target_label: &str) -> String {
    unified_diff(base, target, base_label, target_label).text
}

/// [`unified_diff_text`] plus where each side's lines landed in it.
pub struct UnifiedDiff {
    pub text: String,
    /// `(side, line index)` → byte offset of that line's content in `text`.
    /// Context lines count as `base`.
    line_starts: HashMap<(DiffSide, usize), usize>,
}

impl UnifiedDiff {
    /// Move `range`, a byte range of `side`'s text, into [`Self::text`]; `None`
    /// if its line isn't shown (outside the hunks, or a context line on `target`).
    pub fn map_range(
        &self,
        side: DiffSide,
        side_text: &LineIndex,
        range: Range<usize>,
    ) -> Option<Range<usize>> {
        let (line, line_start) = side_text.line_of(range.start);
        let start = self.line_starts.get(&(side, line))? + (range.start - line_start);
        Some(start..start + range.len())
    }
}

/// Start offsets of a text's lines.
pub struct LineIndex(Vec<usize>);

impl LineIndex {
    pub fn new(text: &str) -> Self {
        let starts = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        LineIndex(starts)
    }

    /// Index and start offset of the line holding byte `offset`.
    fn line_of(&self, offset: usize) -> (usize, usize) {
        let line = self.0.partition_point(|&start| start <= offset) - 1;
        (line, self.0[line])
    }
}

/// Mirrors `similar`'s `UnifiedDiff` formatting while recording line origins.
pub fn unified_diff(base: &str, target: &str, base_label: &str, target_label: &str) -> UnifiedDiff {
    unified_diff_keyed(
        DiffInput::plain(base),
        DiffInput::plain(target),
        base_label,
        target_label,
    )
}

/// One side of a diff: the text shown, and the per-line keys lines are compared by.
#[derive(Clone, Copy)]
pub struct DiffInput<'a> {
    pub text: &'a str,
    /// Must have the same lines as `text`, each ending the same way.
    pub key: &'a str,
}

impl<'a> DiffInput<'a> {
    pub fn plain(text: &'a str) -> Self {
        DiffInput { text, key: text }
    }
}

/// [`unified_diff`] over the sides' keys, printing their texts; lines with equal keys are
/// context and show the base line.
#[tracing::instrument(skip_all)]
pub fn unified_diff_keyed(
    base: DiffInput<'_>,
    target: DiffInput<'_>,
    base_label: &str,
    target_label: &str,
) -> UnifiedDiff {
    fn side_lines(side: DiffInput<'_>) -> Vec<&str> {
        let lines: Vec<&str> = side.text.split_inclusive('\n').collect();
        assert_eq!(
            lines.len(),
            side.key.split_inclusive('\n').count(),
            "diff key must have the same lines as its text"
        );
        lines
    }
    let base_lines = side_lines(base);
    let target_lines = side_lines(target);
    let diff = similar::TextDiff::from_lines(target.key, base.key);
    let mut text = String::new();
    let mut line_starts = HashMap::new();
    for (i, hunk) in diff
        .unified_diff()
        .context_radius(3)
        .iter_hunks()
        .enumerate()
    {
        if i == 0 {
            writeln!(text, "--- {target_label}").expect("write to String");
            writeln!(text, "+++ {base_label}").expect("write to String");
        }
        writeln!(text, "{}", hunk.header()).expect("write to String");
        for change in hunk.iter_changes() {
            write!(text, "{}", change.tag()).expect("write to String");
            let (side, line) = match change.tag() {
                ChangeTag::Delete => (
                    DiffSide::Target,
                    change.old_index().expect("a deletion has an old line"),
                ),
                ChangeTag::Insert | ChangeTag::Equal => (
                    DiffSide::Base,
                    change
                        .new_index()
                        .expect("an insertion or context has a new line"),
                ),
            };
            line_starts.insert((side, line), text.len());
            let lines = match side {
                DiffSide::Base => &base_lines,
                DiffSide::Target => &target_lines,
            };
            text.push_str(lines[line]);
            if !diff.newline_terminated() {
                text.push('\n');
            } else if change.missing_newline() {
                text.push_str("\n\\ No newline at end of file\n");
            }
        }
    }
    UnifiedDiff { text, line_starts }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_similars_formatting() {
        let target = "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk";
        let base = "a\nB\nc\nd\ne\nf\ng\nh\ni\nJ\nk\nl\n";
        let expected = similar::TextDiff::from_lines(target, base)
            .unified_diff()
            .context_radius(3)
            .header("t", "b")
            .to_string();
        assert_eq!(unified_diff(base, target, "b", "t").text, expected);
    }

    #[test]
    fn keyed_diff_compares_keys_and_prints_each_sides_text() {
        let base = DiffInput {
            text: "ref 1\nref 2\nnew\n",
            key: "ref\nref\nnew\n",
        };
        let target = DiffInput {
            text: "ref 7\nref 8\nold\n",
            key: "ref\nref\nold\n",
        };
        let diff = unified_diff_keyed(base, target, "b", "t");
        assert_eq!(
            diff.text,
            "--- t\n+++ b\n@@ -1,3 +1,3 @@\n ref 1\n ref 2\n-old\n+new\n"
        );
        let at = |side, input: DiffInput<'_>, word: &str| {
            let start = input.text.find(word).unwrap();
            let range =
                diff.map_range(side, &LineIndex::new(input.text), start..start + word.len())?;
            Some(diff.text[range].to_string())
        };
        assert_eq!(at(DiffSide::Base, base, "ref 2"), Some("ref 2".to_string()));
        assert_eq!(at(DiffSide::Target, target, "old"), Some("old".to_string()));
        assert_eq!(at(DiffSide::Target, target, "ref 8"), None);
    }

    #[test]
    fn keyed_diff_without_changes_is_empty() {
        let base = DiffInput {
            text: "ref 1\n",
            key: "ref\n",
        };
        let target = DiffInput {
            text: "ref 7\n",
            key: "ref\n",
        };
        assert_eq!(unified_diff_keyed(base, target, "b", "t").text, "");
    }

    #[test]
    fn maps_side_ranges_onto_their_diff_lines() {
        let target = "keep Foo\nold Bar\n";
        let base = "keep Foo\nnew Baz\n";
        let diff = unified_diff(base, target, "b", "t");
        assert_eq!(
            diff.text,
            "--- t\n+++ b\n@@ -1,2 +1,2 @@\n keep Foo\n-old Bar\n+new Baz\n"
        );
        let at = |side, text: &str, word: &str| {
            let start = text.find(word).unwrap();
            let range = diff.map_range(side, &LineIndex::new(text), start..start + word.len())?;
            Some(diff.text[range].to_string())
        };
        assert_eq!(at(DiffSide::Base, base, "Foo"), Some("Foo".to_string()));
        assert_eq!(at(DiffSide::Base, base, "Baz"), Some("Baz".to_string()));
        assert_eq!(at(DiffSide::Target, target, "Bar"), Some("Bar".to_string()));
        assert_eq!(at(DiffSide::Target, target, "Foo"), None);
    }
}
