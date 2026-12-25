//! The changed lines of an edit, from a patch or from the text before and after.

use serde_json::Value;

use super::display::{field, text_field, text_of};

mod key {
    pub const TYPE: &str = "type";
    pub const PATH: &str = "path";
    pub const DIFF: &str = "diff";
    pub const PATCH: &str = "patch";
    pub const STRUCTURED_PATCH: &str = "structuredPatch";
    pub const OLD_TEXT: &str = "oldText";
    pub const NEW_TEXT: &str = "newText";
    pub const OLD_STRING: &str = "oldString";
    pub const NEW_STRING: &str = "newString";
    pub const OLD_START: &str = "oldStart";
    pub const NEW_START: &str = "newStart";
    pub const OLD_LINES: &str = "oldLines";
    pub const NEW_LINES: &str = "newLines";
    pub const LINES: &str = "lines";
}

const HUNK: &str = "@@";
const HUNK_START: &str = "@@ -";
const GIT_START: &str = "diff --git ";
const OLD_FILE: &str = "--- ";
const NEW_FILE: &str = "+++ ";
const NO_NEWLINE: &str = "\\ No newline at end of file\n";
/// Larger changes show the text before and after.
const CELL_LIMIT: usize = 1_000_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Diff {
    pub added: usize,
    pub removed: usize,
    /// The text is a patch.
    pub is_patch: bool,
    /// The change was too large to compare.
    pub is_too_large: bool,
}

impl Diff {
    pub const fn is_found(&self) -> bool {
        self.is_patch || self.is_too_large
    }

    /// "+3 -1"
    pub fn counts(&self) -> Option<String> {
        let known = self.is_patch && !self.is_too_large;
        known.then(|| format!("+{} -{}", self.added, self.removed))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Context,
    Added,
    Removed,
    Header,
}

pub fn line_kind(line: &str) -> Line {
    if [HUNK, GIT_START, NEW_FILE, OLD_FILE]
        .iter()
        .any(|start| line.starts_with(start))
    {
        Line::Header
    } else if line.starts_with('+') {
        Line::Added
    } else if line.starts_with('-') {
        Line::Removed
    } else {
        Line::Context
    }
}

fn is_patch(text: &str) -> bool {
    text.starts_with(GIT_START)
        || text.starts_with(HUNK_START)
        || (text.starts_with(OLD_FILE) && text.contains("\n@@ -"))
}

/// Append the diff of a value, if it has one.
pub fn read(out: &mut String, value: Option<&Value>, diff: &mut Diff) {
    let Some(value) = value else {
        return;
    };
    if let Some(values) = value.as_array() {
        for value in values {
            read(out, Some(value), diff);
        }
        return;
    }
    let object = Some(value);
    let patch = text_field(object, key::PATCH).or_else(|| text_of(value));
    let patch = patch.filter(|patch| is_patch(patch));
    let plain = || text_field(object, key::DIFF).filter(|diff| !diff.is_empty());
    if let Some(patch) = patch.or_else(plain) {
        append(out, patch, diff);
        return;
    }
    let hunks = field(object, key::STRUCTURED_PATCH).and_then(Value::as_array);
    if let Some(hunks) = hunks.filter(|hunks| !hunks.is_empty()) {
        for hunk in hunks {
            append_hunk(out, hunk, diff);
        }
        return;
    }
    let pair = |old, new| text_field(object, old).zip(text_field(object, new));
    // A diff of a new file has no old text.
    let is_new = text_field(object, key::TYPE) == Some(key::DIFF);
    let created = || {
        let text = text_field(object, key::NEW_TEXT).filter(|_| is_new)?;
        Some(("", text))
    };
    let texts = pair(key::OLD_TEXT, key::NEW_TEXT)
        .or_else(created)
        .or_else(|| pair(key::OLD_STRING, key::NEW_STRING));
    if let Some((old, new)) = texts {
        if diff.is_patch {
            out.push('\n');
        }
        if let Some(path) = text_field(object, key::PATH).filter(|_| old != new) {
            out.push_str(&format!("{OLD_FILE}{path}\n{NEW_FILE}{path}\n"));
        }
        compare(out, old, new, diff);
    }
}

fn append(out: &mut String, patch: &str, diff: &mut Diff) {
    if patch.is_empty() {
        return;
    }
    if diff.is_patch && !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    for line in patch.lines() {
        match line_kind(line) {
            Line::Added => diff.added += 1,
            Line::Removed => diff.removed += 1,
            Line::Context | Line::Header => {}
        }
    }
    diff.is_patch = true;
    out.push_str(patch);
}

fn append_hunk(out: &mut String, hunk: &Value, diff: &mut Diff) {
    let number = |key| field(Some(hunk), key)?.as_u64();
    let old = number(key::OLD_START).zip(number(key::OLD_LINES));
    let new = number(key::NEW_START).zip(number(key::NEW_LINES));
    let lines = field(Some(hunk), key::LINES).and_then(Value::as_array);
    let (Some(old), Some(new), Some(lines)) = (old, new, lines) else {
        return;
    };
    out.push_str(&header(old, new));
    diff.is_patch = true;
    for line in lines.iter().filter_map(Value::as_str) {
        out.push_str(line);
        out.push('\n');
        diff.added += usize::from(line.starts_with('+'));
        diff.removed += usize::from(line.starts_with('-'));
    }
}

fn header(old: (u64, u64), new: (u64, u64)) -> String {
    format!("@@ -{},{} +{},{} @@\n", old.0, old.1, new.0, new.1)
}

/// The line has its line end.
fn push_line(out: &mut String, sign: char, line: &str) {
    out.push(sign);
    out.push_str(line);
    if !line.ends_with('\n') {
        out.push('\n');
        out.push_str(NO_NEWLINE);
    }
}

fn compare(out: &mut String, old: &str, new: &str, diff: &mut Diff) {
    let before: Vec<&str> = old.split_inclusive('\n').collect();
    let after: Vec<&str> = new.split_inclusive('\n').collect();
    let equal = |(a, b): &(&&str, &&str)| a == b;
    let prefix = before.iter().zip(&after).take_while(equal).count();
    let (before, after) = (&before[prefix..], &after[prefix..]);
    let pairs = before.iter().rev().zip(after.iter().rev());
    let suffix = pairs.take_while(equal).count();
    let before = &before[..before.len() - suffix];
    let after = &after[..after.len() - suffix];
    let (removed, added) = (before.len(), after.len());
    if removed == 0 && added == 0 {
        return;
    }
    if removed > 0 && added > 0 && (removed + 1).saturating_mul(added + 1) > CELL_LIMIT {
        diff.is_too_large = true;
        out.push_str(&format!("Before:\n{old}\n\nAfter:\n{new}"));
        return;
    }
    let start = |lines: usize| (prefix + usize::from(lines > 0)) as u64;
    let old = (start(removed), removed as u64);
    let new = (start(added), added as u64);
    out.push_str(&header(old, new));
    diff.is_patch = true;

    // The length of the longest common part of the rest, for each pair of lines.
    let stride = added + 1;
    let mut common = vec![0u32; (removed + 1) * stride];
    for i in (0..removed).rev() {
        for j in (0..added).rev() {
            common[i * stride + j] = if before[i] == after[j] {
                common[(i + 1) * stride + j + 1] + 1
            } else {
                common[(i + 1) * stride + j].max(common[i * stride + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < removed || j < added {
        if i < removed && j < added && before[i] == after[j] {
            push_line(out, ' ', before[i]);
            i += 1;
            j += 1;
        } else if i < removed
            && (j == added || common[(i + 1) * stride + j] >= common[i * stride + j + 1])
        {
            push_line(out, '-', before[i]);
            diff.removed += 1;
            i += 1;
        } else {
            push_line(out, '+', after[j]);
            diff.added += 1;
            j += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn show(value: Value) -> (String, Diff) {
        let (mut text, mut diff) = (String::new(), Diff::default());
        read(&mut text, Some(&value), &mut diff);
        (text, diff)
    }

    #[test]
    fn two_texts_become_a_patch() {
        let (text, diff) = show(json!({
            "path": "a.txt", "oldText": "a\nb\nc\nd\n", "newText": "a\nx\nc\ny\nd\n",
        }));
        let expected = "--- a.txt\n+++ a.txt\n@@ -2,2 +2,3 @@\n-b\n+x\n c\n+y\n";
        assert_eq!(text, expected);
        assert_eq!(diff.counts().as_deref(), Some("+2 -1"));
    }

    #[test]
    fn a_missing_line_end_shows() {
        let (text, _) = show(json!({"oldString": "a", "newString": "a\n"}));
        let expected = "@@ -1,1 +1,1 @@\n-a\n\\ No newline at end of file\n+a\n";
        assert_eq!(text, expected);
    }

    #[test]
    fn a_new_file_has_only_added_lines() {
        let (text, diff) = show(json!({"type": "diff", "newText": "a\nb\n"}));
        assert_eq!(text, "@@ -0,0 +1,2 @@\n+a\n+b\n");
        assert_eq!((diff.added, diff.removed), (2, 0));
        assert_eq!(show(json!({"newText": "a\n"})), Default::default());
        assert_eq!(show(json!({"oldText": "a", "newText": "a"})).0, "");
    }

    #[test]
    fn patches_of_each_harness_count_their_lines() {
        let patch = "--- a\n+++ a\n@@ -1 +1 @@\n-a\n+b\n";
        for value in [
            json!({"patch": patch}),
            json!([{"diff": patch}]),
            json!(patch),
        ] {
            let (text, diff) = show(value);
            assert_eq!((text.as_str(), diff.added, diff.removed), (patch, 1, 1));
        }
        let (text, diff) = show(json!({"structuredPatch": [
            {"oldStart": 1, "oldLines": 1, "newStart": 1, "newLines": 2, "lines": [" a", "+b"]},
            {"lines": ["+ignored"]},
        ]}));
        assert_eq!(text, "@@ -1,1 +1,2 @@\n a\n+b\n");
        assert_eq!(diff.counts().as_deref(), Some("+1 -0"));
        assert_eq!(show(json!("plain text")), Default::default());
    }

    #[test]
    fn a_large_change_shows_both_texts() {
        let (old, new) = ("a\n".repeat(2000), "b\n".repeat(2000));
        let (text, diff) = show(json!({"oldText": old, "newText": new}));
        assert!(text.starts_with("Before:\na\n") && text.contains("\n\nAfter:\nb\n"));
        assert!(diff.is_too_large && diff.is_found() && diff.counts().is_none());
    }
}
