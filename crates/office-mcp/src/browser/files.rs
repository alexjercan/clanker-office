//! Ordered attachment frames shared by browser batches and game reports.

use office_core::printer::FileData;
use office_core::ticket::{AttachmentData, NewAttachment, check_names};
use serde_json::Value;

use super::bridge::ERROR_INVALID;
use super::comment::{decode_file, is_png};

const FILES_MAX: usize = 8;
const ERROR_IMAGE: &str = "A picture of the report is not a PNG image.";

#[derive(Default)]
pub(super) struct Files(Vec<String>);

pub(super) fn is_picture(name: &str) -> bool {
    name.ends_with(".png")
}

impl Files {
    pub fn read(value: &Value) -> Option<Self> {
        let items = value.as_array()?;
        if items.len() > FILES_MAX {
            return None;
        }
        let names = items
            .iter()
            .map(Value::as_str)
            .collect::<Option<Vec<_>>>()?;
        check_names(names.iter().copied()).ok()?;
        Some(Self(names.into_iter().rev().map(str::to_owned).collect()))
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.iter().rev().map(String::as_str)
    }

    pub const fn is_complete(&self) -> bool {
        self.0.is_empty()
    }

    pub fn add(&mut self, message: &Value) -> Result<NewAttachment, String> {
        let attachment = self.add_external(message)?;
        if let AttachmentData::New(FileData::Bytes(data)) = &attachment.data
            && is_picture(&attachment.name)
            && !is_png(data)
        {
            return Err(ERROR_IMAGE.to_owned());
        }
        Ok(attachment)
    }

    pub fn add_external(&mut self, message: &Value) -> Result<NewAttachment, String> {
        let name = self
            .0
            .pop()
            .filter(|name| message["name"] == name.as_str())
            .ok_or(ERROR_INVALID)?;
        let data = message["data"]
            .as_str()
            .and_then(decode_file)
            .ok_or(ERROR_INVALID)?;
        Ok(NewAttachment {
            name,
            data: AttachmentData::New(FileData::Bytes(data)),
        })
    }
}
