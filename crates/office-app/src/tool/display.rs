//! The text, the diff and the numbers of a tool result. Each harness reports them in its own form.

use office_core::harness::Harness;
use office_core::transcript::ToolReport;
use serde_json::Value;

use super::Reader;
use super::diff::{self, Diff};

mod key {
    pub const TYPE: &str = "type";
    pub const TEXT: &str = "text";
    pub const CONTENT: &str = "content";
    pub const DETAILS: &str = "details";
    pub const DURATION: &str = "durationMs";
    pub const EXIT_CODE: &str = "exitCode";
    pub const PI_EXIT_CODE: &str = "exit_code";
    pub const STRUCTURED: &str = "structuredContent";
    pub const WALL_TIME: &str = "wall_time_seconds";
    pub const OUTPUT: &str = "output";
    pub const STDOUT: &str = "stdout";
    pub const STDERR: &str = "stderr";
    pub const FILE: &str = "file";
    pub const START_LINE: &str = "startLine";
    pub const END_LINE: &str = "endLine";
    pub const NUM_LINES: &str = "numLines";
    pub const OFFSET: &str = "offset";
    pub const LIMIT: &str = "limit";
    pub const TRUNCATION: &str = "truncation";
    pub const TRUNCATED: &str = "truncated";
    pub const OUTPUT_LINES: &str = "outputLines";
    pub const MATCH_COUNT: &str = "matchCount";
    pub const NUM_MATCHES: &str = "numMatches";
    pub const NUM_FILES: &str = "numFiles";
    pub const MATCH_LIMIT: &str = "matchLimitReached";
}

const CONTENT_TYPE: &str = "content";
const TEXT_TYPE: &str = "text";
const PI_NO_MATCHES: &str = "No matches found";
const PI_EXIT_PREFIX: &str = "Command exited with code ";
const STDERR_HEADING: &str = "\n\nStderr:\n";
pub const EXIT_PREFIX: &str = "exit ";

/// The facts of a tool call.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Display {
    pub meta: String,
    pub diff: Diff,
    pub seconds: Option<f64>,
    /// Clanker measured the time, not the harness.
    pub observed: bool,
}

pub fn field<'a>(value: Option<&'a Value>, key: &str) -> Option<&'a Value> {
    value?.get(key).filter(|value| !value.is_null())
}

pub fn text_field<'a>(value: Option<&'a Value>, key: &str) -> Option<&'a str> {
    field(value, key)?.as_str()
}

fn number(value: Option<&Value>, key: &str) -> Option<u64> {
    field(value, key)?.as_u64()
}

fn count_lines(text: &str) -> usize {
    text.lines().count()
}

/// The text of a content block, or of plain text.
pub fn text_of(value: &Value) -> Option<&str> {
    if let Some(text) = value.as_str() {
        return Some(text);
    }
    match text_field(Some(value), key::TYPE) {
        None | Some(TEXT_TYPE) => text_field(Some(value), key::TEXT),
        Some(CONTENT_TYPE) => text_of(value.get(key::CONTENT)?),
        Some(_) => None,
    }
}

/// The parts of a report that can have the result.
struct Parts<'a> {
    input: Option<&'a Value>,
    output: Option<&'a Value>,
    extra: Option<&'a Value>,
    detail: Option<&'a Value>,
    file: Option<&'a Value>,
    is_pi: bool,
}

impl<'a> Parts<'a> {
    fn new(report: &'a ToolReport) -> Self {
        let (output, extra) = (report.output.as_ref(), report.extra.as_ref());
        Self {
            input: report.input.as_ref(),
            output,
            extra,
            detail: field(output, key::DETAILS),
            file: field(extra, key::FILE).or_else(|| field(output, key::FILE)),
            is_pi: report.harness == Harness::Pi,
        }
    }

    fn number(&self, key: &str) -> Option<u64> {
        number(self.extra, key)
            .or_else(|| number(self.detail, key))
            .or_else(|| number(self.output, key))
    }

    fn structured(&self) -> Option<&'a Value> {
        field(self.output, key::STRUCTURED)
    }
}

/// The time of a call. A closed card shows nothing more.
pub fn timing(report: Option<&ToolReport>) -> Display {
    let mut display = Display::default();
    let Some(report) = report else {
        return display;
    };
    let parts = Parts::new(report);
    let wall = || {
        let wall = field(parts.structured(), key::WALL_TIME)?.as_f64()?;
        (parts.is_pi && wall >= 0.0).then_some(wall)
    };
    let seconds = |milliseconds: u64| milliseconds as f64 / 1000.0;
    let reported = report.duration_ms.or_else(|| parts.number(key::DURATION));
    display.seconds = reported.map(seconds).or_else(wall);
    if display.seconds.is_none() {
        display.seconds = report.elapsed_ms.map(seconds);
        display.observed = display.seconds.is_some();
    }
    display
}

/// Append the blocks of an output. Returns false if there is no text.
fn append_output(out: &mut String, value: Option<&Value>) -> bool {
    let Some(value) = value else {
        return false;
    };
    let content = value.get(key::CONTENT).unwrap_or(value);
    let blocks = match content.as_array() {
        Some(blocks) if !blocks.is_empty() => blocks.as_slice(),
        _ => std::slice::from_ref(content),
    };
    let mut found = false;
    for text in blocks.iter().filter_map(text_of) {
        if found && !text.is_empty() && !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(text);
        found = true;
    }
    found
}

fn append_shell(out: &mut String, value: Option<&Value>) -> bool {
    let output = text_field(value, key::STDOUT).or_else(|| text_field(value, key::OUTPUT));
    let error = text_field(value, key::STDERR);
    if output.is_none() && error.is_none() {
        return false;
    }
    let output = output.unwrap_or_default();
    out.push_str(output);
    if let Some(error) = error.filter(|error| !error.is_empty()) {
        if !output.is_empty() {
            out.push_str(STDERR_HEADING);
        }
        out.push_str(error);
    }
    true
}

/// Pi adds this line to a failed result of Bash. Other lines of the output do not count.
fn pi_exit_code(output: &str) -> Option<u64> {
    let last = output.trim_end_matches(['\n', '\r']).rsplit('\n').next()?;
    let digits = last.strip_prefix(PI_EXIT_PREFIX)?;
    let plain = digits.bytes().all(|digit| digit.is_ascii_digit());
    digits.parse::<u32>().ok().filter(|_| plain).map(u64::from)
}

fn shell_meta(display: &mut Display, parts: &Parts, failed: bool, text: &str) {
    let pi_code = || {
        let code = number(parts.structured(), key::PI_EXIT_CODE).or_else(|| pi_exit_code(text));
        code.filter(|_| parts.is_pi)
    };
    let code = parts.number(key::EXIT_CODE).or_else(pi_code);
    if let Some(code) = code.filter(|code| failed && *code != 0) {
        display.meta = format!("{EXIT_PREFIX}{code}");
    }
    if let Some(seconds) = display.seconds {
        let space = if display.meta.is_empty() { "" } else { "  " };
        let mark = if display.observed { "~" } else { "" };
        display
            .meta
            .push_str(&format!("{space}{mark}{seconds:.2}s"));
    }
}

fn read_meta(display: &mut Display, parts: &Parts, text: &str) {
    let find = |key| number(parts.file, key).or_else(|| parts.number(key));
    let mut start = find(key::START_LINE);
    let mut lines = find(key::NUM_LINES);
    let end = parts.number(key::END_LINE);
    let mut end = end.or_else(|| number(parts.file, key::END_LINE));
    if parts.is_pi && !text.is_empty() {
        start = start.or_else(|| Some(number(parts.input, key::OFFSET).unwrap_or(1)));
        if lines.is_none() {
            let truncation = field(parts.detail, key::TRUNCATION);
            let is_cut = field(truncation, key::TRUNCATED) == Some(&Value::Bool(true));
            lines = if is_cut {
                number(truncation, key::OUTPUT_LINES)
            } else {
                let lines = count_lines(text) as u64;
                let limit = number(parts.input, key::LIMIT).filter(|limit| *limit > 0);
                Some(limit.map_or(lines, |limit| limit.min(lines)))
            };
        }
    }
    let start = start.filter(|start| *start > 0);
    if let (Some(start), None, Some(lines)) = (start, end, lines.filter(|lines| *lines > 0)) {
        end = start.checked_add(lines - 1);
    }
    display.meta = match (start, end, lines) {
        (Some(start), Some(end), _) if end >= start => format!("L{start}-{end}"),
        (_, _, Some(lines)) => format!("{lines} lines"),
        _ => String::new(),
    };
}

/// Pi grep writes "path:line: " for a match and "path-line- " for its context.
fn is_pi_match(line: &str) -> bool {
    let bytes = line.as_bytes();
    for at in 1..bytes.len() {
        let mark = bytes[at];
        if mark != b':' && mark != b'-' {
            continue;
        }
        let rest = &bytes[at + 1..];
        let digits = rest.iter().take_while(|byte| byte.is_ascii_digit()).count();
        if digits > 0 && rest.get(digits) == Some(&mark) && rest.get(digits + 1) == Some(&b' ') {
            return mark == b':';
        }
    }
    false
}

fn search_meta(display: &mut Display, parts: &Parts, text: &str) {
    let matches = parts
        .number(key::MATCH_COUNT)
        .or_else(|| parts.number(key::NUM_MATCHES));
    if let Some(count) = matches {
        display.meta = format!("{count} matches");
    } else if let Some(count) = parts.number(key::NUM_FILES) {
        display.meta = format!("{count} files");
    } else if parts.is_pi && !text.is_empty() {
        let count = text.lines().filter(|line| is_pi_match(line)).count();
        if count > 0 || text == PI_NO_MATCHES {
            let truncation = field(parts.detail, key::TRUNCATION);
            let is_cut = field(parts.detail, key::MATCH_LIMIT).is_some()
                || field(truncation, key::TRUNCATED) == Some(&Value::Bool(true));
            let word = if is_cut { "shown" } else { "matches" };
            display.meta = format!("{count} {word}");
        }
    }
}

/// Append the readable result of a call, and return its facts.
pub fn read(
    report: Option<&ToolReport>,
    reader: Reader,
    failed: bool,
    out: &mut String,
) -> Display {
    let mut display = timing(report);
    let Some(report) = report else {
        return display;
    };
    let parts = Parts::new(report);
    let mut text = String::new();
    let mut found = false;
    match reader {
        Reader::Edit | Reader::Write if !failed => {
            for value in [parts.detail, parts.extra, parts.output] {
                if !display.diff.is_found() {
                    diff::read(&mut text, value, &mut display.diff);
                }
            }
            found = display.diff.is_found();
        }
        Reader::Shell => {
            found = append_shell(&mut text, parts.extra) || append_shell(&mut text, parts.output);
        }
        Reader::Read if !failed => {
            if let Some(content) = text_field(parts.file, key::CONTENT) {
                text.push_str(content);
                found = true;
            }
        }
        _ => {}
    }
    found = found
        || append_output(&mut text, parts.output)
        || append_output(&mut text, parts.extra)
        || (parts.is_pi && reader == Reader::Shell && append_shell(&mut text, parts.structured()));
    match reader {
        Reader::Shell => shell_meta(&mut display, &parts, failed, &text),
        Reader::Read if !failed => read_meta(&mut display, &parts, &text),
        Reader::Search if !failed => search_meta(&mut display, &parts, &text),
        _ => {}
    }
    if !found && let Some(raw) = parts.output.or(parts.extra).or(parts.input) {
        match raw.as_str() {
            Some(raw) => text.push_str(raw),
            None => text.push_str(&format!("{raw:#}")),
        }
    }
    out.push_str(&text);
    display
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn report(harness: Harness, input: Value, output: Value, extra: Value) -> ToolReport {
        let some = |value: Value| (!value.is_null()).then_some(value);
        ToolReport {
            input: some(input),
            output: some(output),
            extra: some(extra),
            ..ToolReport::new(harness)
        }
    }

    fn show(report: &ToolReport, reader: Reader, failed: bool) -> (String, String) {
        let mut text = String::new();
        let display = read(Some(report), reader, failed, &mut text);
        (display.meta, text)
    }

    #[test]
    fn a_shell_shows_its_output_and_its_errors() {
        let mut call = report(
            Harness::Claude,
            json!({"command": "make"}),
            json!("ignored"),
            json!({"stdout": "one", "stderr": "two", "exitCode": 2}),
        );
        call.elapsed_ms = Some(1500);
        let expected = ("exit 2  ~1.50s".into(), "one\n\nStderr:\ntwo".into());
        assert_eq!(show(&call, Reader::Shell, true), expected);
        assert_eq!(show(&call, Reader::Shell, false).0, "~1.50s");
    }

    #[test]
    fn pi_adds_the_exit_code_to_its_output() {
        let text = "bad\nCommand exited with code 7\n";
        let output = json!({"content": [{"type": "text", "text": text}]});
        let call = report(Harness::Pi, Value::Null, output.clone(), Value::Null);
        assert_eq!(show(&call, Reader::Shell, true).0, "exit 7");
        let call = report(Harness::Claude, Value::Null, output, Value::Null);
        assert_eq!(show(&call, Reader::Shell, true).0, "");
        assert_eq!(pi_exit_code("Command exited with code 7\nmore"), None);
        assert_eq!(pi_exit_code("Command exited with code +7"), None);
    }

    #[test]
    fn a_read_shows_its_lines() {
        let call = report(
            Harness::Claude,
            Value::Null,
            Value::Null,
            json!({"file": {"content": "a\nb\n", "startLine": 5, "numLines": 2}}),
        );
        let expected = ("L5-6".into(), "a\nb\n".into());
        assert_eq!(show(&call, Reader::Read, false), expected);
        let input = json!({"offset": 3, "limit": 1});
        let call = report(Harness::Pi, input, json!("a\nb\n"), Value::Null);
        assert_eq!(show(&call, Reader::Read, false).0, "L3-3");
    }

    #[test]
    fn a_search_shows_its_matches() {
        let text = "src/a.rs:12: one\nsrc/a.rs-13- context\nb.rs:4: two";
        let call = report(Harness::Pi, Value::Null, json!(text), Value::Null);
        assert_eq!(show(&call, Reader::Search, false).0, "2 matches");
        let output = json!({"content": text, "details": {"matchLimitReached": 2}});
        let call = report(Harness::Pi, Value::Null, output, Value::Null);
        assert_eq!(show(&call, Reader::Search, false).0, "2 shown");
        let call = report(
            Harness::Claude,
            Value::Null,
            json!("a"),
            json!({"numFiles": 3}),
        );
        assert_eq!(show(&call, Reader::Search, false).0, "3 files");
    }

    #[test]
    fn an_unknown_result_shows_its_json() {
        let call = report(Harness::Codex, json!({"a": 1}), Value::Null, Value::Null);
        assert_eq!(show(&call, Reader::Generic, false).1, "{\n  \"a\": 1\n}");
        let blocks = json!({"content": [{"type": "text", "text": "a"}, {"type": "image"}, "b"]});
        let call = report(Harness::Codex, Value::Null, blocks, Value::Null);
        assert_eq!(show(&call, Reader::Generic, false).1, "a\nb");
    }
}
