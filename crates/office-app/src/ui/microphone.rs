//! The microphone of a text box: its button, and the spoken text. There is one recording for the whole
//! office, so only one box has it. A box that a frame does not draw loses it.

use office_core::api::{DictationEvent, SettingsApi};
use office_core::ids::{AgentId, MailId, TicketId, TodoId};
use office_core::todo::TodoTarget;

use super::Ui;
use super::canvas::Rect;
use super::controls::ButtonKind;
use super::editor::Editor;
use crate::input::Key;
use crate::meetings::MeetingKind;

/// The width of the button is always the width of this label.
pub const MIC: &str = "Mic";
const RECORDING: &str = "Rec";
const FINISHING: &str = "...";

/// A box that can have the microphone. The same box for another subject is another field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Meeting(MeetingKind),
    Reply(MailId),
    NewMail,
    /// `None` is a new ticket.
    Ticket(Option<TicketId>),
    Todo(TodoTarget),
    /// A comment on a line of the work.
    Comment(TodoId),
    SendBack(TodoId),
    /// `None` is a new agent.
    Instructions(Option<AgentId>),
    /// The bug report.
    Feedback,
}

#[derive(Debug, Default)]
pub struct Microphone {
    field: Option<Field>,
    /// Submit the box after the last text.
    submits: bool,
    /// The last text is in the box now, and this frame submits it.
    is_due: bool,
    /// The frame drew the box.
    seen: bool,
}

impl Microphone {
    pub fn is_active(&self) -> bool {
        self.field.is_some()
    }

    /// Drop the recording.
    pub fn cancel(&mut self, settings: &dyn SettingsApi) {
        if self.field.is_some() {
            settings.cancel_dictation();
        }
        *self = Self::default();
    }

    /// Call it at the end of each frame.
    pub fn end_frame(&mut self, settings: &dyn SettingsApi) {
        self.is_due = false;
        if !std::mem::take(&mut self.seen) {
            self.cancel(settings);
        }
    }
}

/// The microphone for one box.
#[derive(Clone, Copy)]
pub struct Voice<'a> {
    settings: &'a dyn SettingsApi,
    field: Field,
}

impl<'a> Voice<'a> {
    pub fn new(settings: &'a dyn SettingsApi, field: Field) -> Self {
        Self { settings, field }
    }

    /// The box has the microphone, or waits for the last text.
    pub fn is_active(self, ui: &Ui) -> bool {
        ui.microphone.field == Some(self.field)
    }

    pub fn is_recording(self, ui: &Ui) -> bool {
        self.is_active(ui) && self.settings.dictation().recording
    }

    /// Call it in each frame that shows the box. It puts the new text at the end, and returns a problem.
    pub fn poll(self, ui: &mut Ui, editor: &mut Editor, text: &mut String) -> Option<String> {
        if !self.is_active(ui) {
            return None;
        }
        let microphone = &mut ui.microphone;
        microphone.seen = true;
        let mut problem = None;
        // Read the state first. After its end, all texts are in the list.
        let state = self.settings.dictation();
        for event in self.settings.drain_dictation() {
            match event {
                DictationEvent::Text(spoken) => editor.append_dictation(text, &spoken),
                DictationEvent::Error(error) => {
                    problem = Some(error);
                    microphone.submits = false;
                }
            }
        }
        if !state.recording && !state.transcribing {
            microphone.field = None;
            microphone.is_due = std::mem::take(&mut microphone.submits) && state.heard;
        }
        problem
    }

    /// The button. Ctrl+R does the same as a click. Returns the new text of the message line after a click: a
    /// problem, or nothing.
    pub fn button(self, ui: &mut Ui, area: Rect) -> Option<String> {
        let recording = self.is_recording(ui);
        let waiting = self.is_active(ui) && !recording;
        let (label, kind) = match (recording, waiting) {
            (true, _) => (RECORDING, ButtonKind::Danger),
            (false, true) => (FINISHING, ButtonKind::Plain),
            (false, false) => (MIC, ButtonKind::Plain),
        };
        let shortcut = ui.accept && !waiting && ui.input.control() && ui.input.pressed(Key::KEY_R);
        if !ui.button(label, "", area, !waiting, kind) && !shortcut {
            return None;
        }
        if recording {
            self.settings.stop_dictation();
            return Some(String::new());
        }
        // Another box can still have it.
        ui.microphone.cancel(self.settings);
        match self.settings.start_dictation() {
            Ok(()) => {
                ui.microphone.field = Some(self.field);
                ui.microphone.seen = true;
                Some(String::new())
            }
            Err(error) => Some(error),
        }
    }

    /// The button that submits the box works also while it records. `ready` is the rule without a recording.
    pub fn can_submit(self, ui: &Ui, ready: bool) -> bool {
        self.is_recording(ui) || ready && !self.is_active(ui)
    }

    /// Returns true if the box must be submitted now. While it records, a click stops the recording, and the box
    /// goes after the last text.
    pub fn submit(self, ui: &mut Ui, clicked: bool) -> bool {
        if clicked && self.is_recording(ui) {
            self.settings.stop_dictation();
            ui.microphone.submits = true;
            return false;
        }
        std::mem::take(&mut ui.microphone.is_due) || clicked && !self.is_active(ui)
    }

    /// Drop the recording of this box.
    pub fn cancel(self, ui: &mut Ui) {
        if self.is_active(ui) {
            ui.microphone.cancel(self.settings);
        }
    }
}
