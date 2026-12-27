//! Several browser comments and screenshots that make one ticket.

use std::fmt::Write as _;

use office_core::text::has_control_characters;
use office_core::ticket::{BrowserPage, TicketForm, title_of};
use serde_json::Value;
use url::Url;

use super::bridge::ERROR_INVALID;
use super::comment::{self, TITLE_MAX, URL_MAX};
use super::files::{Files, is_picture};

const ITEMS_MAX: usize = 50;

fn prompt(message: &Value) -> Option<&str> {
    let text = message
        .get("prompt")
        .map_or(Some(""), Value::as_str)?
        .trim();
    (!has_control_characters(text)).then_some(text)
}

fn url(message: &Value) -> Option<Option<&str>> {
    if message.get("url").is_none() {
        return Some(None);
    }
    let url = comment::line(message, "url", URL_MAX)?;
    Url::parse(url).ok()?;
    Some(Some(url))
}

pub(super) struct Batch {
    pub floor: u64,
    pub path: String,
    pub form: TicketForm,
    pub page: BrowserPage,
    files: Files,
}

impl Batch {
    pub fn read(nonce: &str, message: &Value) -> Result<Self, String> {
        Self::fields(nonce, message).ok_or_else(|| ERROR_INVALID.to_owned())
    }

    fn fields(nonce: &str, message: &Value) -> Option<Self> {
        let floor = message["floor"]
            .as_u64()
            .or_else(|| message["floor"].as_str()?.parse().ok())?;
        let path = message["path"].as_str()?.to_owned();
        let items = message["items"].as_array()?;
        let overall = prompt(message)?;
        let first = items.first();
        if items.len() > ITEMS_MAX || (overall.is_empty() && first.is_none()) {
            return None;
        }
        let overall_url = url(message)?;
        let primary_url = first.map_or(Some(None), url)?.or(overall_url)?;
        let page = BrowserPage {
            nonce: nonce.to_owned(),
            url: primary_url.to_owned(),
            title: match first {
                Some(item) => comment::line(item, "title", TITLE_MAX),
                None => comment::line(message, "page_title", TITLE_MAX),
            }
            .map(str::to_owned),
            selector: match items.len() {
                0 => String::new(),
                1 => comment::selector(&items[0])?.to_owned(),
                count => format!("{count} elements"),
            },
        };
        let files = message
            .get("files")
            .map_or_else(|| Some(Files::default()), Files::read)?;
        if !files.names().all(is_picture) {
            return None;
        }
        let title = match message.get("title") {
            Some(value) => {
                let raw = value.as_str()?;
                if raw.len() > TITLE_MAX || raw.contains(char::is_control) {
                    return None;
                }
                title_of(raw)
            }
            None => String::new(),
        };
        let mut form = TicketForm {
            title: if !title.is_empty() {
                title
            } else if overall.is_empty() {
                title_of(prompt(first?)?)
            } else {
                title_of(overall)
            },
            body: overall.to_owned(),
            ..TicketForm::default()
        };
        let mut screenshots = Vec::new();
        for (index, item) in items.iter().enumerate() {
            let selector = comment::selector(item)?;
            let item_url = url(item)?.unwrap_or(primary_url);
            let text = prompt(item)?;
            if overall.is_empty() && text.is_empty() {
                return None;
            }
            let screenshot = if let Some(value) = item.get("screenshot") {
                let name = value.as_str()?;
                if screenshots.contains(&name) || !files.names().any(|file| file == name) {
                    return None;
                }
                screenshots.push(name);
                Some(name)
            } else {
                None
            };
            if !form.body.is_empty() {
                form.body.push_str("\n\n");
            }
            let mut metadata = format!("Element: {selector}");
            if item_url != primary_url {
                let _ = write!(metadata, "\nURL: {item_url}");
            }
            let fence = comment::fence(&metadata);
            let _ = write!(
                form.body,
                "## Element #{}\n\n{fence}text\n{metadata}\n{fence}\n\n",
                index + 1
            );
            let body = comment::body(item, text, screenshot)?;
            form.body.push_str(body.trim_start());
        }
        Some(Self {
            floor,
            path,
            form,
            page,
            files,
        })
    }

    pub const fn is_complete(&self) -> bool {
        self.files.is_complete()
    }

    pub fn add(&mut self, message: &Value) -> Result<(), String> {
        self.form.attach.push(self.files.add(message)?);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn message() -> Value {
        json!({
            "floor": "2", "path": "/work/game",
            "items": [{
                "prompt": "  Make it red\nNow ", "url": "https://example.com/", "title": "Shop",
                "target": {"selector": "button", "text": "a\r# b", "html": "<p>\n```\n</p>", "html_length": 100}
            }]
        })
    }

    #[test]
    fn one_item_keeps_comment_evidence_and_first_page_metadata() {
        let mut message = message();
        message["title"] = json!("  ");
        let batch = Batch::read("n", &message).unwrap();
        assert_eq!(batch.form.title, "Make it red");
        assert_eq!(batch.page.title.as_deref(), Some("Shop"));
        assert_eq!(batch.page.selector, "button");
        assert_eq!(batch.page.url, "https://example.com/");
        assert!(batch.is_complete());
        assert_eq!(
            batch.form.body,
            "## Element #1\n\n```text\nElement: button\n```\n\nMake it red\nNow\n\n> a\n> # b\n\n````html\n<p>\n```\n</p>\n````\n\n\
             The HTML is not complete. It has 100 characters, and only the first 12 are here."
        );
        message["title"] = json!("x".repeat(TITLE_MAX));
        message["items"][0]["title"] = json!("x".repeat(TITLE_MAX + 1));
        let batch = Batch::read("n", &message).unwrap();
        assert_eq!(batch.form.title, title_of(&"x".repeat(TITLE_MAX)));
        assert_eq!(batch.page.title, None);
    }

    #[test]
    fn overall_prompt_allows_optional_item_comments_and_supplies_the_title() {
        let mut message = message();
        message["prompt"] = json!(" Overall feedback\nWith details ");
        message["url"] = json!("https://example.com/fallback");
        let item = message["items"][0].as_object_mut().unwrap();
        item.remove("prompt");
        item.remove("url");
        let batch = Batch::read("n", &message).unwrap();
        assert_eq!(batch.form.title, "Overall feedback");
        assert_eq!(batch.page.url, "https://example.com/fallback");
        assert!(
            batch
                .form
                .body
                .starts_with("Overall feedback\nWith details\n\n## Element #1")
        );
        assert!(batch.form.body.contains("> # b"));
        message["title"] = json!("Explicit title");
        assert_eq!(
            Batch::read("n", &message).unwrap().form.title,
            "Explicit title"
        );
    }

    #[test]
    fn prompt_only_batches_use_top_level_page_metadata() {
        let mut message = json!({
            "floor": 2, "path": "/work/game", "prompt": "  A page report  ",
            "url": "https://example.com/", "page_title": "Shop", "items": [],
        });
        let batch = Batch::read("n", &message).unwrap();
        assert_eq!(batch.form.title, "A page report");
        assert_eq!(batch.form.body, "A page report");
        assert_eq!(batch.page.title.as_deref(), Some("Shop"));
        assert_eq!(batch.page.url, "https://example.com/");
        assert!(batch.page.selector.is_empty());
        message.as_object_mut().unwrap().remove("url");
        assert!(Batch::read("n", &message).is_err());
    }

    #[test]
    fn invalid_headers_and_items_are_refused() {
        for (path, value) in [
            ("/items", json!([])),
            ("/items/0/prompt", json!(" ")),
            ("/items/0/url", json!("missing-scheme")),
            ("/items/0/target/html", json!("")),
            ("/items/0/target/html_length", json!(-1)),
            ("/title", json!("one\ntwo")),
        ] {
            let mut message = message();
            if path == "/title" {
                message["title"] = value;
            } else {
                *message.pointer_mut(path).unwrap() = value;
            }
            assert!(Batch::read("n", &message).is_err(), "{path}");
        }
        for files in [
            json!(["a.txt"]),
            json!(["../a.png"]),
            json!(["a.png", "a.png"]),
            json!((0..9).map(|i| format!("{i}.png")).collect::<Vec<_>>()),
        ] {
            let mut message = message();
            message["files"] = files;
            assert!(Batch::read("n", &message).is_err());
        }
        let mut message = message();
        let mut item = message["items"][0].clone();
        item["screenshot"] = json!("a.png");
        message["items"] = json!([item, item]);
        assert!(Batch::read("n", &message).is_err());
        message["files"] = json!(["a.png"]);
        assert!(Batch::read("n", &message).is_err());
    }
}
