//! The window of the mailbox: all mails, and one of them with its messages and the editor for a reply.
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};

use office_core::api::{Command, MailChange};
use office_core::ids::{MailId, TicketId};
use office_core::mail::{MailAuthor, MailView, MailsView, Topic};

use super::canvas::Rect;
use super::chain::{Chain, Top, face_size};
use super::clock::TimeFormat;
use super::composer::Composer;
use super::computer::Place;
use super::controls::{ButtonKind, ListState};
use super::markdown;
use super::prop::{Frame, Go, Message};
use super::todos::{self, take_row};
use super::work::{self, SHOW_WORK};
use super::{GAP, Ui, columns};

const LIST_PERCENT: f32 = 47.0;
/// Above and below the two lines of a row.
const ROW_PAD: i32 = 6;
const TITLE_ROWS: usize = 2;
const UNREAD_MARK: &str = "[*]";
const SHOW_ARCHIVED: &str = "Show archived";
const HIDE_ARCHIVED: &str = "Hide archived";
const ARCHIVE: &str = "Archive";
const UNARCHIVE: &str = "Unarchive";
pub const REPLY: &str = "Reply";
const SEND: &str = "Send";
const CANCEL: &str = "Cancel";
const EMPTY: &str = "No mail.";
const ALL_HIDDEN: &str = "All mail is archived.";
/// A row of the list.
const ROW: &str = "Mail";
/// The number in the title.
const TICKET: &str = "Ticket";
const DELETE_QUESTION: &str = "Delete this mail?";
const NOT_SENT: &str = "The message is not sent, because the office stopped the work.";
const STILL_SENDING: &str = "Wait until the message is sent.";

#[derive(Debug)]
struct Draft {
    composer: Composer,
    sending: Option<Receiver<Result<(), String>>>,
}

/// What the window shows. It comes back when the user goes back to the window.
#[derive(Debug, Default)]
pub struct View {
    /// `None` until the first frame.
    selected: Option<MailId>,
    list: ListState,
    shows_archived: bool,
    chain: Chain,
    /// The window opened only for the reply to this mail. The end of the reply goes back.
    returns: Option<MailId>,
}

impl View {
    pub fn mail(&self) -> Option<MailId> {
        self.selected
    }

    /// The reply ended. Returns true if the user must go back.
    fn end_reply(&mut self, mail: MailId) -> bool {
        self.returns.take_if(|returns| *returns == mail).is_some() && self.selected == Some(mail)
    }
}

/// The state of the window. It stays when the window closes, so that no text gets lost.
#[derive(Debug, Default)]
pub struct Mails {
    view: View,
    /// The open replies.
    drafts: BTreeMap<MailId, Draft>,
    /// The question about the selected mail is open.
    confirms_delete: bool,
}

/// The user sees the mail now.
pub fn mark_read(place: &Place, view: &MailView, message: &mut Message) {
    if view.mail.unread {
        let mail = view.mail.id;
        let read = Command::Mail(MailChange::Read { mail });
        if let Err(error) = place.floor.execute(read) {
            message.error(error);
        }
    }
}

impl Mails {
    /// The window opens. It shows the open draft, or the newest mail.
    pub fn open(&mut self) {
        self.view.returns = None;
        self.select(
            self.view
                .selected
                .filter(|mail| self.drafts.contains_key(mail)),
        );
    }

    pub fn show(&mut self, mail: MailId) {
        self.select(Some(mail));
    }

    /// Another window opens. An open question is then answered with no.
    pub fn leave(&mut self) -> View {
        self.confirms_delete = false;
        let next = View {
            selected: self.view.selected,
            list: self.view.list,
            shows_archived: self.view.shows_archived,
            ..View::default()
        };
        std::mem::replace(&mut self.view, next)
    }

    /// The user goes back. A mail that is gone is not an error.
    pub fn restore(&mut self, view: View) {
        self.view = view;
        if let Some(draft) = self.selected_draft() {
            draft.composer.resume();
        }
    }

    fn selected_draft(&mut self) -> Option<&mut Draft> {
        self.drafts.get_mut(&self.view.selected?)
    }

    fn select(&mut self, mail: Option<MailId>) {
        self.view.selected = mail;
        self.confirms_delete = false;
    }

    /// Show a mail only for a reply. Send and Cancel go back.
    pub fn reply_and_return(&mut self, place: &Place, mail: MailId) {
        self.reply(place, mail);
        self.view.returns = Some(mail);
    }

    /// Show a mail with the editor for a reply.
    fn reply(&mut self, place: &Place, mail: MailId) {
        self.show(mail);
        self.draft(place, mail).composer.resume();
        self.view.chain.go_up();
    }

    fn draft(&mut self, place: &Place, mail: MailId) -> &mut Draft {
        self.confirms_delete = false;
        self.drafts.entry(mail).or_insert_with(|| Draft {
            composer: Composer::reply(&place.view.path),
            sending: None,
        })
    }

    /// Escape answers an open question or closes a list first. Returns false if there is none.
    pub fn keep(&mut self) -> bool {
        if std::mem::take(&mut self.confirms_delete) {
            return true;
        }
        let draft = self.selected_draft();
        draft.is_some_and(|draft| draft.composer.escape())
    }

    /// Another thread still reads a file for the window.
    pub fn is_loading(&self) -> bool {
        let draft = self.view.selected.and_then(|mail| self.drafts.get(&mail));
        self.view.chain.is_loading() || draft.is_some_and(|draft| draft.composer.is_loading())
    }

    pub fn update(&mut self, ui: &mut Ui, frame: Frame) {
        let Frame {
            place,
            header,
            body,
            message,
            go,
            ..
        } = frame;
        if self.finish_replies(message) {
            *go = Some(Go::Back);
        }
        // A new message can be newer than the view of this frame.
        let floor = place.floor.view();
        let place = &Place {
            view: &floor,
            ..*place
        };
        let mails = &floor.mails;
        self.draw_header(ui, header);
        self.find_mail(mails);
        self.take_drop(ui, place, message);
        let list = Rect {
            width: (body.width * LIST_PERCENT / 100.0).trunc(),
            ..body
        };
        let x = list.right() + 2.0 * GAP as f32;
        let pane = Rect::new(x, body.y, body.right() - x, body.height);
        self.draw_list(ui, place, list, message);
        if let Some(view) = self.view.selected.and_then(|mail| mails.get(mail)) {
            if ui.accept {
                mark_read(place, view, message);
            }
            self.draw_mail(ui, place, view, pane, message, go);
        }
    }

    /// Returns true if the window must go back.
    fn finish_replies(&mut self, message: &mut Message) -> bool {
        let mut goes_back = false;
        let view = &mut self.view;
        self.drafts.retain(|mail, draft| {
            let Some(sending) = &draft.sending else {
                return true;
            };
            match sending.try_recv() {
                Ok(Ok(())) => {
                    message.clear();
                    goes_back |= view.end_reply(*mail);
                    return false;
                }
                Ok(Err(error)) => message.error(error),
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => message.error(NOT_SENT),
            }
            draft.sending = None;
            true
        });
        goes_back
    }

    /// Files that the user drops go to the reply.
    fn take_drop(&mut self, ui: &mut Ui, place: &Place, message: &mut Message) {
        if !ui.accept {
            return;
        }
        let files: Vec<PathBuf> = ui.input.take_files();
        let Some(mail) = self.view.selected.filter(|_| !files.is_empty()) else {
            return;
        };
        let draft = self.draft(place, mail);
        if draft.sending.is_some() {
            message.error(STILL_SENDING);
        } else {
            draft.composer.drop_files(files, ui.clock.elapsed);
        }
    }

    fn is_listed(&self, view: &MailView) -> bool {
        self.view.shows_archived || !view.mail.archived
    }

    fn find_mail(&mut self, mails: &MailsView) {
        // A mail that went away takes its reply with it.
        self.drafts.retain(|mail, _| mails.get(*mail).is_some());
        if self
            .view
            .selected
            .is_none_or(|mail| mails.get(mail).is_none())
        {
            let mut newest = mails.mails.iter();
            let newest = newest.find(|view| self.is_listed(view));
            self.select(newest.map(|view| view.mail.id));
        }
    }

    fn draw_header(&mut self, ui: &mut Ui, header: Rect) {
        let label = if self.view.shows_archived {
            HIDE_ARCHIVED
        } else {
            SHOW_ARCHIVED
        };
        let toggle = Rect {
            width: ui.button_width(label) as f32,
            ..header
        };
        if ui.button(label, "", toggle, true, ButtonKind::Plain) {
            self.view.shows_archived = !self.view.shows_archived;
            self.view.list.scroll = 0;
        }
    }

    fn draw_list(&mut self, ui: &mut Ui, place: &Place, area: Rect, message: &mut Message) {
        let all = &place.view.mails.mails;
        let shown: Vec<&MailView> = all.iter().filter(|view| self.is_listed(view)).collect();
        let selected = shown
            .iter()
            .position(|view| Some(view.mail.id) == self.view.selected);
        self.view.list.selected = selected;
        let draft = self.view.selected.and_then(|mail| self.drafts.get(&mail));
        let keys = draft.is_none_or(|draft| !draft.composer.has_focus());
        let height = 2 * (ui.line + ROW_PAD);
        let list = ui.high_list(area, shown.len(), height, keys, &mut self.view.list);
        if shown.is_empty() {
            let mut row = list.row(0);
            row.x += ui.cell as f32;
            row.width -= ui.cell as f32;
            row.height = (ui.line + 2 * ROW_PAD) as f32;
            let color = ui.theme.muted;
            ui.label(if all.is_empty() { EMPTY } else { ALL_HIDDEN }, row, color);
        }
        let mut next = self.view.list.selected;
        for (i, view) in shown.iter().enumerate().take(list.end).skip(list.first) {
            let row = list.row(i);
            draw_row(ui, place, view, row, Some(i) == selected);
            if ui.is_clicked(ROW, &view.mail.subject, row) {
                next = Some(i);
            }
        }
        if let Some(next) = next.filter(|_| next != selected) {
            self.select(Some(shown[next].mail.id));
            message.clear();
        }
    }

    fn draw_mail(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        view: &MailView,
        area: Rect,
        message: &mut Message,
        go: &mut Option<Go>,
    ) {
        let gap = GAP as f32;
        let mail = &view.mail;
        let mut draft = self.drafts.get_mut(&mail.id);
        if let Some(draft) = &mut draft
            && draft.composer.pick(ui, area, &place.view.printer)
        {
            return;
        }
        let mut space = area;
        if let Some(ticket) = draw_title(ui, place, view, &mut space) {
            *go = Some(Go::Ticket(ticket));
        }
        let button = ui.button_height() as f32;
        let row = Rect {
            y: area.bottom() - button,
            height: button,
            ..area
        };
        space.height -= button + gap;
        let Some(draft) = draft else {
            if let Some(file) = self.view.chain.draw(ui, place.view, view, space, None) {
                *go = Some(Go::File(file));
            }
            self.draw_buttons(ui, place, view, row, message, go);
            return;
        };

        let composer = &mut draft.composer;
        let held = composer.hold(ui);
        let is_busy = draft.sending.is_some();
        let room = space.height as i32 - 2 * (ui.border + GAP);
        let height = composer.reply_height(ui, ui.scroll_width(space), room);
        let takes_wheel = composer.takes_wheel();
        let label = format!("Reply to {}", mail.agent().map_or("", |(_, name)| name));
        let mut draw = |ui: &mut Ui, area: Rect| {
            composer.draw_reply(ui, area, &label, is_busy, &mut |problem| {
                message.error(problem)
            });
        };
        let top = Top {
            height,
            takes_wheel,
            draw: &mut draw,
        };
        let file = self.view.chain.draw(ui, place.view, view, space, Some(top));
        if let Some(file) = file {
            *go = Some(Go::File(file));
        }
        let cancel = Rect {
            width: ui.button_width(CANCEL) as f32,
            ..row
        };
        let cancels = ui.button(CANCEL, "", cancel, !is_busy, ButtonKind::Plain);
        let send = ui.from_right(&mut row.right(), row.y, SEND);
        let is_ready = !is_busy && !draft.composer.is_empty();
        let sends = ui.button(SEND, "", send, is_ready, ButtonKind::Primary);
        draft.composer.release(ui, area, held);
        if draft.composer.take_change() {
            self.view.chain.go_up();
        }
        if cancels {
            message.clear();
            self.drafts.remove(&mail.id);
            if self.view.end_reply(mail.id) {
                *go = Some(Go::Back);
            }
        } else if sends {
            message.clear();
            let form = draft.composer.message();
            draft.sending = Some(place.floor.reply_mail(mail.id, form));
        }
    }

    fn draw_buttons(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        view: &MailView,
        row: Rect,
        message: &mut Message,
        go: &mut Option<Go>,
    ) {
        let mail = &view.mail;
        if self.confirms_delete {
            let answer = todos::ask_delete(ui, row, DELETE_QUESTION, todos::KEEP);
            if answer == Some(false) {
                self.confirms_delete = false;
            }
            let next = self.neighbor(&place.view.mails, mail.id);
            let change = Command::Mail(MailChange::Delete { mail: mail.id });
            if answer == Some(true) && message.execute(place, change).is_some() {
                self.select(next);
            }
            return;
        }
        let delete = Rect {
            width: ui.button_width(todos::DELETE) as f32,
            ..row
        };
        if ui.button(todos::DELETE, "", delete, true, ButtonKind::Danger) {
            self.confirms_delete = true;
        }
        let label = if mail.archived { UNARCHIVE } else { ARCHIVE };
        let archive = Rect {
            x: delete.right() + GAP as f32,
            width: ui.button_width(label) as f32,
            ..row
        };

        if ui.button(label, "", archive, true, ButtonKind::Plain) {
            let archived = !mail.archived;
            let next = self.neighbor(&place.view.mails, mail.id);
            let change = MailChange::Archive {
                mail: mail.id,
                archived,
            };
            let done = message.execute(place, Command::Mail(change)).is_some();
            if done && archived && !self.view.shows_archived {
                self.select(next);
            }
        }
        let mut right = row.right();
        let reply = ui.from_right(&mut right, row.y, REPLY);
        if ui.button(REPLY, "", reply, true, ButtonKind::Primary) {
            message.clear();
            self.reply(place, mail.id);
        }
        let todo = match mail.topic {
            Some(Topic::Todo(todo)) => place.view.todos.get(todo),
            _ => None,
        };
        if let Some(todo) = todo.filter(|todo| todo.record.work.is_some()) {
            let agent = work::worker(place.view, todo);
            let area = ui.from_right(&mut right, row.y, SHOW_WORK);
            if ui.button(SHOW_WORK, "", area, agent.is_some(), ButtonKind::Plain)
                && let Some(agent) = agent
            {
                *go = Some(Go::Work(agent, todo.id()));
            }
        }
    }

    /// The mail that takes the place of this one in the list.
    fn neighbor(&self, mails: &MailsView, mail: MailId) -> Option<MailId> {
        let shown = mails.mails.iter().filter(|view| self.is_listed(view));
        let shown: Vec<MailId> = shown.map(|view| view.mail.id).collect();
        let index = shown.iter().position(|other| *other == mail)?;
        shown.get(index + 1).or(shown[..index].last()).copied()
    }
}

/// The number of the ticket works as a link. Returns the ticket of a click.
fn draw_title(ui: &mut Ui, place: &Place, view: &MailView, space: &mut Rect) -> Option<TicketId> {
    let mail = &view.mail;
    let ticket = mail.ticket();
    let number = ticket.map_or_else(String::new, |ticket| format!("#{ticket}"));
    let indent = if ticket.is_some() {
        (columns(&number) + 1) * ui.cell
    } else {
        0
    };
    let width = space.width as i32 - indent;
    let height = ui.text_height(&mail.subject, width, Some(TITLE_ROWS));
    let row = take_row(space, height as f32, GAP as f32);
    let heading = ui.theme.heading;
    let at = (row.x as i32 + indent, row.y as i32);
    ui.paragraph(&mail.subject, at, width, Some(TITLE_ROWS), heading);
    let ticket = ticket?;
    let area = Rect::at(
        row.x as i32,
        row.y as i32,
        columns(&number) * ui.cell,
        ui.line,
    );
    if place.view.tickets.get(ticket).is_none() {
        let color = ui.theme.muted;
        ui.label(&number, area, color);
        return None;
    }
    let hover = ui.hovers(area);
    ui.draw_link(&number, area, hover);
    ui.is_clicked(TICKET, &number, area).then_some(ticket)
}

fn draw_row(ui: &mut Ui, place: &Place, view: &MailView, row: Rect, is_selected: bool) {
    let mail = &view.mail;
    let cell = ui.cell as f32;
    ui.list_row(row, is_selected);
    let theme = &ui.theme;
    let (muted, border, mark) = (theme.muted, theme.border, theme.heading);
    let color = match (is_selected, mail.unread) {
        (true, _) => theme.accent_text,
        (false, true) => theme.text,
        (false, false) => theme.muted,
    };
    let second = if is_selected {
        theme.accent_text
    } else {
        muted
    };
    let thick = (ui.border / 2).max(1) as f32;
    let edge = Rect {
        y: row.bottom() - thick,
        height: thick,
        ..row
    };
    ui.fill(edge, border);

    let (width, height) = face_size(ui);
    let agent = mail.agent();
    let name = agent.map_or("", |(_, name)| name);
    let face = Rect::new(
        row.x + cell,
        row.y + ((row.height - height) / 2.0).trunc(),
        width,
        height,
    );
    ui.sender(place.view, agent.map(|(id, _)| id), name, face);
    let x = face.right() + cell;
    let line = Rect {
        x,
        y: row.y + ROW_PAD as f32,
        width: row.right() - cell - x,
        height: ui.line as f32,
    };
    let last = mail.last();
    let time = ui.clock.text(last.at, TimeFormat::Short);
    let mut both = |text: &str, line: Rect, mark: &str, colors: [_; 2]| {
        let used = columns(mark) as f32 * cell;
        let place = Rect {
            x: line.right() - used,
            width: used,
            ..line
        };
        ui.label(mark, place, colors[1]);
        let width = line.width - used - cell;
        ui.label(text, Rect { width, ..line }, colors[0]);
    };
    let title = match mail.ticket() {
        Some(ticket) => format!("#{ticket} {}", mail.subject),
        None => mail.subject.clone(),
    };
    both(&title, line, &time, [color, second]);
    let you = if last.author == MailAuthor::User {
        format!("{}: ", last.author.label())
    } else {
        String::new()
    };
    let text = format!("{name}: {you}{}", markdown::first_line(&last.body));
    let line = Rect {
        y: line.bottom(),
        ..line
    };
    let sign = if mail.unread { UNREAD_MARK } else { "" };
    both(&text, line, sign, [second, mark]);
}
