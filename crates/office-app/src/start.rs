//! A project that is not open yet: the questions of the engine, and its errors.

use std::path::{Path, PathBuf};

use office_core::api::{OpenAnswer, OpenId, OpenState};

use crate::ui::Ui;
use crate::ui::controls::{ButtonKind, Scroll};
use crate::ui::dialog::{Block, Dialog, Reply, Tone};

const LABEL: &str = "OFFICE BUILDING DIRECTORY";
const BACK: &str = "Back";
const PROJECT: &str = "PROJECT";
/// Most projects open faster. They need no window.
const PATIENCE: f64 = 0.3;

type Button = (&'static str, ButtonKind);

/// A project that opens.
#[derive(Debug)]
pub struct Opening {
    pub id: OpenId,
    path: PathBuf,
    since: f64,
    scroll: Scroll,
}

/// The answer of the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Back,
    Answer(OpenAnswer),
}

struct Page {
    title: &'static str,
    blocks: Vec<Block>,
    buttons: &'static [Button],
    answers: &'static [OpenAnswer],
}

fn page(state: &OpenState) -> Page {
    let text = |text: &str| Block::new(Tone::Text, text);
    let error = |text: &str| Block::new(Tone::Error, text);
    match state {
        OpenState::Opening | OpenState::Ready(_) => Page {
            title: "Opening the office...",
            blocks: Vec::new(),
            buttons: &[],
            answers: &[],
        },
        OpenState::OffersImport => Page {
            title: "Import the office of version 1?",
            blocks: vec![
                text(
                    "The first version of Clanker Office has agents, conversations, to-dos and \
                     settings of this project. Import a copy of them, or start with an empty office.",
                ),
                text("The files of version 1 do not change."),
            ],
            buttons: &[
                ("Start empty", ButtonKind::Plain),
                ("Import", ButtonKind::Primary),
            ],
            answers: &[OpenAnswer::StartEmpty, OpenAnswer::Import],
        },
        OpenState::Damaged {
            error: problem,
            repair,
        } => {
            let mut blocks = vec![
                error("The saved state of this office is damaged."),
                error(problem),
                Block::new(Tone::Heading, "REPAIR"),
                text("The repair first keeps a copy of the damaged files. Then it does this:"),
            ];
            blocks.extend(repair.iter().map(|line| text(&format!("- {line}"))));
            Page {
                title: "Repair the office?",
                blocks,
                buttons: &[
                    ("Retry", ButtonKind::Plain),
                    ("Repair", ButtonKind::Primary),
                ],
                answers: &[OpenAnswer::Retry, OpenAnswer::Repair],
            }
        }
        OpenState::TooManyFloors => Page {
            title: "Too many floors are open",
            blocks: vec![text(
                "All open floors have work, so none of them can close by itself. Evict a floor in \
                 the Building Directory, or wait until the agents of a floor sleep. Then try again.",
            )],
            buttons: &[("Retry", ButtonKind::Primary)],
            answers: &[OpenAnswer::Retry],
        },
        OpenState::Failed(problem) => Page {
            title: "Could not open the office",
            blocks: vec![error(problem)],
            buttons: &[("Retry", ButtonKind::Primary)],
            answers: &[OpenAnswer::Retry],
        },
    }
}

impl Opening {
    pub fn new(id: OpenId, path: &Path, elapsed: f64) -> Self {
        Self {
            id,
            path: path.to_owned(),
            since: elapsed,
            scroll: Scroll::default(),
        }
    }

    /// It has a question or an error, or it is slow.
    pub fn is_visible(&self, state: &OpenState, elapsed: f64) -> bool {
        !matches!(state, OpenState::Opening | OpenState::Ready(_))
            || elapsed - self.since > PATIENCE
    }

    pub fn update(&mut self, ui: &mut Ui, state: &OpenState) -> Option<Decision> {
        let mut page = page(state);
        for block in &page.blocks {
            if block.tone == Tone::Error {
                ui.cues.error(&block.text);
            }
        }
        let path = self.path.to_string_lossy();
        page.blocks.push(Block::new(Tone::Heading, PROJECT));
        page.blocks.push(Block::new(Tone::Exact, path));
        let dialog = Dialog {
            label: LABEL,
            title: page.title,
            blocks: &page.blocks,
            notice: None,
            leave: BACK,
            can_close: false,
            buttons: page.buttons,
            enabled: true,
        };
        Some(match ui.dialog(&dialog, &mut self.scroll)? {
            Reply::Leave => Decision::Back,
            Reply::Button(index) => {
                self.since = ui.clock.elapsed;
                self.scroll = Scroll::default();
                Decision::Answer(page.answers[index])
            }
        })
    }
}
