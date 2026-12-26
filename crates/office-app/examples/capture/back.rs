//! The button to the window before. It is new in version 2.

use crate::computer::themes;
use crate::mails::{REPLY, TICKET, mails};
use crate::printer::FILE;
use crate::scenes::{Scene, Stage, Step, scene};
use crate::tickets::{EXPORT, FOOTER, TEAM};

const USED_IN: &str = "Used in";
const REPORT: &str = "report.md";

fn small(stage: &mut Stage) {
    stage.steps.push(Step::Resize(640, 360));
}

fn ticket(stage: &mut Stage, title: &'static str) {
    mails(stage);
    stage.open_tickets();
    stage.choose(TICKET, title);
}

fn from_mail(stage: &mut Stage) {
    mails(stage);
    stage.open_mail();
    stage.choose(TICKET, "#11");
}

fn small_from_mail(stage: &mut Stage) {
    from_mail(stage);
    small(stage);
}

fn ticket_reply(stage: &mut Stage) {
    ticket(stage, EXPORT);
    stage.press(REPLY);
}

fn small_reply(stage: &mut Stage) {
    ticket_reply(stage);
    small(stage);
}

fn ticket_file(stage: &mut Stage) {
    ticket(stage, FOOTER);
    stage.hover("Messages", "");
    stage.steps.push(Step::Wheel(-20.0));
    stage.choose("Attachment", REPORT);
}

fn small_file(stage: &mut Stage) {
    ticket_file(stage);
    small(stage);
}

fn ticket_board(stage: &mut Stage) {
    ticket(stage, FOOTER);
    stage.press("Show on whiteboard");
}

fn small_board(stage: &mut Stage) {
    ticket_board(stage);
    small(stage);
}

fn ticket_chat(stage: &mut Stage) {
    ticket(stage, EXPORT);
    stage.press("x Planning");
    stage.press("Open chat with Ada");
}

fn small_chat(stage: &mut Stage) {
    ticket_chat(stage);
    small(stage);
}

fn from_printer(stage: &mut Stage) {
    mails(stage);
    stage.open_printer();
    stage.choose(FILE, REPORT);
    stage.press(USED_IN);
}

fn from_board(stage: &mut Stage) {
    mails(stage);
    stage.open_board();
    stage.choose("To-do", "Correct the footer");
    stage.press("Show ticket");
}

pub const BACK_SCENES: &[Scene] = themes! {
    "v2-back-mail", from_mail, TEAM;
    "v2-back-mail-small", small_from_mail, TEAM;
    "v2-back-ticket-reply", ticket_reply, TEAM;
    "v2-back-ticket-reply-small", small_reply, TEAM;
    "v2-back-ticket-file", ticket_file, TEAM;
    "v2-back-ticket-file-small", small_file, TEAM;
    "v2-back-ticket-board", ticket_board, TEAM;
    "v2-back-ticket-board-small", small_board, TEAM;
    "v2-back-ticket-chat", ticket_chat, TEAM;
    "v2-back-ticket-chat-small", small_chat, TEAM;
    "v2-back-printer", from_printer, TEAM;
    "v2-back-board", from_board, TEAM;
};
