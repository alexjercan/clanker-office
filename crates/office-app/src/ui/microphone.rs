//! The microphone of a text box: its button, and the spoken text. There is one recording for the whole
//! office, so only one box has it. It stays with its box while the user works in other windows. A box
//! that a frame does not draw loses it.

use office_core::api::{DictationEvent, SettingsApi};
use office_core::ids::{AgentId, MailId, TicketId, TodoId};
use office_core::todo::TodoTarget;

use super::Ui;
use super::canvas::Rect;
use super::controls::ButtonKind;
use super::editor::Editor;
use super::frame::WindowId;
use crate::input::Key;
use crate::meetings::MeetingKind;

/// The width of the button is always the width of this label.
pub const MIC: &str = "Mic";
pub const RECORDING: &str = "Rec";
pub const FINISHING: &str = "...";

/// A second recording must wait. The user sees which window records now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Request {
    /// The window without the recording. `None` is the room.
    pub window: Option<WindowId>,
    /// The button of its box.
    pub near: Option<Rect>,
}

/// A box that can have the microphone. The same box for another subject is another field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    /// The message or the answer to an agent.
    Chat(AgentId),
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
    /// The window of the box. The bug report has none.
    window: Option<WindowId>,
    /// The time of the start.
    since: f64,
    /// Submit the box after the last text.
    submits: bool,
    /// The last text is in this box now, and this frame submits it.
    due: Option<Field>,
    /// The frame drew the box.
    seen: bool,
    pub request: Option<Request>,
}

impl Microphone {
    pub fn is_active(&self) -> bool {
        self.field.is_some()
    }

    pub fn holds(&self, field: Field) -> bool {
        self.field == Some(field)
    }

    /// The window of the open recording, or of the last text that is not there yet.
    pub fn window(&self) -> Option<WindowId> {
        self.window.filter(|_| self.is_active())
    }

    /// The box of another window has it.
    pub fn is_elsewhere(&self, window: Option<WindowId>) -> bool {
        self.is_active() && self.window != window
    }

    /// Seconds since the start.
    pub fn duration(&self, elapsed: f64) -> f64 {
        elapsed - self.since
    }

    /// The frame shows the box.
    pub fn see(&mut self) {
        self.seen = true;
    }

    /// The box has the last text.
    pub fn release(&mut self) {
        self.field = None;
        self.request = None;
    }

    /// End the recording. The last text still goes to its box.
    pub fn stop(&mut self, settings: &dyn SettingsApi) {
        self.request = None;
        if self.is_active() && settings.dictation().recording {
            settings.stop_dictation();
        }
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
        self.due = None;
        if !std::mem::take(&mut self.seen) {
            self.cancel(settings);
        }
    }
}

impl Ui {
    /// The window records, or waits for its last text.
    pub fn has_recording(&self) -> bool {
        let window = self.microphone.window();
        window.is_some() && window == self.window
    }

    /// Escape in the window that records stops the recording. The window stays. `has_back` tells that Escape
    /// shows the page before, so the box must get its last text first. A window that closes waits for it.
    pub fn escape_stops_recording(&mut self, settings: &dyn SettingsApi, has_back: bool) -> bool {
        if !self.has_recording() {
            return false;
        }
        let records = settings.dictation().recording;
        self.microphone.stop(settings);
        records || has_back
    }

    /// Another window has the last words of its recording soon, so the button waits.
    pub fn microphone_is_busy(&self, settings: &dyn SettingsApi) -> bool {
        self.microphone.is_elsewhere(self.window) && !settings.dictation().recording
    }

    /// Start to record for a box. Returns true if the box has the microphone now. If another window records,
    /// the user must decide first.
    pub fn start_recording(
        &mut self,
        settings: &dyn SettingsApi,
        field: Field,
        button: Rect,
    ) -> Result<bool, String> {
        if self.microphone.is_elsewhere(self.window) {
            self.microphone.request = Some(Request {
                window: self.window,
                near: Some(button),
            });
            return Ok(false);
        }
        // Another box of the same window can still have it.
        self.microphone.cancel(settings);
        settings.start_dictation()?;
        self.microphone = Microphone {
            field: Some(field),
            window: self.window,
            since: self.clock.elapsed,
            seen: true,
            ..Microphone::default()
        };
        Ok(true)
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
        ui.microphone.holds(self.field)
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
        microphone.see();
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
            microphone.release();
            let is_due = std::mem::take(&mut microphone.submits) && state.heard;
            microphone.due = is_due.then_some(self.field);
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
        let enabled = !waiting && !ui.microphone_is_busy(self.settings);
        let shortcut = ui.accept && enabled && ui.input.control() && ui.input.pressed(Key::KEY_R);
        if !ui.button(label, "", area, enabled, kind) && !shortcut {
            return None;
        }
        if recording {
            self.settings.stop_dictation();
            return Some(String::new());
        }
        let started = ui.start_recording(self.settings, self.field, area);
        Some(started.err().unwrap_or_default())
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
        ui.microphone
            .due
            .take_if(|due| *due == self.field)
            .is_some()
            || clicked && !self.is_active(ui)
    }

    /// Drop the recording of this box.
    pub fn cancel(self, ui: &mut Ui) {
        if self.is_active(ui) {
            ui.microphone.cancel(self.settings);
        }
    }
}
