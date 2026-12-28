//! Tool definitions and tool results for the MCP server.

use office_core::harness::Harness;
use office_core::job::{ARGUMENT_LIMIT, MAX_TIMEOUT_SECONDS};
use office_core::question::{OPTION_LIMIT, QUESTION_LIMIT};
use office_core::ticket::TicketStatus;
use office_core::todo::{ATTACHMENT_LIMIT, TAG_PATTERN, TITLE_MAX, TodoPriority, TodoStatus};
use office_core::work::LineSide;
use serde_json::{Map, Value, json};

/// Files in one call of `attach_files`.
pub const PATH_LIMIT: usize = 16;
/// Bytes of one argument of a background job.
pub const ARGUMENT_MAX: usize = 4096;
/// The longest tool name. Some model services accept 64 characters, and each harness adds its own prefix.
pub const NAME_MAX: usize = 48;

/// The order for the model.
pub const HARNESSES: [Harness; Harness::ALL.len()] = [
    Harness::Claude,
    Harness::Pi,
    Harness::Agy,
    Harness::Codex,
    Harness::Copilot,
];

/// The keys of a tool definition and of a tool result.
pub mod key {
    pub const NAME: &str = "name";
    pub const DESCRIPTION: &str = "description";
    pub const INPUT_SCHEMA: &str = "inputSchema";
    pub const ANNOTATIONS: &str = "annotations";
    pub const READ_ONLY: &str = "readOnlyHint";
    pub const DESTRUCTIVE: &str = "destructiveHint";
    pub const CONTENT: &str = "content";
    pub const TYPE: &str = "type";
    pub const TEXT: &str = "text";
    pub const STRUCTURED: &str = "structuredContent";
    pub const IS_ERROR: &str = "isError";
}

/// The keys of the arguments of a question.
pub mod question {
    pub const QUESTION: &str = "question";
    pub const OPTIONS: &str = "options";
    pub const MULTIPLE: &str = "allowMultiple";
    pub const FREEFORM: &str = "allowFreeform";
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Id,
    IdOrNull,
    /// A list without repeats.
    Ids,
    TodoFileIds,
    /// It has at least one character.
    Text,
    String,
    Bool,
    Harness,
    Title,
    Status,
    Priority,
    Tag,
    Tags,
    TicketStatus,
    Side,
    Paths,
    Argv,
    JobLoad,
    Timeout,
    Questions,
    Options,
}

#[derive(Clone, Copy, Debug)]
pub struct Field {
    pub name: &'static str,
    pub kind: Kind,
    pub required: bool,
}

pub const fn required(name: &'static str, kind: Kind) -> Field {
    Field {
        name,
        kind,
        required: true,
    }
}

pub const fn optional(name: &'static str, kind: Kind) -> Field {
    Field {
        name,
        kind,
        required: false,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hint {
    None,
    ReadOnly,
    Destructive,
}

/// A tool of this program.
#[derive(Clone, Copy, Debug)]
pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub fields: &'static [Field],
    pub hint: Hint,
}

/// A tool in `tools/list`.
#[derive(Clone, Debug, PartialEq)]
pub struct Tool {
    pub name: String,
    /// It works also while the agent waits for an answer of the user.
    pub read_only: bool,
    /// The entry of `tools/list`.
    pub definition: Value,
}

impl Tool {
    pub fn description(&self) -> &str {
        self.definition[key::DESCRIPTION]
            .as_str()
            .unwrap_or_default()
    }
}

impl From<&ToolSpec> for Tool {
    fn from(spec: &ToolSpec) -> Self {
        let mut definition = json!({
            key::NAME: spec.name,
            key::DESCRIPTION: spec.description,
            key::INPUT_SCHEMA: object_schema(spec.fields),
        });
        match spec.hint {
            Hint::None => {}
            Hint::ReadOnly => definition[key::ANNOTATIONS] = json!({key::READ_ONLY: true}),
            Hint::Destructive => definition[key::ANNOTATIONS] = json!({key::DESTRUCTIVE: true}),
        }
        Self {
            name: spec.name.to_owned(),
            read_only: spec.hint == Hint::ReadOnly,
            definition,
        }
    }
}

fn object_schema(fields: &[Field]) -> Value {
    let properties: Map<String, Value> = fields
        .iter()
        .map(|field| (field.name.to_owned(), field.kind.schema()))
        .collect();
    let required: Vec<&str> = fields
        .iter()
        .filter(|field| field.required)
        .map(|field| field.name)
        .collect();
    let mut schema = json!({
        "type": "object",
        "additionalProperties": false,
        "properties": properties,
    });
    if !required.is_empty() {
        schema["required"] = json!(required);
    }
    schema
}

fn array_schema(limit: usize, items: Value) -> Value {
    json!({"type": "array", "minItems": 1, "maxItems": limit, "items": items})
}

impl Kind {
    fn schema(self) -> Value {
        match self {
            Self::Id => json!({"type": "integer", "minimum": 1, "maximum": u32::MAX}),
            Self::Timeout => {
                json!({"type": "integer", "minimum": 1, "maximum": MAX_TIMEOUT_SECONDS})
            }
            Self::IdOrNull => json!({"anyOf": [Self::Id.schema(), {"type": "null"}]}),
            Self::Ids => json!({
                "type": "array", "minItems": 1, "uniqueItems": true, "items": Self::Id.schema(),
            }),
            Self::TodoFileIds => json!({
                "type": "array", "maxItems": ATTACHMENT_LIMIT, "uniqueItems": true,
                "items": Self::Id.schema(),
            }),
            Self::Text => json!({"type": "string", "minLength": 1}),
            Self::String => json!({"type": "string"}),
            Self::Bool => json!({"type": "boolean"}),
            Self::Title => json!({"type": "string", "minLength": 1, "maxLength": TITLE_MAX}),
            Self::Harness => json!({"enum": HARNESSES.map(Harness::id)}),
            Self::Status => json!({"enum": TodoStatus::ALL.map(TodoStatus::id)}),
            Self::JobLoad => json!({"enum": ["light", "medium", "heavy", "exclusive"]}),
            Self::Priority => json!({"enum": TodoPriority::ALL.map(TodoPriority::id)}),
            Self::Tag => json!({"type": "string", "pattern": TAG_PATTERN}),
            Self::Tags => json!({"type": "array", "items": Self::Tag.schema()}),
            Self::TicketStatus => json!({"enum": TicketStatus::ALL.map(TicketStatus::id)}),
            Self::Side => json!({"enum": LineSide::ALL.map(LineSide::id)}),
            Self::Paths => array_schema(PATH_LIMIT, Self::Text.schema()),
            Self::Argv => array_schema(
                ARGUMENT_LIMIT,
                json!({"type": "string", "maxLength": ARGUMENT_MAX}),
            ),
            Self::Options => array_schema(OPTION_LIMIT, Self::Text.schema()),
            Self::Questions => array_schema(
                QUESTION_LIMIT,
                object_schema(&[
                    required(question::QUESTION, Self::Text),
                    optional(question::OPTIONS, Self::Options),
                    optional(question::MULTIPLE, Self::Bool),
                    optional(question::FREEFORM, Self::Bool),
                ]),
            ),
        }
    }
}

/// The end of a tool call.
#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    /// The structured result of a tool of this program.
    Data(Value),
    /// A text for the model.
    Error(String),
    /// The complete result of an external machine.
    Result(Value),
}

impl Reply {
    pub fn error(text: impl Into<String>) -> Self {
        Self::Error(text.into())
    }

    pub fn is_error(&self) -> bool {
        match self {
            Self::Data(_) => false,
            Self::Error(_) => true,
            Self::Result(result) => result[key::IS_ERROR] == Value::Bool(true),
        }
    }

    /// The `result` of `tools/call`.
    pub fn into_result(self) -> Value {
        match self {
            Self::Data(data) => json!({
                key::CONTENT: [{key::TYPE: key::TEXT, key::TEXT: data.to_string()}],
                key::STRUCTURED: data,
            }),
            Self::Error(text) => json!({
                key::CONTENT: [{key::TYPE: key::TEXT, key::TEXT: text}],
                key::IS_ERROR: true,
            }),
            Self::Result(result) => result,
        }
    }
}

impl From<Result<Value, String>> for Reply {
    fn from(result: Result<Value, String>) -> Self {
        match result {
            Ok(data) => Self::Data(data),
            Err(text) => Self::Error(text),
        }
    }
}
