//! Small rules for text from the user, the agents and the command line tools.

use std::borrow::Cow;

/// The label of cut text.
pub const TRUNCATED: &str = "\n[Truncated]";

fn is_control(c: char) -> bool {
    c < ' ' || c == '\u{7f}'
}

/// True if the text has a control character. Newline, carriage return and tab are allowed.
pub fn has_control_characters(text: &str) -> bool {
    text.chars()
        .any(|c| is_control(c) && !matches!(c, '\n' | '\r' | '\t'))
}

/// True if the text has a control character or more than one line.
pub fn has_line_control_characters(text: &str) -> bool {
    text.chars().any(is_control)
}

/// The largest source label for an external submission.
pub const SOURCE_MAX: usize = 64;

pub fn is_source_label(text: &str) -> bool {
    !text.trim().is_empty()
        && !has_line_control_characters(text)
        && text.chars().count() <= SOURCE_MAX
}

/// The trimmed name, or `None` if it is blank or has control characters.
pub fn clean_name(text: &str) -> Option<&str> {
    let name = text.trim();
    (!name.is_empty() && !has_line_control_characters(text)).then_some(name)
}

/// The start of the text with at most `max` bytes. It never splits a character.
pub fn prefix(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Cut text for the display and add a label, so that the user sees that text is missing.
pub fn truncate(text: &str, max: usize) -> Cow<'_, str> {
    if text.len() <= max {
        return Cow::Borrowed(text);
    }
    Cow::Owned(format!("{}{TRUNCATED}", prefix(text, max)))
}

/// One line for a status or a speech bubble. Control characters become spaces.
pub fn one_line(text: &str, max: usize) -> String {
    let mut line = String::new();
    for word in text.split(|c: char| c.is_whitespace() || is_control(c)) {
        if word.is_empty() {
            continue;
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
        if line.len() > max {
            break;
        }
    }
    prefix(&line, max).to_owned()
}

/// The first line of an error text.
pub fn first_line(text: &str) -> &str {
    text.split(['\r', '\n']).next().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_trimmed_single_lines() {
        assert_eq!(clean_name("  Ada "), Some("Ada"));
        assert_eq!(clean_name(" \t"), None);
        assert_eq!(clean_name("two\nlines"), None);
        assert_eq!(clean_name("  "), None);
    }

    #[test]
    fn cut_text_keeps_whole_characters_and_says_so() {
        assert_eq!(prefix("a\u{e9}b", 2), "a");
        assert_eq!(truncate("a\u{e9}b", 3), "a\u{e9}\n[Truncated]");
        assert!(matches!(truncate("abc", 3), Cow::Borrowed("abc")));
    }

    #[test]
    fn one_line_joins_words() {
        assert_eq!(one_line(" a\n\tb \u{1}c", 80), "a b c");
        assert_eq!(one_line("hello world", 7), "hello w");
        assert_eq!(first_line("one\r\ntwo"), "one");
    }
}
