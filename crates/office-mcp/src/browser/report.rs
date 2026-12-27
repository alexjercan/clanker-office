//! A report that the user writes in a game that they develop. It becomes a ticket of the office of the game.
//! The text comes first, with the names of the files. Then each file comes in a message of its own.
//! Only the text is from the user. The game wrote all other texts, so they have limits.

use std::fmt::Write as _;

use office_core::printer::FileData;
use office_core::ticket::{
    ATTACHMENT_LINK, AttachmentData, GameReport, NewAttachment, TicketForm, TicketSource,
    check_names, title_of,
};
use serde_json::Value;

use super::bridge::ERROR_INVALID;
use super::comment::{decode_file, is_png, line};

const PATH_MAX: usize = 4096;
const LINE_MAX: usize = 512;
const FILES_MAX: usize = 8;
const PICTURE_END: &str = ".png";
const ERROR_IMAGE: &str = "A picture of the report is not a PNG image.";

pub struct Report {
    /// The folder of the game. The office with this project gets the ticket.
    pub path: String,
    nonce: String,
    form: TicketForm,
    source: GameReport,
    /// The names of the files that must still come, the next one last.
    missing: Vec<String>,
}

impl Report {
    pub fn read(nonce: &str, message: &Value) -> Result<Self, String> {
        Self::fields(nonce, message).ok_or_else(|| ERROR_INVALID.to_owned())
    }

    fn fields(nonce: &str, message: &Value) -> Option<Self> {
        let scene = match message.get("scene") {
            Some(_) => Some(line(message, "scene", LINE_MAX)?.to_owned()),
            None => None,
        };
        let files = message["files"].as_array()?;
        let mut missing = files
            .iter()
            .map(|name| name.as_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>()?;
        if missing.len() > FILES_MAX {
            return None;
        }
        check_names(missing.iter().map(String::as_str)).ok()?;
        let prompt = message["prompt"].as_str()?.trim();
        let mut body = prompt.to_owned();
        for name in missing.iter().filter(|name| name.ends_with(PICTURE_END)) {
            let _ = write!(body, "\n\n![{name}]({ATTACHMENT_LINK}{name})");
        }
        missing.reverse();
        let form = TicketForm {
            title: title_of(prompt),
            body,
            ..TicketForm::default()
        };
        (!form.title.is_empty()).then_some(Self {
            path: line(message, "path", PATH_MAX)?.to_owned(),
            nonce: nonce.to_owned(),
            form,
            source: GameReport {
                nonce: nonce.to_owned(),
                game: line(message, "game", LINE_MAX)?.to_owned(),
                scene,
            },
            missing,
        })
    }

    pub const fn is_complete(&self) -> bool {
        self.missing.is_empty()
    }

    pub fn nonce(&self) -> &str {
        &self.nonce
    }

    /// Take the next file. The files come in the order of their names in the report.
    pub fn add(&mut self, nonce: &str, message: &Value) -> Result<(), String> {
        let name = self
            .missing
            .pop()
            .filter(|name| nonce == self.nonce && message["name"] == name.as_str())
            .ok_or(ERROR_INVALID)?;
        let data = message["data"]
            .as_str()
            .and_then(decode_file)
            .ok_or(ERROR_INVALID)?;
        if name.ends_with(PICTURE_END) && !is_png(&data) {
            return Err(ERROR_IMAGE.to_owned());
        }
        self.form.attach.push(NewAttachment {
            name,
            data: AttachmentData::New(FileData::Bytes(data)),
        });
        Ok(())
    }

    pub fn into_ticket(self) -> (TicketForm, TicketSource) {
        (self.form, TicketSource::Game(self.source))
    }
}

#[cfg(test)]
mod tests {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use serde_json::json;

    use super::*;
    use crate::browser::comment::{FILE_MAX, TEST_PNG};

    fn message() -> Value {
        json!({
            "path": "/work/game", "prompt": "\nThe door is red\nNot blue ", "game": "Game 1.0",
            "scene": "First level", "files": ["screenshot.png", "log.txt"],
        })
    }

    fn file(name: &str, data: &[u8]) -> Value {
        json!({"name": name, "data": STANDARD.encode(data)})
    }

    #[test]
    fn a_report_becomes_a_ticket_with_its_files() {
        let mut report = Report::read("n", &message()).unwrap();
        assert_eq!(report.path, "/work/game");
        report
            .add("n", &json!({"name": "screenshot.png", "data": TEST_PNG}))
            .unwrap();
        assert!(!report.is_complete());
        report.add("n", &file("log.txt", b"")).unwrap();
        assert!(report.is_complete());
        let (form, source) = report.into_ticket();
        assert_eq!(form.title, "The door is red");
        assert_eq!(
            form.body,
            "The door is red\nNot blue\n\n![screenshot.png](attachment:screenshot.png)"
        );
        let names: Vec<_> = form.attach.iter().map(|file| &*file.name).collect();
        assert_eq!(names, ["screenshot.png", "log.txt"]);
        let expected = GameReport {
            nonce: "n".to_owned(),
            game: "Game 1.0".to_owned(),
            scene: Some("First level".to_owned()),
        };
        assert_eq!(source, TicketSource::Game(expected));
    }

    #[test]
    fn wrong_reports_are_refused() {
        for (key, value) in [
            ("prompt", json!(" \n")),
            ("path", json!("a\nb")),
            ("game", json!("a".repeat(LINE_MAX + 1))),
            ("scene", json!("a\nGame: b")),
            ("scene", json!(1)),
            ("files", json!("log.txt")),
            ("files", json!([1])),
            ("files", json!(["a.txt", "a.txt"])),
            ("files", json!(["sub/file.txt"])),
            ("files", json!(vec!["a"; FILES_MAX + 1])),
        ] {
            let mut message = message();
            message[key] = value;
            assert!(Report::read("n", &message).is_err(), "{key}");
        }
    }

    #[test]
    fn wrong_files_are_refused() {
        for (nonce, file, error) in [
            ("n", file("log.txt", b"a"), ERROR_INVALID),
            ("other", file("screenshot.png", b""), ERROR_INVALID),
            ("n", file("screenshot.png", b"GIF89a...."), ERROR_IMAGE),
            (
                "n",
                file("screenshot.png", b"\x89PNG\r\n\x1a\nabc"),
                ERROR_IMAGE,
            ),
            (
                "n",
                json!({"name": "screenshot.png", "data": "%%"}),
                ERROR_INVALID,
            ),
            (
                "n",
                file("screenshot.png", &vec![0; FILE_MAX + 1]),
                ERROR_INVALID,
            ),
        ] {
            let mut report = Report::read("n", &message()).unwrap();
            assert_eq!(report.add(nonce, &file).unwrap_err(), error);
        }
    }
}
