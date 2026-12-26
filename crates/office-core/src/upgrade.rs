//! The files of an older state: each ticket had its own folder with files. Now the printer has all files.

use serde_json::{Value, json};

use crate::ids::{FileId, TicketId};
use crate::printer::{FileOwner, is_safe_name};
use crate::ticket::VERSION;

/// In the state folder of the floor. Each ticket with files had a folder in it, with its number as the name.
pub const OLD_TICKETS_FOLDER: &str = "tickets";
const OLD_VERSION: u32 = 1;

/// A file in the folder of a ticket.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OldAttachment {
    /// The new data uses this ID. It has no entry in the printer yet.
    pub id: FileId,
    pub ticket: TicketId,
    /// In the folder of the ticket.
    pub file: String,
    pub name: String,
    pub owner: FileOwner,
    /// Unix time in seconds.
    pub at: i64,
}

/// Give the attachments of an old `tickets.json` the IDs after `last`. `None`: the data is not an old one.
/// Wrong parts stay, so that the reader of the new data finds them.
pub fn tickets(data: &[u8], last: Option<FileId>) -> Option<(Vec<u8>, Vec<OldAttachment>)> {
    let mut state: Value = serde_json::from_slice(data).ok()?;
    let version = state.get_mut("version")?;
    if *version != json!(OLD_VERSION) {
        return None;
    }
    *version = json!(VERSION);
    let (mut last, mut found) = (last, Vec::new());
    let tickets = state.get_mut("tickets").and_then(Value::as_array_mut);
    for ticket in tickets.into_iter().flatten() {
        let Some(number) = ticket["id"].as_u64() else {
            continue;
        };
        let number = u32::try_from(number).ok().and_then(TicketId::new);
        let owner = if ticket["source"].get("browser").is_some() {
            FileOwner::Browser
        } else {
            FileOwner::User
        };
        let at = ticket["created_at"].as_i64().unwrap_or_default();
        let files = ticket.get_mut("attachments").and_then(Value::as_array_mut);
        for attachment in files.into_iter().flatten() {
            let text = |key: &str| Some(attachment.get(key)?.as_str()?.to_owned());
            let (Some(ticket), Some(name), Some(file)) = (number, text("name"), text("file"))
            else {
                continue;
            };
            if !is_safe_name(&file) {
                continue;
            }
            last = FileId::after(last);
            let id = last?;
            attachment["file"] = json!(id);
            found.push(OldAttachment {
                id,
                ticket,
                file,
                name,
                owner: owner.clone(),
                at,
            });
        }
    }
    Some((state.to_string().into_bytes(), found))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ticket::TicketList;
    use crate::ticket::tests::list;

    fn old() -> Value {
        let mut state: Value = serde_json::from_slice(&list().to_json()).unwrap();
        state["version"] = json!(1);
        state["tickets"][1]["attachments"] = json!([
            {"name": "shot.png", "file": "shot-2.png"},
            {"name": "bad", "file": "../floor.json"},
        ]);
        state
    }

    #[test]
    fn old_attachments_get_new_ids() {
        let last = FileId::new(4);
        let (data, files) = tickets(old().to_string().as_bytes(), last).unwrap();
        let expected = OldAttachment {
            id: FileId::new(5).unwrap(),
            ticket: TicketId::new(2).unwrap(),
            file: "shot-2.png".into(),
            name: "shot.png".into(),
            owner: FileOwner::Browser,
            at: 5,
        };
        assert_eq!(files, [expected]);
        // The name that leaves its folder is damage.
        let error = TicketList::parse(&data, |_| true, |_| true).unwrap_err();
        assert!(
            error.starts_with("tickets[1].attachments[1].file"),
            "{error}"
        );
        let mut good = old();
        good["tickets"][1]["attachments"]
            .as_array_mut()
            .unwrap()
            .pop();
        let (data, _) = tickets(good.to_string().as_bytes(), last).unwrap();
        let list = TicketList::parse(&data, |id| id == files[0].id, |_| true).unwrap();
        assert!(list.uses(files[0].id));
    }

    #[test]
    fn a_new_file_stays_the_same() {
        assert_eq!(tickets(&list().to_json(), None), None);
        assert_eq!(tickets(b"[", None), None);
    }
}
