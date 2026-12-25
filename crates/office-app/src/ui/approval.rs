//! The question before the program of a machine starts. It shows all that the hash of the approval covers.

use office_core::api::{Command, FloorApi, MachineChange};
use office_core::ids::MachineId;
use office_core::machine::{MachineApproval, MachineStatus, MachineView};

use super::Ui;
use super::controls::{ButtonKind, Scroll};
use super::dialog::{Block, Dialog, Reply, Tone};

const LABEL: &str = "MACHINE APPROVAL";
const INTRO: &str = "This project wants to start a program on your computer, with your rights. Approve \
                     it only if you trust the project.";
const CHANGED: &str = "This is not the program that you approved before. Something changed.";
const CHANGED_NOW: &str = "The content changed while this window was open. Read all of it again.";
const PROJECT: &str = "PROJECT";
const COMMAND: &str = "COMMAND";
const ARGUMENTS: &str = "ARGUMENTS";
const VARIABLES: &str = "VARIABLES";
const SECRETS: &str = "SECRET VARIABLES";
const SECRETS_NOTE: &str = "The program gets these values. This window never shows them.";
const FILES: &str = "PROJECT FILES OF THE COMMAND (SHA-256)";
const NOTE: &str = "NOTE";
const NONE: &str = "None";
const IS_SET: &str = "is set";
const NOT_SET: &str = "is not set";
const LATER: &str = "Later";
const REFUSE: &str = "Refuse";
const APPROVE: &str = "Approve";
const BUTTONS: [(&str, ButtonKind); 2] =
    [(REFUSE, ButtonKind::Danger), (APPROVE, ButtonKind::Primary)];
/// The window opens by itself. A click that the user meant for the room must not answer it.
const WAIT_SECONDS: f64 = 0.5;

/// The window of one machine.
#[derive(Clone, Debug)]
pub struct Approval {
    machine: MachineId,
    /// The hash of the content that the user sees, and the time since when.
    shown: Option<(String, f64)>,
    /// The content changed while the window was open.
    changed: bool,
    scroll: Scroll,
    notice: Option<String>,
}

/// A program of this machine waits for the user.
pub fn needs_answer(machine: &MachineView) -> bool {
    let waits = matches!(
        machine.status,
        MachineStatus::NeedsApproval | MachineStatus::Refused
    );
    waits && machine.approval.is_some()
}

/// Text in quotes. It also shows characters that have no picture.
fn exact(text: &str) -> Block {
    Block::new(Tone::Exact, format!("{text:?}"))
}

fn list(blocks: &mut Vec<Block>, title: &str, items: impl IntoIterator<Item = Block>) {
    blocks.push(Block::new(Tone::Heading, title));
    let count = blocks.len();
    blocks.extend(items);
    if blocks.len() == count {
        blocks.push(Block::new(Tone::Exact, NONE));
    }
}

fn describe(machine: &MachineView, approval: &MachineApproval) -> Vec<Block> {
    let mut blocks = vec![Block::new(Tone::Text, INTRO)];
    if approval.changed {
        blocks.push(Block::new(Tone::Error, CHANGED));
    }
    list(&mut blocks, COMMAND, [exact(&approval.command)]);
    list(
        &mut blocks,
        ARGUMENTS,
        approval.args.iter().map(|text| exact(text)),
    );
    let variables = approval.env.iter();
    list(
        &mut blocks,
        VARIABLES,
        variables.map(|(name, value)| Block::new(Tone::Exact, format!("{name}={value:?}"))),
    );
    if !approval.secrets.is_empty() {
        let secrets = approval.secrets.iter().map(|name| {
            let mut known = machine.secrets.iter();
            let is_set = known.any(|secret| secret.name == *name && secret.is_set);
            let state = if is_set { IS_SET } else { NOT_SET };
            Block::new(Tone::Exact, format!("{name} {state}"))
        });
        list(&mut blocks, SECRETS, secrets);
        blocks.push(Block::new(Tone::Text, SECRETS_NOTE));
    }
    let files = approval.files.iter().flat_map(|file| {
        let hash = Block::new(Tone::Exact, file.sha256.as_str());
        [exact(&file.path.to_string_lossy()), hash]
    });
    list(&mut blocks, FILES, files);
    list(
        &mut blocks,
        PROJECT,
        [exact(&approval.project.to_string_lossy())],
    );
    if let Some(note) = approval.note {
        blocks.push(Block::new(Tone::Heading, NOTE));
        blocks.push(Block::new(Tone::Text, note));
    }
    blocks
}

impl Approval {
    pub fn open(machine: MachineId) -> Self {
        Self {
            machine,
            shown: None,
            changed: false,
            scroll: Scroll::default(),
            notice: None,
        }
    }

    pub fn machine(&self) -> &MachineId {
        &self.machine
    }

    /// Draw the window. Returns false if it must close.
    pub fn update(&mut self, ui: &mut Ui, floor: &dyn FloorApi) -> bool {
        let view = floor.view();
        let mut machines = view.machines.machines.iter();
        let machine = machines.find(|machine| machine.id == self.machine);
        let Some(machine) = machine.filter(|machine| needs_answer(machine)) else {
            return false;
        };
        let Some(approval) = &machine.approval else {
            return false;
        };
        // An answer is only for the content that the user could read.
        let elapsed = ui.clock.elapsed;
        let since = match &self.shown {
            Some((hash, since)) if *hash == approval.hash => *since,
            old => {
                self.changed |= old.is_some();
                self.scroll = Scroll::default();
                self.notice = None;
                self.shown = Some((approval.hash.clone(), elapsed));
                elapsed
            }
        };
        let mut blocks = describe(machine, approval);
        if self.changed {
            blocks.insert(0, Block::new(Tone::Error, CHANGED_NOW));
            ui.cues.error(CHANGED_NOW);
        }
        let title = format!("Start the machine {:?}?", machine.name);
        let dialog = Dialog {
            label: LABEL,
            title: &title,
            blocks: &blocks,
            notice: self.notice.as_deref(),
            leave: LATER,
            can_close: true,
            buttons: &BUTTONS,
            enabled: elapsed - since >= WAIT_SECONDS,
        };
        let change = match ui.dialog(&dialog, &mut self.scroll) {
            None => return true,
            Some(Reply::Leave) => return false,
            Some(Reply::Button(index)) if BUTTONS[index].0 == APPROVE => MachineChange::Approve {
                hash: approval.hash.clone(),
            },
            Some(Reply::Button(_)) => MachineChange::Refuse,
        };
        let command = Command::Machine {
            machine: machine.id.clone(),
            change,
        };
        match floor.execute(command) {
            Ok(_) => false,
            Err(error) => {
                self.notice = Some(error);
                true
            }
        }
    }
}
