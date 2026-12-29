//! The employees: where they are, what they do there, and what they say.
//!
//! An agent never chooses the place of its employee. The place follows from what the agent does.

use office_core::agent::{AgentSummary, ProcessState};
use office_core::event::{Activity, AgentEvent};
use office_core::ids::{AgentId, MachineId, MailId};
use office_core::machine::{Bay, Facing, Spot};

use crate::decor::Decor;
use crate::elevator::Elevator;
use crate::map::{Area, DESKS, RoomMap, TILE, Tile, Zone, desk_index, offset, spot_tile};
use crate::path::first_step;

/// Room pixels in a second.
const WALK_SPEED: f32 = 128.0;
/// A longer turn without a work tool also needs the desk.
const DESK_THINK_SECONDS: f32 = 6.0;
const DESK_IDLE_SECONDS: f32 = 60.0;
/// Type at least this long, so that work which ended during the walk is visible.
const TYPE_SECONDS: f32 = 2.5;
const ERRAND_SECONDS: f32 = 2.5;
/// The time to read a ticket at its machine.
const READ_SECONDS: f32 = 3.0;
/// An errand ends after this time if its zone stays full or the other agent keeps walking.
const ERRAND_TIMEOUT: f32 = 30.0;
/// An agent that waits for a job looks at the server rack again and again. Each desk has its own
/// pause, so that the employees do not walk together.
const CHECK_PAUSE_SECONDS: f32 = 15.0;
const CHECK_PAUSE_STEP: f32 = 0.7;
const CHECK_SECONDS: f32 = 4.5;
/// At the coffee table. In a meeting, the time starts after the turn of the agent.
const BREAK_SECONDS: f32 = 30.0;
const MEETING_SECONDS: f32 = 10.0;
/// A long turn in a meeting goes on at the desk.
const GATHER_TIMEOUT: f32 = 120.0;
const PACK_SECONDS: f32 = 1.5;
const UNPACK_SECONDS: f32 = 0.8;
/// A fired employee disappears after this time, also if it did not reach the elevator.
const LEAVE_TIMEOUT: f32 = 60.0;
const TOAST_SECONDS: f32 = 7.0;
const TOAST_FADE_SECONDS: f32 = 0.8;
/// After a stall, go on from the same place. Nobody jumps across the room.
pub const STEP_LIMIT: f32 = 0.1;
/// A seated employee moves up to reach the keyboard, in room pixels.
pub const SEATED_RISE: i32 = 10;
/// So far down that the console of a machine covers only the feet.
const MACHINE_DROP: i32 = 6;
pub const ERRAND_LIMIT: usize = 4;
/// The popup of an agent that works again.
const RETURNED: &str = "Returned";

/// Where a worker is or wants to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    /// It works, has a question for the user, or stopped working a short time ago.
    Desk,
    /// It is idle. An agent that only thinks also has this goal, but it stands still.
    Lounge,
    /// The agent sleeps, and there is a free seat.
    Sofa,
    /// It used a to-do tool.
    Whiteboard,
    /// It used a tool for background jobs.
    ServerRack,
    /// It presented a file.
    Printer,
    /// It sent a message to another agent, or it hands in work at the desk of the team lead.
    Agent,
    /// It was called to a meeting or to a coffee break.
    CoffeeTable,
    /// It used a tool of an external machine.
    Machine(Bay),
}

impl Place {
    /// `None` for the place beside another agent.
    const fn zone(self) -> Option<Zone> {
        Some(match self {
            Self::Desk => Zone::Desks,
            Self::Lounge => Zone::Lounge,
            Self::Sofa => Zone::Sofa,
            Self::Whiteboard => Zone::Whiteboard,
            Self::ServerRack => Zone::ServerRack,
            Self::Printer => Zone::Printer,
            Self::CoffeeTable => Zone::CoffeeTable,
            Self::Machine(bay) => Zone::Bay(bay),
            Self::Agent => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visit {
    /// The agent used a tool or sent a message.
    Tool,
    /// The agent brings a folder with work to the desk of its target, also if nobody sits there.
    HandIn,
    /// A look at a running job. It ends when the agent does not wait for a job any more.
    Check,
    /// At the coffee table: work ends it.
    Break,
    /// At the coffee table: also stay while the agent has a turn.
    Meeting,
}

/// A short visit. Errands run in order, before the worker goes to its desk or to the lounge.
#[derive(Clone, Debug, PartialEq)]
pub struct Errand {
    pub place: Place,
    /// The other agent of `Place::Agent`.
    pub target: Option<AgentId>,
    pub visit: Visit,
    /// The claimed spot of the zone.
    pub spot: Option<usize>,
    /// Seconds to stay after the arrival.
    pub left: f32,
    /// Seconds since this errand became the current one.
    pub age: f32,
    /// What the worker says when it arrives.
    pub text: Option<String>,
    /// The mails that it brings to the mailbox. They are empty after the arrival.
    pub letters: Vec<MailId>,
    /// It has the folder of a hand-in in its hands. False after the arrival.
    pub folder: bool,
}

impl Errand {
    pub fn new(place: Place, visit: Visit, left: f32) -> Self {
        Self {
            place,
            target: None,
            visit,
            spot: None,
            left,
            age: 0.0,
            text: None,
            letters: Vec::new(),
            folder: false,
        }
    }
}

/// What an agent said, in a popup above its employee. A new one replaces it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Toast {
    pub text: String,
    /// Seconds to show. Zero means no popup.
    pub left: f32,
    /// The time stops while the user points at it.
    pub held: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Worker {
    /// From the last sync.
    pub info: AgentSummary,
    /// The tile that the worker stands on or walks to.
    pub tile: Tile,
    pub facing: Facing,
    /// Pixels left to walk to the tile. Zero means standing.
    pub offset: f32,
    /// The current goal.
    pub place: Place,
    /// It uses the place.
    pub arrived: bool,
    /// The length of the current turn.
    pub think_seconds: f32,
    /// Seconds to stay at the desk when idle. Zero means that the worker does not belong there.
    pub desk_left: f32,
    pub errands: Vec<Errand>,
    /// Seconds in the lounge until the next look at a running job.
    check_pause: f32,
    /// The claimed seat on a sofa or on a beanbag.
    pub sofa: Option<usize>,
    /// How far the employee is above its tile on this seat, in room pixels.
    pub seat_rise: i32,
    /// A new employee brings its things. It does nothing else until they are on the desk.
    pub carrying_box: bool,
    /// Seconds to unpack. Not zero only while the box stands on the desk.
    pub unpack_left: f32,
    pub toast: Toast,
}

impl Worker {
    pub fn standing(info: AgentSummary, tile: Tile, facing: Facing, place: Place) -> Self {
        Self {
            info,
            tile,
            facing,
            offset: 0.0,
            place,
            arrived: false,
            think_seconds: 0.0,
            desk_left: 0.0,
            errands: Vec::new(),
            check_pause: CHECK_PAUSE_SECONDS,
            sofa: None,
            seat_rise: 0,
            carrying_box: false,
            unpack_left: 0.0,
            toast: Toast::default(),
        }
    }

    pub fn is_away(&self) -> bool {
        self.info.away.is_some()
    }

    fn busy(&self) -> bool {
        self.info.turn.is_busy()
    }

    /// The CLI could not start, or it stopped because of an error.
    pub fn has_failed(&self) -> bool {
        self.info.process == ProcessState::Failed
    }

    /// The CLI stopped after an idle time. The next work starts it.
    pub fn is_sleeping(&self) -> bool {
        self.info.process == ProcessState::Sleeping
            && !self.is_away()
            && !self.busy()
            && !self.info.waiting
    }

    pub fn is_seated(&self) -> bool {
        !self.is_away() && self.arrived && self.place == Place::Desk
    }

    pub fn is_on_sofa(&self) -> bool {
        self.arrived && self.place == Place::Sofa
    }

    /// It stands at the console of a bay and looks at the user.
    pub fn is_behind_machine(&self) -> bool {
        self.arrived && matches!(self.place, Place::Machine(_)) && self.facing == Facing::Down
    }

    pub fn is_walking(&self) -> bool {
        self.offset > 0.0
    }

    /// It has a turn that does not need the desk yet. An errand can still interrupt it.
    fn only_thinks(&self) -> bool {
        self.busy() && !self.info.waiting && self.desk_left <= 0.0
    }

    /// It has a turn and stands where the turn found it.
    pub fn is_thinking(&self) -> bool {
        self.only_thinks() && self.place == Place::Lounge && !self.is_walking()
    }

    pub fn is_typing(&self) -> bool {
        self.is_seated()
            && !self.info.waiting
            && (self.busy() || self.desk_left > DESK_IDLE_SECONDS - TYPE_SECONDS)
    }

    /// Idle while its background job runs.
    pub fn waits_for_job(&self) -> bool {
        self.info.background_active > 0 && !self.busy() && !self.info.waiting && !self.has_failed()
    }

    /// It answers in a meeting.
    pub fn speaks_at_table(&self) -> bool {
        self.arrived && self.place == Place::CoffeeTable && self.busy()
    }

    /// It walks to the mailbox with a letter.
    pub fn carries_letter(&self) -> bool {
        let errand = self.errands.first();
        !self.carrying_box && errand.is_some_and(|errand| !errand.letters.is_empty())
    }

    /// It walks to the desk of the team lead with a folder.
    pub fn carries_folder(&self) -> bool {
        !self.carrying_box && self.errands.first().is_some_and(|errand| errand.folder)
    }

    /// The agent that it stands beside and talks to.
    fn listener(&self) -> Option<AgentId> {
        let errand = self.errands.first()?;
        let talks = self.arrived && self.place == Place::Agent && errand.visit != Visit::HandIn;
        errand.target.filter(|_| talks)
    }

    /// It only looks at a running job.
    pub fn is_checking(&self) -> bool {
        self.errands
            .first()
            .is_some_and(|errand| errand.visit == Visit::Check)
    }

    /// Zero without a popup. It goes from 1 to 0 in the last moment.
    pub fn toast_alpha(&self) -> f32 {
        (self.toast.left / TOAST_FADE_SECONDS).min(1.0)
    }

    /// From 0 to 1 on the way out of the elevator.
    pub fn alpha(&self, map: &RoomMap) -> f32 {
        if self.enters(map) {
            1.0 - self.offset / TILE as f32
        } else {
            1.0
        }
    }

    fn enters(&self, map: &RoomMap) -> bool {
        self.carrying_box && self.tile == entrance(map, self.info.desk.get())
    }

    /// The image in room pixels. Whole pixels keep the art sharp.
    pub fn area(&self) -> Area {
        let (x, y) = offset(self.facing);
        let left = self.offset.ceil() as i32;
        let rise = if self.is_seated() {
            SEATED_RISE
        } else if self.is_on_sofa() {
            self.seat_rise
        } else if self.is_behind_machine() {
            -MACHINE_DROP
        } else {
            0
        };
        Area::new(
            self.tile.x * TILE - x * left,
            self.tile.y * TILE - y * left - rise,
            TILE,
            TILE,
        )
    }

    /// The row of the floor where the employee is, for the order of drawing.
    pub fn feet(&self) -> i32 {
        if self.is_seated() {
            (self.tile.y + 1) * TILE
        } else if self.is_on_sofa() && self.facing == Facing::Down {
            // In front of the sofa, and behind an employee that stands before it.
            self.tile.y * TILE + 1
        } else if self.is_on_sofa() {
            // Behind the back of a sofa, or on a beanbag.
            (self.tile.y + 1) * TILE
        } else {
            self.area().bottom()
        }
    }

    fn face(&mut self, target: Tile) {
        let (x, y) = (target.x - self.tile.x, target.y - self.tile.y);
        if x != 0 || y != 0 {
            self.facing = if x < 0 {
                Facing::Left
            } else if x > 0 {
                Facing::Right
            } else if y < 0 {
                Facing::Up
            } else {
                Facing::Down
            };
        }
    }

    /// Start to walk to the next tile.
    fn step_toward(&mut self, map: &RoomMap, goals: &[Tile]) -> bool {
        let Some(direction) = first_step(map, self.tile, self.facing, goals) else {
            return false;
        };
        self.facing = direction;
        self.tile = self.tile.step(direction);
        self.offset = TILE as f32;
        true
    }

    fn set_place(&mut self, place: Place) {
        if self.place != place {
            self.arrived = false;
        }
        self.place = place;
    }

    /// Quick replies need no desk. Work, long turns and questions do.
    fn update_desk_need(&mut self, seconds: f32) {
        self.think_seconds = if self.busy() {
            self.think_seconds + seconds
        } else {
            0.0
        };
        let belongs = self.desk_left > 0.0 || self.place == Place::Desk;
        let works = self.busy() && (belongs || self.think_seconds >= DESK_THINK_SECONDS);
        if self.info.waiting || works {
            self.desk_left = DESK_IDLE_SECONDS;
        } else if self.is_sleeping() {
            self.desk_left = 0.0;
        }
    }

    fn next_check_pause(&self) -> f32 {
        CHECK_PAUSE_SECONDS + f32::from(self.info.desk.get() - 1) * CHECK_PAUSE_STEP
    }

    /// Go to the server rack from time to time while a job runs.
    fn plan_check(&mut self, seconds: f32) {
        if !self.waits_for_job() {
            self.check_pause = self.next_check_pause();
            return;
        }
        if !self.errands.is_empty() || self.place != Place::Lounge || !self.arrived {
            return;
        }
        self.check_pause -= seconds;
        if self.check_pause > 0.0 {
            return;
        }
        self.check_pause = self.next_check_pause();
        self.errands
            .push(Errand::new(Place::ServerRack, Visit::Check, CHECK_SECONDS));
    }

    fn say(&mut self, text: String) {
        self.toast.text = text;
        self.toast.left = TOAST_SECONDS;
    }

    fn visit(&mut self, place: Place, target: Option<AgentId>) {
        self.plan_visit(place, target, Visit::Tool);
    }

    fn plan_visit(&mut self, place: Place, target: Option<AgentId>, visit: Visit) {
        if let Some(last) = self.errands.last_mut()
            && last.visit == visit
            && last.place == place
            && last.target == target
        {
            last.left = ERRAND_SECONDS; // Many calls in a row make one visit.
            return;
        }
        if self.errands.len() == ERRAND_LIMIT {
            self.errands.remove(1); // Keep the current visit and the newest ones.
        }
        let mut errand = Errand::new(place, visit, ERRAND_SECONDS);
        errand.target = target;
        errand.folder = visit == Visit::HandIn;
        self.errands.push(errand);
    }

    /// Go to a machine and tell what it reads there.
    fn read(&mut self, bay: Bay, text: String) {
        self.visit(Place::Machine(bay), None);
        if let Some(errand) = self.errands.last_mut() {
            errand.left = READ_SECONDS;
            errand.text = Some(text);
        }
    }

    fn bring(&mut self, mail: MailId) {
        self.visit(Place::Machine(Bay::MAIL), None);
        if let Some(errand) = self.errands.last_mut()
            && !errand.letters.contains(&mail)
        {
            errand.letters.push(mail);
        }
    }
}

/// A fired employee. Its agent is gone already. It packs its things and leaves with the elevator.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LeaverStage {
    /// An employee that still carries its box does not go to the desk.
    ToDesk,
    /// The box stands on the desk.
    Packs,
    /// It carries the box.
    ToElevator,
    /// It walks into the elevator.
    Exits,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Leaver {
    /// Only the summary, the tile, the direction and the offset are in use.
    pub worker: Worker,
    pub stage: LeaverStage,
    pub pack_left: f32,
    /// Seconds since the agent was fired.
    pub age: f32,
}

impl Leaver {
    /// From 1 to 0 on the way into the elevator.
    pub fn alpha(&self) -> f32 {
        if self.stage == LeaverStage::Exits {
            self.worker.offset / TILE as f32
        } else {
            1.0
        }
    }

    /// Returns false when the employee is gone.
    fn update(&mut self, map: &RoomMap, elevator: &mut Elevator, seconds: f32) -> bool {
        self.age += seconds;
        if self.age > LEAVE_TIMEOUT {
            return false;
        }
        if self.stage == LeaverStage::Packs {
            self.pack_left -= seconds;
            if self.pack_left > 0.0 {
                return true;
            }
            self.stage = LeaverStage::ToElevator;
        }
        let mut distance = WALK_SPEED * seconds;
        while distance > 0.0 {
            if self.worker.offset <= 0.0 {
                if self.stage == LeaverStage::Exits {
                    return false;
                }
                if !self.decide(map, elevator) {
                    break;
                }
            }
            let walked = distance.min(self.worker.offset);
            self.worker.offset -= walked;
            distance -= walked;
        }
        true
    }

    /// Start to walk to the next tile, or start the next stage. Returns true if it walks.
    fn decide(&mut self, map: &RoomMap, elevator: &mut Elevator) -> bool {
        let worker = &mut self.worker;
        let leaves = self.stage == LeaverStage::ToElevator;
        let desk = worker.info.desk;
        let goal = if leaves {
            entrance(map, desk.get())
        } else {
            packing_tile(map, desk_index(desk))
        };
        if worker.tile != goal {
            return worker.step_toward(map, &[goal]);
        }
        worker.facing = Facing::Up;
        if !leaves {
            self.stage = LeaverStage::Packs;
            self.pack_left = PACK_SECONDS;
            return false;
        }
        elevator.call();
        if !elevator.is_open() {
            return false;
        }
        // The elevator is in the wall, where nobody else can walk.
        self.stage = LeaverStage::Exits;
        worker.tile = worker.tile.step(Facing::Up);
        worker.offset = TILE as f32;
        true
    }
}

/// Who comes to the coffee table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gathering {
    Meeting,
    /// Only the ones that are idle. Work ends it.
    Break,
}

#[derive(Clone, Debug)]
pub struct Sim {
    map: RoomMap,
    /// Worker i has desk i + 1.
    workers: [Option<Worker>; DESKS],
    /// They use no desk and block nobody.
    leavers: Vec<Leaver>,
    pub elevator: Elevator,
    pub decor: Decor,
    /// Later agents are new employees. They bring a box out of the elevator.
    opened: bool,
    /// The letters that went into the mailbox since the last call of `take_letters`.
    letters: Vec<MailId>,
    /// How many times work was approved.
    approvals: u64,
}

fn entrance(map: &RoomMap, desk: u8) -> Tile {
    let spots = map.spots(Zone::Entrance);
    spot_tile(spots[(usize::from(desk) - 1) % spots.len()])
}

/// Beside the chair, so that a fired employee does not block the next one.
fn packing_tile(map: &RoomMap, desk: usize) -> Tile {
    spot_tile(map.spots(Zone::Desks)[desk]).step(Facing::Right)
}

impl Sim {
    pub fn new(map: RoomMap) -> Self {
        Self {
            map,
            workers: std::array::from_fn(|_| None),
            leavers: Vec::new(),
            elevator: Elevator::default(),
            decor: Decor::default(),
            opened: false,
            letters: Vec::new(),
            approvals: 0,
        }
    }

    pub fn map(&self) -> &RoomMap {
        &self.map
    }

    /// The machines of the floor changed. Visits to a machine that is gone end.
    pub fn set_map(&mut self, map: RoomMap) {
        self.map = map;
        for worker in self.workers.iter_mut().flatten() {
            let gone = |place: Place| {
                place
                    .zone()
                    .is_some_and(|zone| self.map.spots(zone).is_empty())
            };
            let current = worker.errands.first().map(|errand| errand.place);
            worker.errands.retain(|errand| !gone(errand.place));
            if current != worker.errands.first().map(|errand| errand.place) {
                worker.arrived = false;
            }
        }
    }

    /// Worker i has desk i + 1.
    pub fn workers(&self) -> impl Iterator<Item = &Worker> {
        self.workers.iter().flatten()
    }

    pub fn at_desk(&self, desk: usize) -> Option<&Worker> {
        self.workers.get(desk)?.as_ref()
    }

    pub fn leavers(&self) -> &[Leaver] {
        &self.leavers
    }

    /// All employees, to build a fixed scene.
    pub fn scene_mut(&mut self) -> (&mut [Option<Worker>; DESKS], &mut Vec<Leaver>) {
        (&mut self.workers, &mut self.leavers)
    }

    pub fn worker(&self, agent: AgentId) -> Option<&Worker> {
        self.workers().find(|worker| worker.info.id == agent)
    }

    fn worker_mut(&mut self, agent: AgentId) -> Option<&mut Worker> {
        self.workers
            .iter_mut()
            .flatten()
            .find(|worker| worker.info.id == agent)
    }

    /// The front worker at a point in room pixels.
    pub fn worker_at(&self, x: f32, y: f32) -> Option<&Worker> {
        self.workers()
            .filter(|worker| !worker.is_away() && worker.area().contains_point(x, y))
            .max_by_key(|worker| worker.area().y)
    }

    /// The mails that are on their way to the mailbox.
    pub fn carried_letters(&self) -> impl Iterator<Item = MailId> {
        let errands = self.workers().flat_map(|worker| &worker.errands);
        errands.flat_map(|errand| errand.letters.iter().copied())
    }

    pub fn take_letters(&mut self) -> Vec<MailId> {
        std::mem::take(&mut self.letters)
    }

    /// How many times work was approved since the start.
    pub fn approvals(&self) -> u64 {
        self.approvals
    }

    pub fn anyone_uses(&self, place: Place) -> bool {
        self.workers()
            .any(|worker| !worker.is_away() && worker.arrived && worker.place == place)
    }

    /// Something moves so fast that the room needs all frames.
    pub fn is_moving(&self) -> bool {
        self.elevator.is_moving()
            || self.decor.is_moving()
            || self
                .leavers
                .iter()
                .any(|leaver| leaver.worker.is_walking() || leaver.stage == LeaverStage::Packs)
            || self.workers().any(|worker| {
                let fading = worker.toast.left > 0.0 && worker.toast.left <= TOAST_FADE_SECONDS;
                worker.is_walking() || worker.unpack_left > 0.0 || fading
            })
    }

    /// Take the current agents. New ones get a worker, and missing ones leave.
    pub fn sync<'a>(&mut self, agents: impl IntoIterator<Item = &'a AgentSummary>) {
        let mut present = [false; DESKS];
        for agent in agents {
            let index = desk_index(agent.desk);
            present[index] = true;
            let known = self.workers[index]
                .as_ref()
                .is_some_and(|worker| worker.info.id == agent.id);
            if !known {
                if let Some(worker) = self.workers[index].take() {
                    self.dismiss(worker);
                }
                self.workers[index] = Some(self.arrive(agent));
            }
            let seat = self.map.seat(agent.desk);
            let Some(worker) = &mut self.workers[index] else {
                continue;
            };
            if agent.away.is_some() && (!known || !worker.is_away()) {
                *worker =
                    Worker::standing(agent.clone(), spot_tile(seat), seat.facing, Place::Desk);
            }
            if worker.info != *agent {
                worker.info = agent.clone();
            }
        }
        for (index, present) in present.into_iter().enumerate() {
            if !present && let Some(worker) = self.workers[index].take() {
                self.dismiss(worker);
            }
        }
        self.opened = true;
    }

    fn arrive(&mut self, agent: &AgentSummary) -> Worker {
        let index = desk_index(agent.desk);
        if self.opened {
            // The first step leads out of the elevator.
            let tile = entrance(&self.map, agent.desk.get());
            let mut worker = Worker::standing(agent.clone(), tile, Facing::Down, Place::Desk);
            worker.offset = TILE as f32;
            worker.carrying_box = true;
            if agent.away.is_none() {
                self.elevator.call();
            }
            return worker;
        }
        let spot = self.map.spots(Zone::Lounge)[index];
        let mut worker =
            Worker::standing(agent.clone(), spot_tile(spot), spot.facing, Place::Lounge);
        if worker.is_sleeping()
            && let Some(seat) = self.free_seat()
        {
            let spot = self.map.spots(Zone::Sofa)[seat];
            self.take_seat(&mut worker, seat);
            worker.tile = spot_tile(spot);
            worker.facing = spot.facing;
            worker.place = Place::Sofa;
            worker.arrived = true;
        }
        worker
    }

    /// The agent is gone, but its employee is still in the room.
    fn dismiss(&mut self, worker: Worker) {
        if worker.is_away() {
            return;
        }
        if self.leavers.len() == DESKS {
            // The one who left first disappears.
            let oldest = (0..DESKS).max_by(|a, b| {
                let age = |i: usize| self.leavers[i].age;
                age(*a).total_cmp(&age(*b))
            });
            if let Some(oldest) = oldest {
                self.leavers.remove(oldest);
            }
        }
        let stage = if worker.carrying_box {
            LeaverStage::ToElevator
        } else {
            LeaverStage::ToDesk
        };
        let mut gone = Worker::standing(worker.info, worker.tile, worker.facing, Place::Lounge);
        gone.offset = worker.offset;
        self.leavers.push(Leaver {
            worker: gone,
            stage,
            pack_left: 0.0,
            age: 0.0,
        });
    }

    /// Call the employees to the coffee table at once.
    pub fn gather(&mut self, gathering: Gathering) {
        let meeting = gathering == Gathering::Meeting;
        for worker in self.workers.iter_mut().flatten() {
            if worker.is_away() || (!meeting && (worker.busy() || worker.info.waiting)) {
                continue;
            }
            if worker.is_checking() {
                worker.errands.remove(0);
                worker.arrived = false;
            }
            let (visit, left) = match gathering {
                Gathering::Meeting => (Visit::Meeting, MEETING_SECONDS),
                Gathering::Break => (Visit::Break, BREAK_SECONDS),
            };
            let mut errand = Errand::new(Place::CoffeeTable, visit, left);
            match worker.errands.first_mut() {
                Some(first) if first.place == Place::CoffeeTable => {
                    errand.spot = first.spot; // Stay there for the next meeting.
                    *first = errand;
                }
                first => {
                    // The interrupted errand goes on later. If there are too many, the newest one is lost.
                    if let Some(first) = first {
                        first.spot = None;
                    }
                    worker.errands.truncate(ERRAND_LIMIT - 1);
                    worker.errands.insert(0, errand);
                }
            }
            if !meeting {
                worker.desk_left = 0.0;
            }
        }
    }

    /// Stop the time of the popup of one agent.
    pub fn hold_toast(&mut self, agent: Option<AgentId>) {
        for worker in self.workers.iter_mut().flatten() {
            worker.toast.held = agent == Some(worker.info.id);
        }
    }

    /// Remove the popup of an agent.
    pub fn drop_toast(&mut self, agent: AgentId) {
        if let Some(worker) = self.worker_mut(agent) {
            worker.toast = Toast::default();
        }
    }

    pub fn event(&mut self, event: &AgentEvent) {
        // The stamp needs no employee. The agent of the to-do can be away or gone.
        if matches!(event.activity, Activity::ApproveWork { .. }) {
            self.approvals += 1;
            return;
        }
        let recipient = match &event.activity {
            Activity::PeerMessage { recipient, .. } => self
                .worker(*recipient)
                .map(|worker| worker.info.name.clone()),
            _ => None,
        };
        let bay = match &event.activity {
            Activity::Machine { machine, .. } => self.bay(machine),
            Activity::ReadTicket { .. } => Some(Bay::TICKETS),
            Activity::SendMail { .. } => Some(Bay::MAIL),
            _ => None,
        };
        let bay = bay.filter(|bay| self.map.machine_in(*bay).is_some());
        let Some(worker) = self.worker_mut(event.agent) else {
            return;
        };
        match &event.activity {
            Activity::Away { text, .. } | Activity::LeadChanged { text, .. } => {
                return worker.say(text.clone());
            }
            Activity::Returned { .. } => return worker.say(RETURNED.to_owned()),
            _ => {}
        }
        if worker.is_away() {
            return;
        }
        match &event.activity {
            Activity::Todo { .. } => worker.visit(Place::Whiteboard, None),
            Activity::PeerMessage {
                recipient: target,
                text,
            } => {
                if let Some(name) = recipient {
                    worker.say(format!("-> {name}: {text}"));
                }
                worker.visit(Place::Agent, Some(*target));
            }
            Activity::Background { .. } => worker.visit(Place::ServerRack, None),
            Activity::PresentFiles { .. } => worker.visit(Place::Printer, None),
            Activity::Machine { .. } => {
                if let Some(bay) = bay {
                    worker.visit(Place::Machine(bay), None);
                }
            }
            Activity::ReadTicket { ticket } => {
                if let Some(bay) = bay {
                    worker.read(bay, format!("Reading ticket #{ticket}"));
                }
            }
            Activity::SendMail { mail, .. } => {
                if bay.is_some() {
                    worker.bring(*mail);
                }
            }
            Activity::SubmitWork { recipient, .. } => {
                if let Some(lead) = recipient.filter(|lead| *lead != event.agent) {
                    worker.plan_visit(Place::Agent, Some(lead), Visit::HandIn);
                }
            }
            Activity::WorkTool { .. } => worker.desk_left = DESK_IDLE_SECONDS,
            Activity::Reply { text, direct } => {
                // The work that the agents give each other makes too many popups.
                if *direct || worker.info.reporting_to.is_none() {
                    worker.say(text.clone());
                }
            }
            // The summary shows how long the question is open.
            Activity::AskUser
            | Activity::ApproveWork { .. }
            | Activity::Away { .. }
            | Activity::LeadChanged { .. }
            | Activity::Returned { .. } => {}
        }
    }

    fn bay(&self, machine: &MachineId) -> Option<Bay> {
        self.map.bay_of(machine)
    }

    pub fn update(&mut self, seconds: f32) {
        let seconds = seconds.min(STEP_LIMIT);
        self.elevator.update(seconds);
        self.decor.update(seconds);
        let (map, elevator) = (&self.map, &mut self.elevator);
        self.leavers
            .retain_mut(|leaver| leaver.update(map, elevator, seconds));
        for index in 0..DESKS {
            // The other workers stay in the list, so the worker can look at them.
            if let Some(mut worker) = self.workers[index].take() {
                self.update_worker(&mut worker, seconds);
                self.workers[index] = Some(worker);
            }
        }
    }

    fn update_worker(&mut self, worker: &mut Worker, seconds: f32) {
        if !worker.toast.held {
            worker.toast.left = (worker.toast.left - seconds).max(0.0);
        }
        if worker.is_away() {
            return;
        }
        worker.update_desk_need(seconds);
        if worker.unpack_left > 0.0 {
            worker.unpack_left = (worker.unpack_left - seconds).max(0.0);
            if worker.unpack_left > 0.0 {
                return;
            }
            worker.carrying_box = false;
        }
        if worker.enters(&self.map) && worker.offset >= TILE as f32 {
            self.elevator.call();
            if !self.elevator.is_open() {
                return;
            }
        }
        worker.plan_check(seconds);
        self.choose_place(worker, seconds);
        let mut distance = WALK_SPEED * seconds;
        while distance > 0.0 {
            if worker.offset <= 0.0 {
                self.decide(worker);
            }
            if worker.offset <= 0.0 {
                break;
            }
            let walked = distance.min(worker.offset);
            worker.offset -= walked;
            distance -= walked;
        }
        if worker.offset <= 0.0 {
            self.decide(worker);
        }
        if !worker.arrived {
            return;
        }
        let (busy, waiting) = (worker.busy(), worker.info.waiting);
        match worker.errands.first_mut() {
            Some(errand) if errand.place == worker.place => {
                if let Some(text) = errand.text.take() {
                    worker.toast = Toast {
                        text,
                        left: errand.left,
                        held: false,
                    };
                }
                self.letters.append(&mut errand.letters);
                errand.folder = false;
                if !(errand.visit == Visit::Meeting && busy) {
                    errand.left -= seconds;
                }
            }
            _ if worker.place == Place::Desk && !busy && !waiting => {
                worker.desk_left = (worker.desk_left - seconds).max(0.0);
            }
            _ => {}
        }
    }

    /// The worker has no more reason for this errand.
    fn errand_over(&self, worker: &Worker, errand: &Errand) -> bool {
        let table = errand.place == Place::CoffeeTable;
        let limit = if table {
            GATHER_TIMEOUT
        } else {
            ERRAND_TIMEOUT
        };
        if errand.left <= 0.0 || errand.age >= limit {
            return true;
        }
        match errand.visit {
            Visit::Check => !worker.waits_for_job(),
            Visit::Break => worker.busy() || worker.info.waiting,
            Visit::Meeting => false,
            Visit::Tool | Visit::HandIn => errand
                .target
                .is_some_and(|target| self.worker(target).is_none()),
        }
    }

    /// The tile that a worker claimed for its errand or for its sleep. The seats of a sofa that shows its
    /// back are on the same tiles as places at the coffee table.
    fn claimed_tile(&self, worker: &Worker) -> Option<Tile> {
        let errand = worker.errands.first();
        let place = errand.and_then(|errand| Some((errand.place.zone()?, errand.spot?)));
        let seat = worker.sofa.map(|seat| (Zone::Sofa, seat));
        let (zone, index) = place.or(seat)?;
        self.map.spots(zone).get(index).copied().map(spot_tile)
    }

    /// The first spot of a zone that nobody else claimed.
    fn free_spot(&self, zone: Zone) -> Option<usize> {
        let mut spots = self.map.spots(zone).iter();
        spots.position(|spot| {
            let tile = Some(spot_tile(*spot));
            self.workers()
                .all(|other| other.is_away() || self.claimed_tile(other) != tile)
        })
    }

    fn free_seat(&self) -> Option<usize> {
        self.free_spot(Zone::Sofa)
    }

    fn take_seat(&self, worker: &mut Worker, seat: usize) {
        worker.sofa = Some(seat);
        worker.seat_rise = self.map.seats()[seat].rise;
    }

    fn choose_place(&self, worker: &mut Worker, mut seconds: f32) {
        if worker.carrying_box {
            return; // Errands wait until the box is unpacked.
        }
        while let Some(mut errand) = worker.errands.first().cloned() {
            errand.age += seconds;
            if !self.errand_over(worker, &errand) {
                let visits_agent = errand.place == Place::Agent;
                if !visits_agent && errand.spot.is_none() {
                    errand.spot = errand.place.zone().and_then(|zone| self.free_spot(zone));
                }
                let (place, waits) = (errand.place, !visits_agent && errand.spot.is_none());
                worker.errands[0] = errand;
                if waits {
                    break; // The zone is full. Wait at the usual place.
                }
                worker.sofa = None;
                worker.set_place(place);
                return;
            }
            // From an errand, a worker with a turn goes to its desk, and an idle one goes to the lounge.
            // A look at a job does not count, so that a quick reply needs no desk.
            if worker.place == errand.place && errand.visit != Visit::Check {
                worker.desk_left = if worker.busy() {
                    DESK_IDLE_SECONDS
                } else {
                    0.0
                };
            }
            worker.errands.remove(0);
            worker.arrived = false;
            seconds = 0.0;
        }
        if !worker.is_sleeping() {
            worker.sofa = None;
        } else if worker.sofa.is_none()
            && let Some(seat) = self.free_seat()
        {
            self.take_seat(worker, seat);
        }
        worker.set_place(if worker.desk_left > 0.0 {
            Place::Desk
        } else if worker.sofa.is_some() {
            Place::Sofa
        } else {
            Place::Lounge
        });
    }

    /// The tile of the worker that talks to this one now.
    fn speaker_of(&self, worker: &Worker) -> Option<Tile> {
        self.workers()
            .find(|other| !other.is_away() && other.listener() == Some(worker.info.id))
            .map(|other| other.tile)
    }

    /// The tiles beside the other worker where nobody else stands.
    fn talk_goals(&self, target: Tile) -> Vec<Tile> {
        crate::map::DIRECTIONS
            .into_iter()
            .map(|direction| target.step(direction))
            .filter(|tile| self.map.walkable(*tile) && !self.map.is_seat(*tile))
            .filter(|tile| {
                self.workers()
                    .all(|other| other.is_away() || !other.arrived || other.tile != *tile)
            })
            .collect()
    }

    /// The tile and the direction of the current goal in a zone.
    fn goal_spot(&self, worker: &Worker) -> Option<Spot> {
        let own = desk_index(worker.info.desk);
        let index = match worker.place {
            Place::Desk | Place::Lounge => own,
            Place::Sofa => worker.sofa?,
            _ => worker.errands.first()?.spot?,
        };
        self.map.spots(worker.place.zone()?).get(index).copied()
    }

    /// A standing worker uses its place, waits, or starts to walk to the next tile.
    fn decide(&self, worker: &mut Worker) {
        let speaker = self.speaker_of(worker);
        if worker.is_thinking() {
            match speaker {
                Some(tile) => worker.face(tile),
                None => worker.facing = Facing::Down, // Look at the user.
            }
            return;
        }
        if worker.arrived {
            match (speaker, worker.place) {
                (Some(tile), place) if place != Place::Desk && place != Place::Sofa => {
                    worker.face(tile);
                }
                (_, Place::Lounge) => {
                    let spots = self.map.spots(Zone::Lounge);
                    worker.facing = spots[desk_index(worker.info.desk)].facing;
                }
                _ => {}
            }
            return;
        }
        let (goals, facing) = if worker.carrying_box {
            let tile = packing_tile(&self.map, desk_index(worker.info.desk));
            (vec![tile], Some(Facing::Up))
        } else if worker.place == Place::Agent {
            let Some(errand) = worker.errands.first() else {
                return;
            };
            // The errand ends in the next frame if the target is gone.
            let Some(target) = errand.target.and_then(|target| self.worker(target)) else {
                return;
            };
            let target = if errand.visit == Visit::HandIn {
                spot_tile(self.map.seat(target.info.desk))
            } else {
                target.tile
            };
            let goals = self.talk_goals(target);
            if goals.contains(&worker.tile) {
                worker.arrived = true;
                worker.face(target);
                return;
            }
            (goals, None)
        } else {
            let Some(spot) = self.goal_spot(worker) else {
                return;
            };
            (vec![spot_tile(spot)], Some(spot.facing))
        };
        if goals.contains(&worker.tile) {
            if worker.carrying_box {
                worker.unpack_left = UNPACK_SECONDS;
            } else {
                worker.arrived = true;
            }
            if let Some(facing) = facing {
                worker.facing = facing;
            }
            return;
        }
        if let Some(tile) = speaker {
            worker.face(tile); // Listen before walking on.
            return;
        }
        worker.step_toward(&self.map, &goals);
    }
}

/// The picture above an employee. The first matching state wins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Badge {
    /// The agent has a question for the user.
    Question,
    /// The CLI failed.
    Error,
    /// The agent thinks or talks.
    Speech,
    /// The agent waits for a background job.
    Hourglass,
    /// The CLI sleeps.
    Sleep,
}

impl Worker {
    pub fn badge(&self) -> Option<Badge> {
        if self.is_away() {
            return None;
        }
        if self.info.waiting {
            return Some(Badge::Question);
        }
        if self.has_failed() {
            return Some(Badge::Error);
        }
        if self.toast.left > 0.0 {
            return None; // The popup shows what it says.
        }
        if self.is_thinking() || self.listener().is_some() || self.speaks_at_table() {
            return Some(Badge::Speech);
        }
        if self.waits_for_job() {
            return Some(Badge::Hourglass);
        }
        (self.is_sleeping() && !self.carrying_box).then_some(Badge::Sleep)
    }
}
