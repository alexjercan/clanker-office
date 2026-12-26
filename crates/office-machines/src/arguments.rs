//! Read and check the arguments of a tool call. Each error names the field and the rule.

use office_core::question::{OPTION_LIMIT, QUESTION_LIMIT, QuestionItem};
use office_core::text::has_control_characters;
use serde_json::{Map, Value};

use crate::tool::question as key;

type Result<T> = std::result::Result<T, String>;

const NUL: char = '\0';

/// The arguments that no one read yet.
#[derive(Clone, Debug, Default)]
pub struct Arguments(Map<String, Value>);

/// "a", "a and b" or "a, b, and c".
fn join(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [name] => (*name).to_owned(),
        [first, second] => format!("{first} and {second}"),
        [names @ .., last] => format!("{}, and {last}", names.join(", ")),
    }
}

fn invalid(name: &str, rule: impl std::fmt::Display) -> String {
    format!("Invalid {name}: {rule}.")
}

/// What is wrong with a text for a person or a model.
fn text_problem(value: &Value) -> Option<&'static str> {
    let Some(text) = value.as_str() else {
        return Some("use a string");
    };
    if text.contains(NUL) {
        Some("the text has a NUL character")
    } else if text.trim_matches([' ', '\t', '\r', '\n']).is_empty() {
        Some("the text is empty")
    } else if has_control_characters(text) {
        Some("the text has control characters")
    } else {
        None
    }
}

fn owned(value: Value) -> String {
    match value {
        Value::String(text) => text,
        _ => String::new(),
    }
}

impl Arguments {
    pub fn new(arguments: Map<String, Value>) -> Self {
        Self(arguments)
    }

    fn take(&mut self, name: &str) -> Option<Value> {
        // `shift_remove` keeps the order of the rest.
        self.0.shift_remove(name)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn integer(&mut self, name: &str, max: u32) -> Result<Option<u32>> {
        self.take(name)
            .map(|value| {
                value
                    .as_u64()
                    .and_then(|number| u32::try_from(number).ok())
                    .filter(|number| (1..=max).contains(number))
                    .ok_or_else(|| invalid(name, format_args!("use an integer from 1 to {max}")))
            })
            .transpose()
    }

    /// `rule` tells what the ID must be, for example "use the ID of a to-do".
    pub fn id<T>(&mut self, name: &str, rule: &str, id: fn(u32) -> Option<T>) -> Result<Option<T>> {
        self.take(name)
            .map(|value| read_id(&value, id).ok_or_else(|| invalid(name, rule)))
            .transpose()
    }

    /// `Some(None)` is an explicit null.
    pub fn id_or_null<T>(
        &mut self,
        name: &str,
        rule: &str,
        id: fn(u32) -> Option<T>,
    ) -> Result<Option<Option<T>>> {
        self.take(name)
            .map(|value| match value {
                Value::Null => Ok(None),
                value => read_id(&value, id)
                    .map(Some)
                    .ok_or_else(|| invalid(name, rule)),
            })
            .transpose()
    }

    /// A list of IDs. `rule` is the rule for the list. The owner of the IDs checks the rest.
    pub fn ids<T>(
        &mut self,
        name: &str,
        rule: &str,
        id: fn(u32) -> Option<T>,
    ) -> Result<Option<Vec<T>>> {
        let Some(value) = self.take(name) else {
            return Ok(None);
        };
        let items = value.as_array().ok_or_else(|| invalid(name, rule))?;
        let read = |(i, item)| {
            let wrong = || invalid(&format!("{name}, item {}", i + 1), rule);
            read_id(item, id).ok_or_else(wrong)
        };
        let ids: Result<Vec<T>> = items.iter().enumerate().map(read).collect();
        ids.map(Some)
    }

    /// Text that is not blank. It can have more than one line.
    pub fn text(&mut self, name: &str) -> Result<Option<String>> {
        self.take(name)
            .map(|value| match text_problem(&value) {
                Some(problem) => Err(invalid(name, problem)),
                None => Ok(owned(value)),
            })
            .transpose()
    }

    /// Any text without a NUL character. The owner of the text checks the rest.
    pub fn string(&mut self, name: &str) -> Result<Option<String>> {
        self.take(name)
            .map(|value| match value {
                Value::String(text) if !text.contains(NUL) => Ok(text),
                _ => Err(invalid(name, "use a string without NUL characters")),
            })
            .transpose()
    }

    pub fn boolean(&mut self, name: &str) -> Result<Option<bool>> {
        self.take(name)
            .map(|value| {
                value
                    .as_bool()
                    .ok_or_else(|| invalid(name, "use true or false"))
            })
            .transpose()
    }

    /// With a limit, the array holds 1 to that many strings. `max` limits each string in bytes.
    pub fn strings(
        &mut self,
        name: &str,
        limit: Option<usize>,
        max: Option<usize>,
    ) -> Result<Option<Vec<String>>> {
        let Some(value) = self.take(name) else {
            return Ok(None);
        };
        let items = match value {
            Value::Array(items) if limit.is_none_or(|limit| (1..=limit).contains(&items.len())) => {
                items
            }
            _ => {
                let rule = limit.map_or_else(
                    || "use an array of strings".to_owned(),
                    |limit| format!("use an array of 1 to {limit} strings"),
                );
                return Err(invalid(name, rule));
            }
        };
        items
            .into_iter()
            .enumerate()
            .map(|(i, item)| {
                let problem = |rule: String| invalid(&format!("{name}, item {}", i + 1), rule);
                match item {
                    Value::String(text) if text.contains(NUL) => {
                        Err(problem("the text has a NUL character".to_owned()))
                    }
                    Value::String(text) => match max.filter(|max| text.len() > *max) {
                        Some(max) => Err(problem(format!("use at most {max} UTF-8 bytes"))),
                        None => Ok(text),
                    },
                    _ => Err(problem("use a string".to_owned())),
                }
            })
            .collect::<Result<_>>()
            .map(Some)
    }

    pub fn questions(&mut self, name: &str) -> Result<Vec<QuestionItem>> {
        let items = match self.take(name) {
            Some(Value::Array(items)) if (1..=QUESTION_LIMIT).contains(&items.len()) => items,
            _ => {
                return Err(invalid(
                    name,
                    format_args!("use an array of 1 to {QUESTION_LIMIT} questions"),
                ));
            }
        };
        if !self.is_empty() {
            return Err(format!("Unknown argument. Use only {name}."));
        }
        items
            .into_iter()
            .enumerate()
            .map(|(i, item)| {
                read_question(item).map_err(|error| match error {
                    Problem::Question(text) => format!("Question {}: {text}.", i + 1),
                    Problem::Option(option, text) => {
                        format!("Question {}, option {option}: {text}.", i + 1)
                    }
                })
            })
            .collect()
    }

    /// Refuse the arguments that no one read.
    pub fn finish(self, known: &[&str]) -> Result<()> {
        let Some(name) = self.0.keys().next() else {
            return Ok(());
        };
        Err(match known {
            [] => format!("Unknown argument \"{name}\". This tool has no arguments."),
            [only] => format!("Unknown argument \"{name}\". Use only {only}."),
            known => format!("Unknown argument \"{name}\". Use {}.", join(known)),
        })
    }

    /// The same check with the text of the to-do tools.
    pub fn finish_todo(self, known: &[&str]) -> Result<()> {
        if self.is_empty() {
            Ok(())
        } else {
            Err(format!("Unknown argument. Use {}.", join(known)))
        }
    }
}

fn read_id<T>(value: &Value, id: fn(u32) -> Option<T>) -> Option<T> {
    value
        .as_u64()
        .and_then(|number| u32::try_from(number).ok())
        .and_then(id)
}

/// Refuse a call without this argument.
pub fn need<T>(value: Option<T>, name: &str) -> Result<T> {
    value.ok_or_else(|| format!("Missing {name}."))
}

enum Problem {
    Question(String),
    /// The number of the option starts at 1.
    Option(usize, &'static str),
}

fn read_question(value: Value) -> std::result::Result<QuestionItem, Problem> {
    let problem = |text: String| Problem::Question(text);
    let Value::Object(mut fields) = value else {
        return Err(problem("use an object".into()));
    };
    let text = fields
        .shift_remove(key::QUESTION)
        .ok_or_else(|| problem(format!("{} is missing", key::QUESTION)))?;
    if let Some(wrong) = text_problem(&text) {
        return Err(problem(format!("invalid {}: {wrong}", key::QUESTION)));
    }
    let options = match fields.shift_remove(key::OPTIONS) {
        None => Vec::new(),
        Some(Value::Array(options)) if (1..=OPTION_LIMIT).contains(&options.len()) => options
            .into_iter()
            .enumerate()
            .map(|(i, option)| {
                let wrong = text_problem(&option).or_else(|| {
                    let lines = option
                        .as_str()
                        .unwrap_or_default()
                        .contains(['\r', '\n', '\t']);
                    lines.then_some("use one line without tabs")
                });
                match wrong {
                    Some(wrong) => Err(Problem::Option(i + 1, wrong)),
                    None => Ok(owned(option)),
                }
            })
            .collect::<std::result::Result<_, _>>()?,
        Some(_) => {
            return Err(problem(format!(
                "{} must be an array of 1 to {OPTION_LIMIT} strings",
                key::OPTIONS
            )));
        }
    };
    let mut flag = |name: &str, default: bool| match fields.shift_remove(name) {
        None => Ok(default),
        Some(Value::Bool(value)) => Ok(value),
        Some(_) => Err(problem(format!("{name} must be true or false"))),
    };
    let allow_freeform = flag(key::FREEFORM, options.is_empty())?;
    let allow_multiple = flag(key::MULTIPLE, false)?;
    if !fields.is_empty() {
        return Err(problem(format!(
            "unknown field. Use {}, {}, {}, and {}",
            key::QUESTION,
            key::OPTIONS,
            key::MULTIPLE,
            key::FREEFORM
        )));
    }
    if options.is_empty() && !allow_freeform {
        return Err(problem(format!(
            "give {} or allow a typed answer with {}",
            key::OPTIONS,
            key::FREEFORM
        )));
    }
    if options.is_empty() && allow_multiple {
        return Err(problem(format!("{} needs {}", key::MULTIPLE, key::OPTIONS)));
    }
    Ok(QuestionItem {
        text: owned(text),
        options,
        allow_multiple,
        allow_freeform,
    })
}

#[cfg(test)]
mod tests {
    use office_core::ids::AgentId;
    use serde_json::json;

    use super::*;

    fn read(value: Value) -> Arguments {
        match value {
            Value::Object(fields) => Arguments::new(fields),
            _ => panic!("use an object"),
        }
    }

    #[test]
    fn a_text_problem_names_the_field() {
        for (value, problem) in [
            (json!(4), "Invalid message: use a string."),
            (
                json!("a\0b"),
                "Invalid message: the text has a NUL character.",
            ),
            (json!(" \n"), "Invalid message: the text is empty."),
            (
                json!("a\u{1}"),
                "Invalid message: the text has control characters.",
            ),
        ] {
            assert_eq!(
                read(json!({"message": value})).text("message").unwrap_err(),
                problem
            );
        }
        assert_eq!(read(json!({})).text("message"), Ok(None));
    }

    #[test]
    fn numbers_name_the_limit() {
        for value in [json!(0), json!(-1), json!(1.5), json!("1"), json!(21601)] {
            assert_eq!(
                read(json!({"t": value})).integer("t", 21600).unwrap_err(),
                "Invalid t: use an integer from 1 to 21600."
            );
        }
        let rule = "use the ID of an agent, or null";
        for value in [json!(0), json!(4_294_967_296_u64), json!(true)] {
            assert_eq!(
                read(json!({"a": value}))
                    .id_or_null("a", rule, AgentId::new)
                    .unwrap_err(),
                "Invalid a: use the ID of an agent, or null."
            );
        }
        assert_eq!(
            read(json!({"a": null})).id_or_null("a", rule, AgentId::new),
            Ok(Some(None))
        );
    }

    #[test]
    fn a_list_of_ids_names_the_wrong_item() {
        let list = |value: Value| {
            read(json!({"ids": value})).ids("ids", "use an array with IDs", AgentId::new)
        };
        assert_eq!(list(json!([2])), Ok(Some(vec![AgentId::new(2).unwrap()])));
        assert_eq!(
            list(json!(2)).unwrap_err(),
            "Invalid ids: use an array with IDs."
        );
        assert_eq!(
            list(json!([1, "2"])).unwrap_err(),
            "Invalid ids, item 2: use an array with IDs."
        );
    }

    #[test]
    fn a_list_error_names_the_item() {
        let list = |value: Value| read(json!({"argv": value})).strings("argv", Some(2), Some(4));
        assert_eq!(
            list(json!(["a", ""])),
            Ok(Some(vec!["a".into(), "".into()]))
        );
        for value in [json!([]), json!(["a", "b", "c"]), json!("a")] {
            assert_eq!(
                list(value).unwrap_err(),
                "Invalid argv: use an array of 1 to 2 strings."
            );
        }
        assert_eq!(
            list(json!(["a", "12345"])).unwrap_err(),
            "Invalid argv, item 2: use at most 4 UTF-8 bytes."
        );
        assert_eq!(
            list(json!([1])).unwrap_err(),
            "Invalid argv, item 1: use a string."
        );
    }

    #[test]
    fn unknown_arguments_are_refused() {
        let finish = |known: &[&str]| read(json!({"x": 1})).finish(known).unwrap_err();
        assert_eq!(
            finish(&[]),
            "Unknown argument \"x\". This tool has no arguments."
        );
        assert_eq!(finish(&["id"]), "Unknown argument \"x\". Use only id.");
        assert_eq!(finish(&["a", "b"]), "Unknown argument \"x\". Use a and b.");
        assert_eq!(
            read(json!({"x": 1}))
                .finish_todo(&["a", "b", "c"])
                .unwrap_err(),
            "Unknown argument. Use a, b, and c."
        );
    }

    #[test]
    fn a_question_error_names_the_question_and_the_option() {
        let ask = |value: Value| read(json!({"questions": value})).questions("questions");
        let list = "Invalid questions: use an array of 1 to 3 questions.";
        for (value, error) in [
            (json!([]), list),
            (json!("Why?"), list),
            (json!([{}, {}, {}, {}]), list),
            (json!([1]), "Question 1: use an object."),
            (json!([{}]), "Question 1: question is missing."),
            (
                json!([{"question": "Why?"}, {"question": " "}]),
                "Question 2: invalid question: the text is empty.",
            ),
            (
                json!([{"question": "Why?", "options": []}]),
                "Question 1: options must be an array of 1 to 4 strings.",
            ),
            (
                json!([{"question": "Why?", "options": ["a", 2]}]),
                "Question 1, option 2: use a string.",
            ),
            (
                json!([{"question": "Why?", "options": ["a\tb"]}]),
                "Question 1, option 1: use one line without tabs.",
            ),
            (
                json!([{"question": "Why?", "allowFreeform": 1}]),
                "Question 1: allowFreeform must be true or false.",
            ),
            (
                json!([{"question": "Why?", "allowMultiple": "yes"}]),
                "Question 1: allowMultiple must be true or false.",
            ),
            (
                json!([{"question": "Why?", "x": 1}]),
                "Question 1: unknown field. Use question, options, allowMultiple, and allowFreeform.",
            ),
            (
                json!([{"question": "Why?", "allowFreeform": false}]),
                "Question 1: give options or allow a typed answer with allowFreeform.",
            ),
            (
                json!([{"question": "Why?", "allowMultiple": true}]),
                "Question 1: allowMultiple needs options.",
            ),
        ] {
            assert_eq!(ask(value).unwrap_err(), error);
        }
        assert_eq!(
            read(json!({"questions": [{"question": "Why?"}], "x": 1}))
                .questions("questions")
                .unwrap_err(),
            "Unknown argument. Use only questions."
        );
        let items = ask(json!([{"question": "A?"}, {"question": "B?", "options": ["x"]}])).unwrap();
        assert!(items[0].allow_freeform && !items[1].allow_freeform);
    }
}
