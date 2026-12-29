//! The editor for a Markdown text with attachments: a ticket, a to-do or a mail with a title, or a reply in a
//! chain of messages.
use std::ops::Range;
use std::path::{Path, PathBuf};

use office_core::ids::FileId;
use office_core::mail::MailForm;
use office_core::printer::{FileData, FileView, PrinterView};
use office_core::ticket::{
    ATTACHMENT_LINK, AttachmentData, AttachmentView, NewAttachment, TicketForm, attachment_name,
};
use office_core::todo::{TodoFields, TodoForm};

use super::canvas::Rect;
use super::controls::{ButtonKind, FIELD_PAD};
use super::document::{
    ATTACH, CHIP_ROWS, ChipAction, ChipChange, Chips, Document, File, Paper, is_image,
};
use super::editor::Editor;
use super::microphone::{MIC, Voice};
use super::picker::{self, Picker};
use super::selection::TextId;
use super::todos::take_row;
use super::{GAP, Ui, columns};
use crate::assets::Sheet;
use crate::input::{HiddenPointer, Key};
use crate::preview::{FileKind, Gallery, Pasted, size_text};

/// In a lower area, the form uses fewer rows for the files and the labels.
const LOW_ROWS: i32 = 14;
/// The height of the text field of a reply, with its border.
const REPLY_ROWS: i32 = 10;
/// It gets lower if the chain has little space, but not lower than this.
const REPLY_LEAST_ROWS: i32 = 3;
const WRITE: &str = "Write";
const PREVIEW: &str = "Preview";
const CANCEL: &str = "Cancel";
/// The text of a reply.
pub const MESSAGE: &str = "Message";
const ATTACH_ANOTHER: &str = "+ Attach another file...";
/// The rows of the list that opens after an `@`.
pub const MENTION: &str = "Mention";
/// Of an image from the clipboard.
pub const PASTED_NAME: &str = "image.png";
const MENTION_SIGN: char = '@';
/// An `@` after another character is a part of a word, such as an email address.
const BEFORE_MENTION: &str = "([{\"'";
const LINK_MIDDLE: &str = "](";
const MENTION_COLUMNS: i32 = 34;
const MENTION_ROWS: usize = 6;

#[derive(Clone, Debug)]
enum Source {
    /// The saved text has it already.
    Kept(FileId, PathBuf),
    /// The printer has it already.
    Stored(FileId, PathBuf),
    File(PathBuf),
    Pasted(Box<Pasted>),
}

#[derive(Clone, Debug)]
struct Attached {
    name: String,
    source: Source,
}

impl Attached {
    fn kept(file: &AttachmentView) -> Self {
        Self {
            name: file.name.clone(),
            source: Source::Kept(file.file, file.path.clone()),
        }
    }

    fn is(&self, saved: &AttachmentView) -> bool {
        matches!(self.source, Source::Kept(file, _) if file == saved.file)
            && self.name == saved.name
    }

    fn path(&self) -> Option<&Path> {
        match &self.source {
            Source::Kept(_, path) | Source::Stored(_, path) | Source::File(path) => Some(path),
            Source::Pasted(_) => None,
        }
    }

    fn stored(&self) -> Option<FileId> {
        match self.source {
            Source::Kept(file, _) | Source::Stored(file, _) => Some(file),
            Source::File(_) | Source::Pasted(_) => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Write,
    Preview,
}

/// The open list of the attachments.
#[derive(Clone, Debug)]
struct Mention {
    /// The place of the `@` in the text.
    start: usize,
    /// A row of the list. `None` if no name fits the typed text.
    selected: Option<usize>,
    /// Where the last frame drew it.
    area: Option<Rect>,
}

/// A choice in the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    File(usize),
    Another,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Cancel,
    Submit,
}

/// The input for the open list of the attachments.
#[derive(Debug)]
pub struct Held {
    choice: Option<Choice>,
    /// The list is in front of the controls below it.
    pointer: Option<HiddenPointer>,
}

/// The fields of a text with a title. A field and its label have the same name.
#[derive(Debug)]
pub struct Labels {
    pub title: &'static str,
    pub text: &'static str,
    /// The label of the title is always at the left of its field.
    pub is_beside: bool,
    /// The title alone is not enough.
    pub needs_text: bool,
    /// Enter in the title works like the button at the end.
    pub enter_submits: bool,
    /// The button for a file is in the row of the last buttons, and the files are above the text.
    pub has_one_row: bool,
}

impl Labels {
    pub const TICKET: Self = Self {
        title: "Title",
        text: "Description",
        is_beside: false,
        needs_text: false,
        enter_submits: false,
        has_one_row: false,
    };
    pub const TODO: Self = Self {
        enter_submits: true,
        has_one_row: true,
        ..Self::TICKET
    };
    pub const MAIL: Self = Self {
        title: "Subject",
        text: MESSAGE,
        is_beside: true,
        needs_text: true,
        enter_submits: false,
        has_one_row: false,
    };

    /// The space for the label at the left of the title.
    pub fn indent(&self, ui: &Ui) -> f32 {
        ((columns(self.title) + 1) * ui.cell) as f32
    }
}

/// What the owner of the editor wants of it.
#[derive(Clone, Copy)]
pub struct Task<'a> {
    pub labels: &'a Labels,
    /// The button at the end.
    pub submit: &'a str,
    /// The rule of the owner for this button.
    pub can_submit: bool,
    /// The old text is on its way. Nothing can change now.
    pub is_busy: bool,
    /// The user can also attach its files.
    pub printer: &'a PrinterView,
    pub voice: Voice<'a>,
}

/// What the user edits.
#[derive(Debug, Default)]
struct Saved {
    title: String,
    body: String,
    files: Vec<AttachmentView>,
}

#[derive(Debug, Default)]
pub struct Composer {
    title: String,
    body: String,
    title_edit: Editor,
    body_edit: Editor,
    /// The next frame without a click gives the focus to the title, or to the text of a reply.
    takes_focus: bool,
    /// The user changed the text since the last call of `take_change`.
    changed: bool,
    files: Vec<Attached>,
    saved: Saved,
    mode: Mode,
    /// The pointer is over the preview, and the wheel moves it.
    preview_takes_wheel: bool,
    mention: Option<Mention>,
    /// The place of the `@` in this frame.
    sign: Option<Rect>,
    /// With the part of the text that the link of the file replaces. Without it, the text stays the same.
    picker: Option<(Picker, Option<Range<usize>>)>,
    /// Where the picker starts.
    folder: PathBuf,
    chips: Chips,
    document: Document,
    gallery: Gallery,
}

fn link(name: &str) -> String {
    let sign = if is_image(name) { "!" } else { "" };
    format!("{sign}[{name}]({ATTACHMENT_LINK}{name})")
}

/// The links to attachments in a text.
fn links(text: &str) -> Vec<Range<usize>> {
    let middle = format!("{LINK_MIDDLE}{ATTACHMENT_LINK}");
    let mut links: Vec<Range<usize>> = Vec::new();
    for (at, _) in text.match_indices(&middle) {
        let from = links.last().map_or(0, |link| link.end);
        if at < from {
            continue;
        }
        let line = text[from..at]
            .rfind('\n')
            .map_or(from, |end| from + end + 1);
        let Some(open) = text[line..at].rfind('[').map(|open| line + open) else {
            continue;
        };
        let rest = &text[at..];
        let Some(end) = rest
            .find([')', '\n'])
            .filter(|end| rest[*end..].starts_with(')'))
        else {
            continue;
        };
        let start = if text[line..open].ends_with('!') {
            open - 1
        } else {
            open
        };
        links.push(start..at + end + 1);
    }
    links
}

fn uses(text: &str, name: &str) -> bool {
    let end = format!("{LINK_MIDDLE}{ATTACHMENT_LINK}{name})");
    links(text)
        .into_iter()
        .any(|link| text[link].ends_with(&end))
}

/// The place of the `@` whose word ends at the caret.
fn mention_start(text: &str, caret: usize) -> Option<usize> {
    let before = &text[..caret];
    let start = before.rfind(MENTION_SIGN)?;
    if before[start..].contains(char::is_whitespace) {
        return None;
    }
    let last = before[..start].chars().next_back();
    let begins = |c: char| c.is_whitespace() || BEFORE_MENTION.contains(c);
    last.is_none_or(begins).then_some(start)
}

impl Composer {
    /// For a new text. `folder` is the place where the user looks for files first.
    pub fn new(folder: &Path) -> Self {
        Self {
            takes_focus: true,
            folder: folder.to_owned(),
            ..Self::default()
        }
    }

    pub fn edit(folder: &Path, title: &str, body: &str, files: &[AttachmentView]) -> Self {
        Self {
            title: title.to_owned(),
            body: body.to_owned(),
            title_edit: Editor::at_end(title, false, 0.0),
            body_edit: Editor::at_end(body, false, 0.0),
            files: files.iter().map(Attached::kept).collect(),
            saved: Saved {
                title: title.to_owned(),
                body: body.to_owned(),
                files: files.to_vec(),
            },
            folder: folder.to_owned(),
            ..Self::default()
        }
    }

    /// Someone else can change the saved text. Take the parts that the user did not change.
    pub fn refresh(&mut self, title: &str, body: &str, files: &[AttachmentView]) {
        let saved = &mut self.saved;
        for (text, saved, new) in [
            (&mut self.title, &mut saved.title, title),
            (&mut self.body, &mut saved.body, body),
        ] {
            if *saved != new {
                if text == saved {
                    new.clone_into(text);
                }
                new.clone_into(saved);
            }
        }
        if saved.files != files {
            let is_old = |file: &Attached| !matches!(file.source, Source::Kept(..));
            self.files
                .retain(|file| is_old(file) || files.iter().any(|new| file.is(new)));
            let new = files.iter().filter(|file| !saved.files.contains(file));
            self.files.extend(new.map(Attached::kept));
            saved.files = files.to_vec();
        }
    }

    pub fn has_changes(&self) -> bool {
        let saved = &self.saved;
        let has_file = |saved: &AttachmentView| self.files.iter().any(|file| file.is(saved));
        self.title != saved.title
            || self.body != saved.body
            || self.files.len() != saved.files.len()
            || !saved.files.iter().all(has_file)
    }

    /// The user comes back to a reply, and can write on at the same place.
    pub fn resume(&mut self) {
        self.takes_focus = self.mode == Mode::Write && self.picker.is_none();
    }

    pub fn is_loading(&self) -> bool {
        // The picker covers the files.
        match &self.picker {
            Some((picker, _)) => picker.is_loading(),
            None => self.gallery.is_loading(),
        }
    }

    /// The user types text here, so the arrow keys are not for a list.
    pub fn has_focus(&self) -> bool {
        self.title_edit.focused || self.body_edit.focused || self.picker.is_some()
    }

    /// The new files for the engine.
    fn new_files(&self) -> Vec<NewAttachment> {
        let attach = |file: &Attached| {
            let data = match &file.source {
                Source::Kept(..) => return None,
                Source::Stored(file, _) => AttachmentData::Printer(*file),
                Source::File(path) => AttachmentData::New(FileData::Path(path.clone())),
                Source::Pasted(image) => AttachmentData::New(FileData::Bytes(image.png.clone())),
            };
            let name = file.name.clone();
            Some(NewAttachment { name, data })
        };
        self.files.iter().filter_map(attach).collect()
    }

    /// The content of a reply for the engine.
    pub fn message(&self) -> MailForm {
        MailForm {
            body: self.body.clone(),
            attach: self.new_files(),
            needs_answer: false,
        }
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    /// The file browser covers the editor.
    pub fn is_picking(&self) -> bool {
        self.picker.is_some()
    }

    /// There is no text and no file.
    pub fn is_empty(&self) -> bool {
        self.body.trim().is_empty() && self.files.is_empty()
    }

    /// The names of the saved attachments that the user removed.
    fn removed_files(&self) -> Vec<String> {
        let is_gone = |saved: &&AttachmentView| !self.files.iter().any(|file| file.is(saved));
        let gone = self.saved.files.iter().filter(is_gone);
        gone.map(|file| file.name.clone()).collect()
    }

    /// The content of a ticket for the engine.
    pub fn form(&self) -> TicketForm {
        TicketForm {
            title: self.title.clone(),
            body: self.body.clone(),
            attach: self.new_files(),
            detach: self.removed_files(),
        }
    }

    /// The changes of a to-do for the engine. The other fields are not here.
    pub fn todo_form(&self) -> TodoForm {
        let saved = &self.saved;
        TodoForm {
            fields: TodoFields {
                title: (self.title != saved.title).then(|| self.title.clone()),
                description: (self.body != saved.body).then(|| self.body.clone()),
                ..TodoFields::default()
            },
            attach: self.new_files(),
            detach: self.removed_files(),
        }
    }

    /// Escape closes the list or the file browser first. Returns false if there is none.
    pub fn escape(&mut self) -> bool {
        self.mention.take().is_some() || self.picker.take().is_some()
    }

    /// Files that the user dropped on the window.
    pub fn drop_files(&mut self, paths: Vec<PathBuf>, elapsed: f64) {
        self.picker = None;
        let names: Vec<String> = paths.into_iter().map(|path| self.attach(path)).collect();
        self.link(&names, None, elapsed);
    }

    /// Returns the name in the text.
    fn attach(&mut self, path: PathBuf) -> String {
        let taken: Vec<&str> = self.files.iter().map(|file| file.name.as_str()).collect();
        let name = NewAttachment::from_file(path.clone(), &taken).name;
        self.files.push(Attached {
            name: name.clone(),
            source: Source::File(path),
        });
        name
    }

    /// Returns the name in the text. The same file of the printer is an attachment only once.
    fn attach_stored(&mut self, view: &FileView) -> String {
        let id = view.file.id;
        let mut files = self.files.iter();
        if let Some(known) = files.find(|file| file.stored() == Some(id)) {
            return known.name.clone();
        }
        let name = self.free_name(&view.file.name);
        self.files.push(Attached {
            name: name.clone(),
            source: Source::Stored(id, view.path.clone()),
        });
        name
    }

    fn free_name(&self, wanted: &str) -> String {
        let is_free = |name: &str| self.files.iter().all(|file| file.name != name);
        attachment_name(wanted, is_free)
    }

    fn attach_image(&mut self, image: Pasted, elapsed: f64) {
        let name = self.free_name(PASTED_NAME);
        self.files.push(Attached {
            name: name.clone(),
            source: Source::Pasted(Box::new(image)),
        });
        self.link(&[name], None, elapsed);
    }

    /// Put the links in the text, at the caret or in place of a part. Then the user writes on.
    fn link(&mut self, names: &[String], part: Option<Range<usize>>, elapsed: f64) {
        let links: Vec<String> = names.iter().map(|name| link(name)).collect();
        let edit = &mut self.body_edit;
        edit.keep_caret(&self.body);
        let part = part.unwrap_or(edit.caret..edit.caret);
        (edit.anchor, edit.caret) = (part.start, part.end);
        edit.replace(&mut self.body, &links.join("\n"));
        edit.focus(elapsed);
        self.title_edit.focused = false;
        self.takes_focus = false;
        self.changed = true;
        self.mode = Mode::Write;
        self.mention = None;
    }

    /// Call it in each frame. A problem goes to `report`.
    pub fn update(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        task: Task,
        mut report: impl FnMut(String),
    ) -> Option<Answer> {
        self.listen(ui, task.voice, &mut report);
        if task.is_busy {
            // The picture stays, but no control works.
            let accept = std::mem::take(&mut ui.accept);
            self.draw(ui, area, task, &mut report);
            ui.accept = accept;
            return None;
        }
        if self.pick(ui, area, task.printer) {
            return None;
        }
        self.draw(ui, area, task, &mut report)
    }

    /// Take the spoken text. Call it in each frame, also while the file browser is open.
    pub fn listen(&mut self, ui: &mut Ui, voice: Voice, report: &mut impl FnMut(String)) {
        let length = self.body.len();
        if let Some(problem) = voice.poll(ui, &mut self.body_edit, &mut self.body) {
            report(problem);
        }
        self.changed |= self.body.len() != length;
    }

    /// The file browser covers everything else. Returns false if it is not open.
    pub fn pick(&mut self, ui: &mut Ui, area: Rect, printer: &PrinterView) -> bool {
        let Some((picker, _)) = &mut self.picker else {
            return false;
        };
        if let Some(answer) = picker.update(ui, area, printer) {
            self.take_picked(ui, answer, printer);
        }
        true
    }

    fn take_picked(&mut self, ui: &Ui, answer: picker::Answer, printer: &PrinterView) {
        let part = self.picker.take().and_then(|(_, part)| part);
        self.body_edit.focus(ui.clock.elapsed);
        self.mode = Mode::Write;
        let name = match answer {
            picker::Answer::Cancel => return,
            picker::Answer::File(path) => {
                if let Some(folder) = path.parent() {
                    self.folder = folder.to_owned();
                }
                self.attach(path)
            }
            picker::Answer::Stored(file) => match printer.get(file) {
                Some(view) => self.attach_stored(view),
                None => return,
            },
        };
        if part.is_some() {
            self.link(&[name], part, ui.clock.elapsed);
        }
    }

    fn draw(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        task: Task,
        report: &mut impl FnMut(String),
    ) -> Option<Answer> {
        let held = self.hold(ui);
        let labels = task.labels;

        let (gap, button) = (GAP as f32, ui.button_height() as f32);
        let mut space = area;
        let is_low = area.height < (LOW_ROWS * ui.line) as f32;
        let muted = ui.theme.muted;
        let field = (ui.line + 2 * FIELD_PAD) as f32;
        let row = if is_low || labels.is_beside {
            let mut row = take_row(&mut space, field, gap);
            ui.label(labels.title, row, muted);
            let label = labels.indent(ui);
            row.x += label;
            row.width -= label;
            row
        } else {
            let row = take_row(&mut space, ui.line as f32, 0.0);
            ui.label(labels.title, row, muted);
            take_row(&mut space, field, gap)
        };
        self.draw_title(ui, labels.title, row, "");
        let buttons = Rect {
            y: space.bottom() - button,
            height: button,
            ..space
        };
        space.height -= button + gap;
        let chip_rows = if is_low { 1 } else { CHIP_ROWS };
        self.draw_text(ui, space, task, chip_rows, report);
        let writes = self.mode == Mode::Write;
        if writes && ui.accept && ui.input.pressed(Key::KEY_TAB) {
            let elapsed = ui.clock.elapsed;
            let (from, to) = if self.body_edit.focused {
                (&mut self.body_edit, &mut self.title_edit)
            } else {
                (&mut self.title_edit, &mut self.body_edit)
            };
            from.focused = false;
            to.focus(elapsed);
        }
        let answer = self.draw_buttons(ui, buttons, task);
        self.release(ui, area, held);
        answer
    }

    /// The field of the title. A new text begins here.
    pub fn draw_title(&mut self, ui: &mut Ui, name: &str, row: Rect, hint: &str) {
        // Before the field takes the input, so that no typed character is lost. The click that opened the
        // editor can still be in this frame, and it removes the focus.
        if !ui.input.clicked() && std::mem::take(&mut self.takes_focus) {
            self.title_edit.focus(ui.clock.elapsed);
        }
        ui.line_field(name, &mut self.title_edit, &mut self.title, row, hint);
    }

    /// The text with its buttons above it, and its files.
    pub fn draw_text(
        &mut self,
        ui: &mut Ui,
        mut space: Rect,
        task: Task,
        chip_rows: usize,
        report: &mut impl FnMut(String),
    ) {
        let label = task.labels.text;
        let row = take_row(&mut space, ui.button_height() as f32, GAP as f32);
        let writes = self.draw_modes(ui, label, row, task.voice, report);
        self.chips.rows = chip_rows;
        let has_one_row = task.labels.has_one_row;
        let change = match (task.is_busy, has_one_row) {
            (true, _) => ChipChange::Nothing,
            (false, true) => ChipChange::Remove,
            (false, false) => ChipChange::RemoveAndAttach,
        };
        let height = self.files_height(ui, space.width, chip_rows, change);
        let shown = views(&self.files, &self.gallery);
        let action = if has_one_row && height > 0.0 {
            let mut top = take_row(&mut space, height - GAP as f32, GAP as f32);
            self.chips.update(ui, &mut top, &shown, change)
        } else {
            self.chips.update(ui, &mut space, &shown, change)
        };
        drop(shown);
        self.preview_takes_wheel = self.mode == Mode::Preview && ui.hovers(space);
        match self.mode {
            Mode::Write => self.write(ui, label, space),
            Mode::Preview => {
                let shown = views(&self.files, &self.gallery);
                let paper = Paper::new(PREVIEW, TextId::Draft, &self.body, &shown);
                let clicked = self.document.draw(ui, space, paper);
                // The user still writes, so the window stays. An image of the clipboard has no file.
                if let Some(path) = clicked.and_then(|index| shown[index].path) {
                    ui.opened = Some(path.to_owned());
                }
            }
        }
        // The click on the button took the focus from the field.
        if writes {
            self.body_edit.focus(ui.clock.elapsed);
        }
        self.change_files(ui, action, report);
    }

    /// The height of the files of a form with one row of buttons, with the space at one side.
    pub fn chips_height(&self, ui: &Ui, width: f32) -> f32 {
        self.files_height(ui, width, CHIP_ROWS, ChipChange::Remove)
    }

    fn files_height(&self, ui: &Ui, width: f32, rows: usize, change: ChipChange) -> f32 {
        let shown = views(&self.files, &self.gallery);
        let most = rows as i32 * (ui.button_height() + GAP);
        Chips::height(ui, width, &shown, change).min(most) as f32
    }

    /// The fields that the user can write in, from the top.
    pub fn editors(&mut self) -> (&mut Editor, Option<&mut Editor>) {
        let writes = self.mode == Mode::Write;
        (&mut self.title_edit, writes.then_some(&mut self.body_edit))
    }

    /// Call it before the controls that the list of the attachments can cover. The list takes its input first.
    pub fn hold(&mut self, ui: &mut Ui) -> Held {
        let paths = self.files.iter().filter_map(Attached::path);
        self.gallery.show(paths, ui.clock.elapsed);
        self.sign = None;
        let choice = self.take_mention_keys(ui);
        let list = self.mention.as_ref().and_then(|mention| mention.area);
        let is_over = list.is_some_and(|list| list.contains(ui.input.mouse()));
        let pointer = is_over.then(|| ui.input.take_pointer());
        Held { choice, pointer }
    }

    /// Call it after these controls. The list stays in `area`.
    pub fn release(&mut self, ui: &mut Ui, area: Rect, held: Held) {
        if let Some(image) = ui.pasted.take_if(|_| ui.accept) {
            self.attach_image(image, ui.clock.elapsed);
        }
        if let Some(pointer) = held.pointer {
            ui.input.give_pointer(pointer);
        }
        let clicked = self.draw_mention(ui, area);
        if let Some(choice) = held.choice.or(clicked) {
            self.choose(ui, choice);
        }
    }

    /// The user changed the text since the last call.
    pub fn take_change(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    /// The pointer is over the text, and the wheel moves this text and not the area around it.
    pub fn takes_wheel(&self) -> bool {
        match self.mode {
            Mode::Write => self.body_edit.takes_wheel,
            Mode::Preview => self.preview_takes_wheel,
        }
    }

    /// The height of a reply. `room` is the visible height of the chain.
    pub fn reply_height(&mut self, ui: &Ui, width: i32, room: i32) -> i32 {
        let shown = views(&self.files, &self.gallery);
        let button = ui.button_height() + GAP;
        let chips = Chips::height(ui, width as f32, &shown, ChipChange::RemoveAndAttach);
        let free = room - button - chips - 2 * GAP;
        let least = REPLY_LEAST_ROWS * ui.line;
        let mut field = (REPLY_ROWS * ui.line).min(free).max(least);
        if self.mode == Mode::Preview {
            let inset = 2 * (ui.border + GAP);
            let text = self
                .document
                .layout(ui, width - inset, &self.body, &shown, None);
            field = field.max(text + inset);
        }
        button + field + chips + GAP + ui.border + GAP
    }

    /// Draw a reply as a part of the chain. `area` has the height of `reply_height`. Call `hold` before, and
    /// `release` after the chain.
    pub fn draw_reply(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        label: &str,
        is_busy: bool,
        voice: Voice,
        report: &mut impl FnMut(String),
    ) {
        let accept = ui.accept;
        ui.accept &= !is_busy;
        let mut space = area;
        let row = take_row(&mut space, ui.button_height() as f32, GAP as f32);
        let writes = self.draw_modes(ui, label, row, voice, report);
        // Before the field, so that it gets the first keys.
        if !ui.input.clicked() && std::mem::take(&mut self.takes_focus) {
            self.body_edit.focus(ui.clock.elapsed);
        }

        let border = ui.border as f32;
        space.height -= border + GAP as f32;
        let color = ui.theme.heading;
        let line = Rect {
            y: space.bottom(),
            height: border,
            ..space
        };
        ui.fill(line, color);
        space.height -= GAP as f32;
        let shown = views(&self.files, &self.gallery);
        self.chips.rows = Chips::all().rows;
        let action = self
            .chips
            .update(ui, &mut space, &shown, ChipChange::RemoveAndAttach);
        match self.mode {
            Mode::Write => {
                drop(shown);
                self.write(ui, MESSAGE, space);
            }
            Mode::Preview => {
                ui.sunken(space, false);
                let inside = space.shrink((ui.border + GAP) as f32);
                let y = inside.y as i32;
                ui.begin_clip(inside);
                let clicked = self
                    .document
                    .draw_rows(ui, TextId::Draft, inside, y, &shown, None);
                ui.end_clip();
                if let Some(path) = clicked.and_then(|index| shown[index].path) {
                    ui.opened = Some(path.to_owned());
                }
            }
        }
        if writes {
            self.body_edit.focus(ui.clock.elapsed);
        }
        self.change_files(ui, action, report);
        ui.accept = accept;
    }

    /// Returns true if the user wants to write now.
    fn draw_modes(
        &mut self,
        ui: &mut Ui,
        label: &str,
        row: Rect,
        voice: Voice,
        report: &mut impl FnMut(String),
    ) -> bool {
        let mut writes = false;
        let muted = ui.theme.muted;
        let mut right = row.right();
        for (mode, name) in [(Mode::Preview, PREVIEW), (Mode::Write, WRITE)] {
            let kind = if self.mode == mode {
                ButtonKind::Primary
            } else {
                ButtonKind::Plain
            };
            let place = ui.from_right(&mut right, row.y, name);
            if ui.button(name, "", place, true, kind) {
                self.mode = mode;
                self.mention = None;
                self.body_edit.focused = false;
                writes = mode == Mode::Write;
            }
        }
        let place = ui.from_right(&mut right, row.y, MIC);
        if let Some(message) = voice.button(ui, place) {
            report(message);
            // The user can write on after the click.
            writes = self.mode == Mode::Write;
        }
        let width = right - row.x;
        ui.label(label, Rect { width, ..row }, muted);
        writes
    }

    fn write(&mut self, ui: &mut Ui, name: &str, area: Rect) {
        let before = self.body.clone();
        let pastes = ui.input.wants_paste();
        let mention = &mut self.mention;
        let place = ui.marked_field(
            name,
            &mut self.body_edit,
            &mut self.body,
            area,
            links,
            |editor, text| {
                let changed = text
                    .bytes()
                    .zip(before.bytes())
                    .take_while(|(new, old)| new == old)
                    .count();
                let is_caret = editor.focused && editor.caret == editor.anchor;
                let start = mention_start(text, editor.caret).filter(|_| is_caret);
                let is_open = mention.as_ref().map(|mention| mention.start);
                match start {
                    // It opens only for an `@` that the user types now.
                    Some(start) if is_open != Some(start) => {
                        *mention =
                            (text != before && start >= changed && !pastes).then_some(Mention {
                                start,
                                selected: None,
                                area: None,
                            });
                    }
                    Some(_) => {}
                    None => *mention = None,
                }
                mention.as_ref().map(|mention| mention.start)
            },
        );
        // The user can scroll it out of the view.
        self.sign = place.filter(|sign| ui.is_visible(sign.center()));
        if self.body != before {
            self.changed = true;
            self.select_first();
        }
        ui.takes_images |= ui.accept && self.body_edit.focused;
    }

    /// The files that fit the text after the `@`, and one more choice at the end.
    fn choices(&self, start: usize) -> Vec<Choice> {
        let query = self.query(start).to_lowercase();
        let files = self.files.iter().enumerate();
        files
            .filter(|(_, file)| file.name.to_lowercase().contains(&query))
            .map(|(i, _)| Choice::File(i))
            .chain([Choice::Another])
            .collect()
    }

    fn query(&self, start: usize) -> &str {
        let from = start + MENTION_SIGN.len_utf8();
        self.body
            .get(from..self.body_edit.caret)
            .unwrap_or_default()
    }

    /// If no name fits, Enter must still start a new line.
    fn select_first(&mut self) {
        let Some(start) = self.mention.as_ref().map(|mention| mention.start) else {
            return;
        };
        let fits = self.choices(start).len() > 1 || self.query(start).is_empty();
        if let Some(mention) = &mut self.mention {
            mention.selected = fits.then_some(0);
        }
    }

    /// The open list gets its keys before the text.
    fn take_mention_keys(&mut self, ui: &mut Ui) -> Option<Choice> {
        let start = self.mention.as_ref().filter(|_| ui.accept)?.start;
        let choices = self.choices(start);
        let mention = self.mention.as_mut()?;
        let input = &mut ui.input;
        if input.take_key(Key::KEY_DOWN) {
            let next = mention.selected.map_or(0, |selected| selected + 1);
            mention.selected = Some(next.min(choices.len() - 1));
        }
        if input.take_key(Key::KEY_UP) {
            let selected = mention.selected.unwrap_or(choices.len());
            mention.selected = Some(selected.saturating_sub(1));
        }
        let selected = *choices.get(mention.selected?)?;
        let keys = [Key::KEY_ENTER, Key::KEY_KP_ENTER, Key::KEY_TAB];
        let takes = keys.map(|key| input.take_key(key)).contains(&true);
        takes.then_some(selected)
    }

    fn choose(&mut self, ui: &Ui, choice: Choice) {
        let Some(mention) = self.mention.take() else {
            return;
        };
        let part = mention.start..self.body_edit.caret;
        match choice {
            Choice::File(index) => {
                let name = self.files[index].name.clone();
                self.link(&[name], Some(part), ui.clock.elapsed);
            }
            Choice::Another => self.picker = Some((Picker::open(&self.folder), Some(part))),
        }
    }

    /// Returns the choice of a click.
    fn draw_mention(&mut self, ui: &mut Ui, area: Rect) -> Option<Choice> {
        let start = self.mention.as_ref()?.start;
        let choices = self.choices(start);
        let Some(sign) = self.sign else {
            self.mention = None;
            return None;
        };
        let mention = self.mention.as_mut()?;
        let step = ui.typing_step();
        let most = choices.len().min(MENTION_ROWS + 1);
        // The selected file and the last choice need a row.
        let (popup, shown) = ui.typing_box(sign, area, MENTION_COLUMNS, most.min(2)..=most);
        mention.area = Some(popup);
        let rows = popup.shrink(ui.border as f32);
        // The last choice is always visible, and the selected one too.
        let files = choices.len() - 1;
        let visible = shown - 1;
        let selected = mention.selected.unwrap_or(0).min(files.saturating_sub(1));
        let first = (selected + 1).saturating_sub(visible);
        let indexes = (first..first + visible).chain([files]);
        let mut clicked = None;
        for (row, index) in indexes.enumerate() {
            let place = Rect {
                y: rows.y + (row as i32 * step) as f32,
                height: step as f32,
                ..rows
            };
            let is_selected = mention.selected == Some(index);
            if is_selected || ui.hovers(place) {
                let color = ui.theme.accent;
                ui.fill(place, color);
            }
            let choice = choices[index];
            let name = match choice {
                Choice::File(file) => {
                    let file = &self.files[file];
                    draw_choice(ui, file, &self.gallery, place);
                    file.name.as_str()
                }
                Choice::Another => {
                    let color = ui.theme.muted;
                    ui.label(ATTACH_ANOTHER, inset(ui, place), color);
                    ATTACH_ANOTHER
                }
            };
            if ui.is_clicked(MENTION, name, place) {
                clicked = Some(choice);
            }
        }
        clicked
    }

    pub fn draw_buttons(&mut self, ui: &mut Ui, row: Rect, task: Task) -> Option<Answer> {
        let is_free = !task.is_busy;
        let can_submit = task.can_submit && !self.title.trim().is_empty();
        let mut right = row.right();
        let submit = ui.from_right(&mut right, row.y, task.submit);
        let left = |ui: &Ui, name: &str| Rect {
            width: ui.button_width(name) as f32,
            ..row
        };
        let cancel = if task.labels.has_one_row {
            let place = left(ui, ATTACH);
            if ui.button(ATTACH, "", place, is_free, ButtonKind::Plain) {
                self.pick_file();
            }
            ui.from_right(&mut right, row.y, CANCEL)
        } else {
            left(ui, CANCEL)
        };
        let cancels = ui.button(CANCEL, "", cancel, is_free, ButtonKind::Plain);
        let has_text = !task.labels.needs_text || !self.is_empty();
        // The text can still come from the recording.
        let is_ready = is_free && can_submit && task.voice.can_submit(ui, has_text);
        let clicked = ui.button(task.submit, "", submit, is_ready, ButtonKind::Primary);
        let enters = task.labels.enter_submits && self.title_edit.focused && ui.input.enter();
        let clicked = clicked || ui.accept && is_ready && enters;
        let submits = task.voice.submit(ui, clicked) && can_submit && has_text;
        if cancels {
            Some(Answer::Cancel)
        } else {
            submits.then_some(Answer::Submit)
        }
    }

    /// Open the file browser. The text stays the same.
    fn pick_file(&mut self) {
        self.mention = None;
        self.picker = Some((Picker::open(&self.folder), None));
    }

    fn change_files(
        &mut self,
        ui: &Ui,
        action: Option<ChipAction>,
        report: &mut impl FnMut(String),
    ) {
        match action {
            None => {}
            Some(ChipAction::Attach) => self.pick_file(),
            Some(ChipAction::Select(index)) => {
                let name = self.files[index].name.clone();
                self.link(&[name], None, ui.clock.elapsed);
            }
            Some(ChipAction::Remove(index)) => {
                let name = self.files.remove(index).name;
                if uses(&self.body, &name) {
                    report(format!("The text still uses {name}."));
                }
            }
        }
    }
}

fn views<'a>(files: &'a [Attached], gallery: &'a Gallery) -> Vec<File<'a>> {
    let view = |file: &'a Attached| File {
        name: &file.name,
        path: file.path(),
        preview: match &file.source {
            Source::Kept(_, path) | Source::Stored(_, path) | Source::File(path) => {
                gallery.get(path)
            }
            Source::Pasted(image) => Some(&image.preview),
        },
    };
    files.iter().map(view).collect()
}

fn inset(ui: &Ui, row: Rect) -> Rect {
    let cell = ui.cell as f32;
    Rect {
        x: row.x + cell,
        width: row.width - 2.0 * cell,
        ..row
    }
}

fn draw_choice(ui: &mut Ui, file: &Attached, gallery: &Gallery, row: Rect) {
    let (text, muted, cell) = (ui.theme.text, ui.theme.muted, ui.cell as f32);
    let row = inset(ui, row);
    let icon = ui.icon_area(row.x, row);
    ui.image(
        Sheet::FileIcons,
        FileKind::of(Path::new(&file.name)) as usize,
        icon,
    );
    let size = match &file.source {
        Source::Kept(_, path) | Source::Stored(_, path) | Source::File(path) => {
            gallery.get(path).and_then(|file| file.size)
        }
        Source::Pasted(image) => image.preview.size,
    };
    let size = size.map(size_text).unwrap_or_default();
    let x = icon.right() + cell;
    let size_width = columns(&size) as f32 * cell;
    let width = (row.right() - x - size_width - cell).min(columns(&file.name) as f32 * cell);
    ui.label(&file.name, Rect { x, width, ..row }, text);
    let place = Rect {
        x: x + width + cell,
        width: size_width,
        ..row
    };
    ui.label(&size, place, muted);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_at_sign_in_a_word_opens_nothing() {
        let start = |text: &str| mention_start(text, text.len());
        assert_eq!(start("@"), Some(0));
        assert_eq!(start("see (@no"), Some(5));
        assert_eq!(start("a\n@"), Some(2));
        assert_eq!(start("me@example"), None);
        assert_eq!(start("@notes and"), None);
        assert_eq!(start("text"), None);
    }

    #[test]
    fn links_to_attachments_are_found() {
        let text =
            "A [x] ![a.png](attachment:a.png)[b](attachment:b.txt) [c](http://c) [d](attachment:";
        let found: Vec<&str> = links(text).into_iter().map(|link| &text[link]).collect();
        assert_eq!(
            found,
            ["![a.png](attachment:a.png)", "[b](attachment:b.txt)"]
        );
        assert!(uses(text, "a.png") && uses(text, "b.txt"));
        assert!(!uses(text, "png") && !uses(text, "b"));
    }

    #[test]
    fn a_form_has_only_the_changes_of_the_files() {
        let folder = Path::new("folder");
        let id = |id| FileId::new(id).unwrap();
        let old = [(1, "a.txt"), (2, "b.txt")].map(|(file, name)| AttachmentView {
            name: name.into(),
            file: id(file),
            path: folder.join(name),
        });
        let mut composer = Composer::edit(folder, "Title", "Text ", &old);
        composer.files.remove(0);
        composer.drop_files(vec!["other/b.txt".into(), "x.png".into()], 0.0);
        let form = composer.form();
        assert_eq!(form.detach, ["a.txt"]);
        let names: Vec<&str> = form.attach.iter().map(|file| file.name.as_str()).collect();
        assert_eq!(names, ["b-2.txt", "x.png"]);
        assert_eq!(
            form.body,
            "Text [b-2.txt](attachment:b-2.txt)\n![x.png](attachment:x.png)"
        );
    }
}
