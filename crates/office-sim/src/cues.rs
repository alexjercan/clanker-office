//! Which sound starts for what happens in the office.
//!
//! The windows report what they do during a frame, and the room is compared with the frame before.

use office_core::ids::AgentId;
use office_core::machine::Bay;

use crate::map::{Area, DESKS};
use crate::sim::{Place, Sim};

/// Typing and the clock can go on all day, so they are rare.
const TYPE_PAUSE_SECONDS: f32 = 20.0;
const CLOCK_TICK_SECONDS: i64 = 300;

macro_rules! cues {
    ($($cue:ident $file:literal $cooldown:literal,)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Cue {
            $($cue,)*
        }

        impl Cue {
            pub const ALL: &[Self] = &[$(Self::$cue,)*];

            /// The name of the WAV file without the extension.
            pub const fn file(self) -> &'static str {
                match self {
                    $(Self::$cue => $file,)*
                }
            }

            /// The same sound starts again only after this time, in milliseconds.
            pub const fn cooldown_ms(self) -> u16 {
                match self {
                    $(Self::$cue => $cooldown,)*
                }
            }
        }
    };
}

cues! {
    UiHover "ui_hover" 80,
    UiClick "ui_click" 80,
    UiOpen "ui_open" 120,
    UiClose "ui_close" 120,
    UiSend "ui_send" 120,
    UiError "ui_error" 150,
    AlertQuestion "alert_question" 150,
    AlertError "alert_error" 150,
    AlertHourglass "alert_hourglass" 150,
    AlertJobDone "alert_job_done" 150,
    SpeechPop "speech_pop" 100,
    DoorOpen "door_open" 150,
    DeskType "desk_type" 80,
    WhiteboardWrite "whiteboard_write" 150,
    PrinterPrint "printer_print" 150,
    ServerBeep "server_beep" 150,
    TicketPrint "ticket_print" 150,
    MailDrop "mail_drop" 150,
    WorkStamp "work_stamp" 150,
    WaterGlug "water_glug" 150,
    FridgeDoor "fridge_door" 150,
    CoffeePour "coffee_pour" 150,
    SnackDrop "snack_drop" 150,
    DartHit "dart_hit" 80,
    BookSlide "book_slide" 150,
    LampSwitch "lamp_switch" 80,
    PictureTap "picture_tap" 80,
    CoffeeGather "coffee_gather" 150,
    ClockTick "clock_tick" 150,
    AgentHire "agent_hire" 150,
    AgentUnpack "agent_unpack" 150,
    AgentFire "agent_fire" 150,
    AgentWake "agent_wake" 150,
    ElevatorChime "elevator_chime" 150,
}

/// The windows that are open now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OpenWindows {
    /// Each window of the floor, with the desk if it shows a computer. In the order of opening.
    pub windows: Vec<(u32, Option<u8>)>,
    pub clock: bool,
    /// A window over all others.
    pub over_all: bool,
    /// The Building Directory.
    pub directory: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pointer {
    pub x: f32,
    pub y: f32,
    pub pressed: bool,
}

#[derive(Clone, Debug, Default)]
struct WindowReport {
    sent: bool,
    /// The control below the mouse that a click can use.
    control: Option<Area>,
    error: String,
}

/// The sounds of the windows. At most one starts in a frame.
#[derive(Clone, Debug, Default)]
pub struct WindowCues {
    now: WindowReport,
    last: WindowReport,
    /// `None` before the first frame, which only records what is open.
    open: Option<OpenWindows>,
    pointer: Pointer,
}

impl WindowCues {
    /// A control that a click can use is below the mouse.
    pub fn point(&mut self, control: Area) {
        self.now.control = Some(control);
    }

    /// A message went to an agent.
    pub fn send(&mut self) {
        self.now.sent = true;
    }

    /// The error that a window shows now. Report it in each frame.
    pub fn error(&mut self, text: &str) {
        if !text.is_empty() {
            text.clone_into(&mut self.now.error);
        }
    }

    /// The end of the frame.
    pub fn finish(&mut self, open: OpenWindows, pointer: Pointer) -> Option<Cue> {
        let cue = self
            .open
            .as_ref()
            .and_then(|before| self.select(before, &open, pointer));
        self.open = Some(open);
        self.pointer = pointer;
        self.last = std::mem::take(&mut self.now);
        cue
    }

    /// The most important sound of this frame.
    fn select(&self, before: &OpenWindows, open: &OpenWindows, pointer: Pointer) -> Option<Cue> {
        if !self.now.error.is_empty() && self.now.error != self.last.error {
            return Some(Cue::UiError);
        }
        if self.now.sent {
            return Some(Cue::UiSend);
        }
        // The directory and the clock have their own sounds.
        if open.directory && !before.directory {
            return Some(Cue::DoorOpen);
        }
        if open.clock && !before.clock {
            return Some(Cue::ClockTick);
        }
        let is_new = |window: &(u32, Option<u8>)| match before
            .windows
            .iter()
            .find(|old| old.0 == window.0)
        {
            Some(old) => window.1.is_some() && window.1 != old.1,
            None => true,
        };
        if open.windows.iter().any(is_new) || (open.over_all && !before.over_all) {
            return Some(Cue::UiOpen);
        }
        if open != before {
            return Some(Cue::UiClose);
        }
        let control = self.now.control?;
        if pointer.pressed {
            return Some(Cue::UiClick);
        }
        // A control that moves below a mouse that rests makes no sound.
        let moved = (pointer.x, pointer.y) != (self.pointer.x, self.pointer.y);
        (moved && self.last.control != Some(control)).then_some(Cue::UiHover)
    }
}

/// What the sounds need from an employee.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct DeskReport {
    agent: Option<AgentId>,
    jobs: u32,
    asks: bool,
    failed: bool,
    sleeps: bool,
    waits_for_job: bool,
    unpacks: bool,
    /// The place that it uses now.
    visit: Option<Place>,
    toast_left: f32,
}

#[derive(Clone, Debug, Default)]
struct RoomReport {
    desks: [DeskReport; DESKS],
    elevator: bool,
    approvals: u64,
    darts: usize,
    ticks: i64,
}

/// The sounds of the room of one floor.
#[derive(Clone, Debug, Default)]
pub struct RoomCues {
    /// `None` before the first frame, which only records the room.
    last: Option<RoomReport>,
    type_pause: f32,
}

impl RoomCues {
    /// Compare the room with the last call. `clock` is a time in seconds.
    pub fn update(&mut self, sim: &Sim, seconds: f32, clock: i64) -> Vec<Cue> {
        let mut now = RoomReport {
            elevator: sim.elevator.is_called(),
            approvals: sim.approvals(),
            darts: sim.decor.hits(),
            ticks: clock.div_euclid(CLOCK_TICK_SECONDS),
            ..RoomReport::default()
        };
        let mut types = false;
        for (desk, report) in now.desks.iter_mut().enumerate() {
            let Some(worker) = sim.at_desk(desk) else {
                continue;
            };
            types |= worker.is_typing();
            *report = DeskReport {
                agent: Some(worker.info.id),
                jobs: worker.info.background_active,
                asks: worker.info.waiting,
                failed: worker.has_failed(),
                sleeps: worker.is_sleeping(),
                waits_for_job: worker.waits_for_job(),
                unpacks: worker.unpack_left > 0.0,
                // An employee that waits for a job looks at the server rack again and again. That is no event.
                visit: (worker.arrived && !worker.is_checking()).then_some(worker.place),
                toast_left: worker.toast.left,
            };
        }
        let mut cues = Vec::new();
        if let Some(last) = &self.last {
            for (last, now) in last.desks.iter().zip(&now.desks) {
                compare(last, now, &mut cues);
            }
            if now.elevator && !last.elevator {
                cues.push(Cue::ElevatorChime);
            }
            if now.approvals != last.approvals {
                cues.push(Cue::WorkStamp);
            }
            if now.darts != last.darts {
                cues.push(Cue::DartHit);
            }
        }
        self.type_pause -= seconds;
        if types && self.type_pause <= 0.0 {
            self.type_pause = TYPE_PAUSE_SECONDS;
            if self.last.is_some() {
                cues.push(Cue::DeskType);
            }
        }
        if self
            .last
            .as_ref()
            .is_some_and(|last| last.ticks != now.ticks)
        {
            cues.push(Cue::ClockTick);
        }
        self.last = Some(now);
        cues
    }
}

fn compare(last: &DeskReport, now: &DeskReport, cues: &mut Vec<Cue>) {
    let fresh = DeskReport::default();
    let last = if now.agent == last.agent {
        last
    } else {
        if last.agent.is_some() {
            cues.push(Cue::AgentFire);
        }
        if now.agent.is_some() {
            cues.push(Cue::AgentHire);
        }
        &fresh
    };
    if now.agent.is_none() {
        return;
    }
    let mut add = |due: bool, cue: Cue| {
        if due {
            cues.push(cue);
        }
    };
    add(now.asks && !last.asks, Cue::AlertQuestion);
    add(now.failed && !last.failed, Cue::AlertError);
    add(last.sleeps && !now.sleeps && !now.failed, Cue::AgentWake);
    add(
        now.waits_for_job && !last.waits_for_job,
        Cue::AlertHourglass,
    );
    add(now.jobs < last.jobs, Cue::AlertJobDone);
    add(now.toast_left > last.toast_left, Cue::SpeechPop);
    add(now.unpacks && !last.unpacks, Cue::AgentUnpack);
    if now.visit == last.visit {
        return;
    }
    match now.visit {
        Some(Place::Whiteboard) => cues.push(Cue::WhiteboardWrite),
        Some(Place::Printer) => cues.push(Cue::PrinterPrint),
        // The letter makes its own sound.
        Some(Place::Machine(Bay::MAIL)) => {}
        Some(Place::ServerRack | Place::Machine(_)) => cues.push(Cue::ServerBeep),
        _ => {}
    }
}
