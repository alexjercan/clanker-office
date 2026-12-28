//! The life of the employees, without a window. This is the check of the C version, and the checks of
//! the elevator, the sleep, the external machines and two floors.

mod common;

use common::{agent, bay, floor, id, machine};
use office_core::agent::{AgentSummary, Away, AwayReason, ProcessState, TurnState};
use office_core::event::{Activity, AgentEvent};
use office_core::ids::{MailId, TodoId};
use office_core::machine::{Bay, Facing};
use office_machines::OfficeMachine;
use office_sim::map::{Area, DESKS, RoomMap, TILE, Tile, WALL_ROWS, Zone, desk_index, spot_tile};
use office_sim::sim::{
    Badge, ERRAND_LIMIT, Gathering, Leaver, LeaverStage, Place, Sim, Visit, Worker,
};

/// The room that is like the one of version 1.
const FRONT_DESK: u32 = 4;
const FRAMES: u32 = 60;
const FRAME: f32 = 1.0 / FRAMES as f32;

fn frames(seconds: f32) -> u32 {
    (seconds * FRAMES as f32) as u32
}

struct Room {
    sim: Sim,
    agents: Vec<AgentSummary>,
}

fn distance(a: Area, b: Area) -> i32 {
    (a.x - b.x).abs() + (a.y - b.y).abs()
}

fn todo() -> Activity {
    Activity::Todo {
        tool: "todo_list".into(),
    }
}

fn job() -> Activity {
    Activity::Background {
        tool: "background_start".into(),
    }
}

fn files() -> Activity {
    Activity::PresentFiles {
        tool: "attach_files".into(),
    }
}

fn work() -> Activity {
    Activity::WorkTool {
        name: "bash".into(),
    }
}

fn peer(recipient: u32) -> Activity {
    Activity::PeerMessage {
        recipient: id(recipient),
        text: "Text".into(),
    }
}

fn hand_in(recipient: Option<u32>) -> Activity {
    Activity::SubmitWork {
        todo: TodoId::new(3).unwrap(),
        recipient: recipient.map(id),
    }
}

fn reply(direct: bool) -> Activity {
    Activity::Reply {
        text: "Text".into(),
        direct,
    }
}

fn busy(on: bool) -> TurnState {
    if on {
        TurnState::Active
    } else {
        TurnState::Idle
    }
}

impl Room {
    fn new(agents: Vec<AgentSummary>) -> Self {
        let mut sim = Sim::new(RoomMap::office(floor(FRONT_DESK), &[]));
        sim.sync(&agents);
        Self { sim, agents }
    }

    fn worker(&self, number: u32) -> &Worker {
        self.sim.worker(id(number)).unwrap()
    }

    fn leaver(&self, number: u32) -> Option<&Leaver> {
        self.sim
            .leavers()
            .iter()
            .find(|leaver| leaver.worker.info.id == id(number))
    }

    fn edit(&mut self, number: u32) -> &mut AgentSummary {
        self.agents
            .iter_mut()
            .find(|agent| agent.id == id(number))
            .unwrap()
    }

    fn turn(&mut self, number: u32, on: bool) {
        self.edit(number).turn = busy(on);
    }

    fn hire(&mut self, number: u32, desk: u8) {
        self.agents.push(agent(number, desk));
        self.sim.sync(&self.agents);
    }

    fn fire(&mut self, number: u32) {
        self.agents.retain(|agent| agent.id != id(number));
        self.sim.sync(&self.agents);
    }

    fn event(&mut self, number: u32, activity: Activity) {
        self.sim.event(&AgentEvent {
            agent: id(number),
            activity,
        });
    }

    /// One frame. Nobody jumps, stands on a prop, or crosses the chair of another desk.
    fn frame(&mut self) {
        let before: Vec<_> = (0..DESKS)
            .map(|desk| {
                self.sim
                    .at_desk(desk)
                    .map(|worker| (worker.info.id, worker.area(), raised(worker)))
            })
            .collect();
        self.sim.sync(&self.agents);
        self.sim.update(FRAME);
        let map = self.sim.map();
        for (desk, before) in before.into_iter().enumerate() {
            let Some(worker) = self.sim.at_desk(desk) else {
                continue;
            };
            assert!(map.walkable(worker.tile));
            let seats = map.spots(Zone::Desks).iter().enumerate();
            for (other, seat) in seats {
                assert!(other == desk || spot_tile(*seat) != worker.tile);
            }
            if let Some((known, area, was_raised)) = before
                && known == worker.info.id
                && !was_raised
                && !raised(worker)
            {
                assert!(distance(worker.area(), area) <= 5);
            }
        }
    }

    fn run(&mut self, seconds: f32) {
        for _ in 0..frames(seconds) {
            self.frame();
        }
    }

    fn at(&self, number: u32, place: Place) -> bool {
        let worker = self.worker(number);
        worker.arrived && worker.place == place
    }

    #[track_caller]
    fn expect(&mut self, number: u32, place: Place, seconds: f32) {
        for _ in 0..frames(seconds) {
            if self.at(number, place) {
                return;
            }
            self.frame();
        }
        let worker = self.worker(number);
        assert!(
            self.at(number, place),
            "{place:?}, but {:?} at {:?}",
            worker.place,
            worker.tile
        );
    }

    /// A fired employee goes to its desk, packs, and leaves with the elevator, without a jump.
    #[track_caller]
    fn expect_exit(&mut self, number: u32, desk: usize) {
        let seat = spot_tile(self.sim.map().spots(Zone::Desks)[desk - 1]);
        let mut stage = LeaverStage::ToDesk;
        assert_eq!(self.leaver(number).unwrap().stage, stage);
        let mut packed = 0;
        for _ in 0..frames(30.0) {
            let Some(leaver) = self.leaver(number) else {
                break;
            };
            let before = leaver.worker.area();
            self.frame();
            let Some(now) = self.leaver(number) else {
                break;
            };
            assert!(now.stage >= stage && now.stage as u8 <= stage as u8 + 1);
            stage = now.stage;
            assert!(distance(now.worker.area(), before) <= 5);
            if stage == LeaverStage::Packs {
                packed += 1;
                assert_eq!(now.worker.facing, Facing::Up);
                assert_eq!(now.worker.tile, seat.step(Facing::Right));
            }
            if stage == LeaverStage::Exits {
                assert!(now.worker.tile.y < WALL_ROWS && self.sim.elevator.is_open());
            } else {
                assert!(self.sim.map().walkable(now.worker.tile));
            }
        }
        assert!(self.leaver(number).is_none() && stage == LeaverStage::Exits);
        assert!(packed >= frames(1.0));
    }

    /// A new employee comes out of the elevator, brings its box to its desk and unpacks it, without a jump.
    #[track_caller]
    fn expect_entry(&mut self, number: u32, desk: usize) {
        let seat = spot_tile(self.sim.map().spots(Zone::Desks)[desk - 1]);
        let worker = self.worker(number);
        assert!(worker.carrying_box && worker.tile.y == WALL_ROWS);
        assert!(worker.area().y < WALL_ROWS * TILE);
        assert_eq!(worker.alpha(self.sim.map()), 0.0);
        let mut unpacked = 0;
        for _ in 0..frames(20.0) {
            if !self.worker(number).carrying_box {
                break;
            }
            let waits = self.worker(number).offset >= TILE as f32 && !self.sim.elevator.is_open();
            self.frame();
            let worker = self.worker(number);
            assert!(!worker.is_seated() && !worker.is_thinking());
            assert!(
                !waits || self.sim.elevator.is_called(),
                "the doors open for the new employee"
            );
            if worker.unpack_left <= 0.0 {
                continue;
            }
            unpacked += 1;
            assert_eq!((worker.facing, worker.offset), (Facing::Up, 0.0));
            assert_eq!(worker.tile, seat.step(Facing::Right));
            assert_eq!(worker.alpha(self.sim.map()), 1.0);
        }
        assert!(!self.worker(number).carrying_box);
        assert!((frames(0.7)..=frames(1.0)).contains(&unpacked));
    }

    /// The first employee is in the lounge.
    fn with_one() -> Self {
        let mut room = Self::new(Vec::new());
        room.hire(11, 1);
        room.expect_entry(11, 1);
        room.expect(11, Place::Lounge, 15.0);
        room
    }

    /// All desks have an employee, and all are in the lounge.
    fn full() -> Self {
        Self::new(
            (1..=8)
                .map(|desk| agent(20 + u32::from(desk), desk))
                .collect(),
        )
    }

    fn numbers(&self) -> Vec<u32> {
        self.agents.iter().map(|agent| agent.id.get()).collect()
    }
}

/// Sitting down, standing up and the step to a console move the image. An away employee is not in the
/// room.
fn raised(worker: &Worker) -> bool {
    worker.is_seated() || worker.is_on_sofa() || worker.is_behind_machine() || worker.is_away()
}

fn beside(a: &Worker, b: &Worker) -> bool {
    (a.tile.x - b.tile.x).abs() + (a.tile.y - b.tile.y).abs() == 1
}

#[test]
fn a_quick_reply_needs_no_desk() {
    let mut room = Room::with_one();
    let (spot, rest) = (room.worker(11).tile, room.worker(11).facing);
    for _ in 0..3 {
        room.turn(11, true);
        for _ in 0..frames(5.0) {
            room.frame();
            let worker = room.worker(11);
            assert!(worker.is_thinking() && !worker.is_walking() && worker.facing == Facing::Down);
            assert_eq!(worker.badge(), Some(Badge::Speech));
        }
        room.turn(11, false);
        room.run(2.0);
        assert!(room.at(11, Place::Lounge) && !room.worker(11).is_thinking());
        assert_eq!((room.worker(11).tile, room.worker(11).facing), (spot, rest));
        assert_eq!(room.worker(11).badge(), None);
    }
}

#[test]
fn a_long_turn_needs_the_desk() {
    let mut room = Room::with_one();
    room.turn(11, true);
    room.run(5.5);
    assert!(room.worker(11).is_thinking());
    room.run(1.0);
    assert!(!room.worker(11).is_thinking() && room.worker(11).place == Place::Desk);
    room.expect(11, Place::Desk, 15.0);
    let worker = room.worker(11);
    assert!(worker.is_seated() && worker.facing == Facing::Up && worker.is_typing());
    room.run(90.0);
    assert!(room.at(11, Place::Desk));
    // After the turn, the worker stays there for a minute.
    room.turn(11, false);
    room.run(50.0);
    assert!(room.at(11, Place::Desk) && !room.worker(11).is_typing());
    // A quick reply at the desk starts the minute again.
    room.turn(11, true);
    room.frame();
    assert!(room.worker(11).is_typing());
    room.turn(11, false);
    room.run(59.0);
    assert!(room.at(11, Place::Desk));
    room.run(2.0);
    assert!(room.worker(11).place == Place::Lounge && room.worker(11).is_walking());

    // A message on the way stops the worker, and it walks on after the reply.
    room.turn(11, true);
    room.run(1.0);
    assert!(room.worker(11).is_thinking() && !room.worker(11).arrived);
    room.turn(11, false);
    room.expect(11, Place::Lounge, 20.0);

    // A message in the last moment at the desk does not make the worker stand on its chair.
    room.event(11, work());
    room.expect(11, Place::Desk, 15.0);
    while room.worker(11).desk_left > 0.0 {
        room.frame();
    }
    assert!(room.at(11, Place::Desk));
    room.turn(11, true);
    room.run(1.0);
    assert!(room.at(11, Place::Desk));
    room.turn(11, false);
    room.expect(11, Place::Lounge, 80.0);

    // A work tool sends the worker to its desk at once, also if the turn ends on the way.
    room.turn(11, true);
    room.frame();
    room.event(11, work());
    room.frame();
    assert_eq!(room.worker(11).place, Place::Desk);
    room.turn(11, false);
    room.expect(11, Place::Desk, 15.0);
    assert!(room.worker(11).is_typing());
}

#[test]
fn errands_run_in_order() {
    let mut room = Room::with_one();
    room.turn(11, true);
    room.event(11, work());
    room.expect(11, Place::Desk, 15.0);
    // Repeated calls make one visit.
    for _ in 0..20 {
        room.event(11, todo());
    }
    room.event(11, job());
    room.event(11, files());
    assert_eq!(room.worker(11).errands.len(), 3);
    for place in [
        Place::Whiteboard,
        Place::ServerRack,
        Place::Printer,
        Place::Desk,
    ] {
        room.expect(11, place, 15.0);
    }
    assert!(room.worker(11).errands.is_empty());

    // Too many errands: the current one and the newest ones stay.
    for _ in 0..3 {
        room.event(11, todo());
        room.event(11, job());
    }
    room.event(11, files());
    let places: Vec<Place> = room
        .worker(11)
        .errands
        .iter()
        .map(|errand| errand.place)
        .collect();
    assert_eq!(places.len(), ERRAND_LIMIT);
    assert_eq!(
        (places[0], places[ERRAND_LIMIT - 1]),
        (Place::Whiteboard, Place::Printer)
    );
    room.expect(11, Place::Printer, 60.0);
    room.expect(11, Place::Desk, 15.0);

    // A question also belongs to the desk.
    room.turn(11, false);
    room.edit(11).waiting = true;
    room.run(10.0);
    assert!(room.at(11, Place::Desk));
    assert_eq!(room.worker(11).badge(), Some(Badge::Question));
    room.edit(11).waiting = false;
    room.expect(11, Place::Lounge, 80.0);
}

#[test]
fn a_running_job_brings_the_worker_to_the_rack_again_and_again() {
    let mut room = Room::with_one();
    // From the server rack, the worker goes to the lounge if it is idle, and to its desk if it has a turn.
    room.edit(11).background_active = 1;
    room.turn(11, true);
    room.event(11, job());
    room.expect(11, Place::ServerRack, 15.0);
    room.turn(11, false);
    room.expect(11, Place::Lounge, 15.0);
    room.run(10.0);
    assert!(room.at(11, Place::Lounge));
    assert_eq!(room.worker(11).badge(), Some(Badge::Hourglass));
    room.turn(11, true);
    room.event(11, job());
    room.expect(11, Place::ServerRack, 15.0);
    room.expect(11, Place::Desk, 15.0);
    room.turn(11, false);
    room.event(11, job());
    room.expect(11, Place::ServerRack, 15.0);
    room.expect(11, Place::Lounge, 15.0);
    room.edit(11).background_active = 0;
    room.frame();

    room.edit(11).background_active = 1;
    for _ in 0..3 {
        room.run(14.0);
        assert!(room.at(11, Place::Lounge) && room.worker(11).waits_for_job());
        room.expect(11, Place::ServerRack, 10.0);
        assert_eq!(room.worker(11).facing, Facing::Up);
        room.run(4.0);
        assert!(room.at(11, Place::ServerRack));
        room.expect(11, Place::Lounge, 10.0);
    }
    // The end of the job ends the walk at once.
    for _ in 0..frames(20.0) {
        if room.worker(11).errands.is_empty() {
            room.frame();
        }
    }
    assert_eq!(room.worker(11).errands.len(), 1);
    room.edit(11).background_active = 0;
    room.frame();
    assert!(room.worker(11).errands.is_empty() && room.worker(11).place == Place::Lounge);
    room.run(40.0);
    assert!(room.at(11, Place::Lounge) && room.worker(11).errands.is_empty());

    // A prompt at the rack ends the look. A quick reply needs no desk, and the looks go on after it.
    room.edit(11).background_active = 1;
    room.expect(11, Place::ServerRack, 25.0);
    room.turn(11, true);
    room.run(1.0);
    let worker = room.worker(11);
    assert!(worker.is_thinking() && worker.errands.is_empty() && !worker.waits_for_job());
    room.turn(11, false);
    room.expect(11, Place::Lounge, 10.0);
    room.expect(11, Place::ServerRack, 25.0);
    // The agent uses a job tool at the rack: this is a new visit, and then it works at its desk.
    room.turn(11, true);
    room.event(11, job());
    room.run(1.0);
    assert!(room.at(11, Place::ServerRack));
    let errands = &room.worker(11).errands;
    assert!(errands.len() == 1 && errands[0].visit == Visit::Tool);
    room.expect(11, Place::Desk, 15.0);
    // An idle worker stays at its desk for the rest of the minute, and then it looks again.
    room.turn(11, false);
    room.run(50.0);
    assert!(room.at(11, Place::Desk) && room.worker(11).waits_for_job());
    room.expect(11, Place::ServerRack, 50.0);
    // A question keeps it at the desk.
    room.edit(11).waiting = true;
    room.expect(11, Place::Desk, 15.0);
    room.run(40.0);
    assert!(room.at(11, Place::Desk));
    room.edit(11).waiting = false;
    // A meeting and a break end the look, and it does not go on after them.
    for gathering in [Gathering::Break, Gathering::Meeting] {
        room.expect(11, Place::ServerRack, 100.0);
        room.sim.gather(gathering);
        let errands = &room.worker(11).errands;
        assert!(errands.len() == 1 && errands[0].place == Place::CoffeeTable);
        room.expect(11, Place::CoffeeTable, 15.0);
        room.expect(11, Place::Lounge, 45.0);
    }
}

#[test]
fn agents_visit_each_other_to_talk() {
    let mut room = Room::with_one();
    room.hire(12, 8);
    room.turn(12, true);
    room.expect(12, Place::Desk, 20.0);
    // To someone who sits.
    room.event(11, peer(12));
    room.expect(11, Place::Agent, 20.0);
    assert!(beside(room.worker(11), room.worker(12)));
    assert!(room.at(12, Place::Desk) && room.worker(12).facing == Facing::Up);
    // To someone who stands. The listener faces the speaker.
    room.expect(11, Place::Lounge, 20.0);
    room.event(12, peer(11));
    room.expect(12, Place::Agent, 20.0);
    room.frame();
    assert!(beside(room.worker(11), room.worker(12)));
    assert_ne!(room.worker(11).facing, room.worker(12).facing);
    room.expect(12, Place::Desk, 20.0);

    // Two workers that look for each other meet.
    room.event(11, peer(12));
    room.event(12, peer(11));
    for _ in 0..frames(20.0) {
        if !(room.at(11, Place::Agent) && room.at(12, Place::Agent)) {
            room.frame();
        }
    }
    assert!(room.at(11, Place::Agent) && room.at(12, Place::Agent));
    assert!(beside(room.worker(11), room.worker(12)));

    // A message to a fired agent ends. Its desk is free again, and the other one keeps its desk.
    room.fire(12);
    room.frame();
    assert!(room.sim.worker(id(12)).is_none() && room.sim.at_desk(7).is_none());
    assert!(room.worker(11).errands.is_empty());
}

#[test]
fn an_agent_brings_its_work_to_the_desk_of_the_lead() {
    let mut room = Room::full();
    let desk = spot_tile(room.sim.map().spots(Zone::Desks)[0]);
    let beside_desk =
        |worker: &Worker| (worker.tile.x - desk.x).abs() + (worker.tile.y - desk.y).abs() == 1;
    // The lead is in the lounge. The folder goes to its desk, and the lead does not look up.
    let lead = room.worker(21).facing;
    room.event(28, hand_in(Some(21)));
    room.event(28, hand_in(Some(21))); // The same visit.
    room.frame();
    assert_eq!(room.worker(28).errands.len(), 1);
    for _ in 0..frames(20.0) {
        if room.at(28, Place::Agent) {
            break;
        }
        assert!(room.worker(28).carries_folder());
        room.frame();
    }
    assert!(room.at(28, Place::Agent) && beside_desk(room.worker(28)));
    room.frame();
    assert!(
        !room.worker(28).carries_folder(),
        "the folder is on the desk"
    );
    assert_eq!(room.worker(28).badge(), None, "nobody listens");
    assert!(room.at(21, Place::Lounge) && room.worker(21).facing == lead);
    room.expect(28, Place::Lounge, 20.0);

    // A message after the hand-in is its own visit, to the lead and not to its desk.
    room.event(28, hand_in(Some(21)));
    room.event(28, peer(21));
    assert_eq!(room.worker(28).errands.len(), 2);
    room.expect(28, Place::Agent, 20.0);
    assert!(beside_desk(room.worker(28)));
    room.run(3.0);
    room.expect(28, Place::Agent, 20.0);
    assert!(beside(room.worker(28), room.worker(21)));
    room.expect(28, Place::Lounge, 20.0);

    // Nobody to bring it to: no lead, the lead itself, and a lead that is gone.
    room.event(28, hand_in(None));
    room.event(21, hand_in(Some(21)));
    assert!(room.worker(28).errands.is_empty() && room.worker(21).errands.is_empty());
    room.event(28, hand_in(Some(21)));
    room.fire(21);
    room.frame();
    assert!(room.worker(28).errands.is_empty() && !room.worker(28).carries_folder());
}

#[test]
fn a_folder_waits_for_a_meeting() {
    let mut room = Room::full();
    room.event(28, hand_in(Some(21)));
    room.run(0.5);
    assert!(room.worker(28).carries_folder());
    room.sim.gather(Gathering::Meeting);
    room.expect(28, Place::CoffeeTable, 20.0);
    assert!(!room.worker(28).carries_folder());
    room.expect(28, Place::Agent, 40.0);
    room.frame();
    assert!(!room.worker(28).carries_folder());
}

#[test]
fn a_text_makes_a_popup_for_seven_seconds() {
    let mut room = Room::with_one();
    room.hire(12, 8);
    room.edit(12).name = "Emma".into();
    room.run(8.0);
    room.event(11, peer(12));
    assert_eq!(room.worker(11).toast.text, "-> Emma: Text");
    assert_eq!(
        (room.worker(11).toast_alpha(), room.worker(12).toast_alpha()),
        (1.0, 0.0)
    );
    room.run(5.0);
    // A new one replaces it.
    room.event(11, reply(false));
    assert_eq!(room.worker(11).toast.text, "Text");
    room.run(6.0);
    assert_eq!(room.worker(11).toast_alpha(), 1.0);
    room.run(0.6);
    let alpha = room.worker(11).toast_alpha();
    assert!(alpha > 0.0 && alpha < 1.0);
    room.sim.hold_toast(Some(id(11)));
    room.run(5.0);
    assert_eq!(room.worker(11).toast_alpha(), alpha);
    room.sim.hold_toast(None);
    room.run(1.0);
    assert_eq!(room.worker(11).toast_alpha(), 0.0);

    // An agent with a boss is quiet, except when the user talks to it.
    room.edit(12).parent = Some(id(11));
    room.edit(12).reporting_to = Some(id(11));
    room.frame();
    room.event(12, reply(false));
    assert_eq!(room.worker(12).toast_alpha(), 0.0);
    room.event(12, reply(true));
    assert_eq!(room.worker(12).toast_alpha(), 1.0);
    room.sim.drop_toast(id(12));
    assert_eq!(room.worker(12).toast_alpha(), 0.0);
    // A temporary lead can speak as a boss while its normal boss is away.
    room.edit(12).reporting_to = None;
    room.frame();
    room.event(12, reply(false));
    assert_eq!(room.worker(12).toast_alpha(), 1.0);
}

#[test]
fn a_full_zone_lets_everybody_in_turn_by_turn() {
    let mut room = Room::full();
    let numbers = room.numbers();
    let mut printed = [false; DESKS];
    for number in &numbers {
        room.event(*number, files());
    }
    for _ in 0..frames(60.0) {
        room.frame();
        let users: Vec<usize> = (0..DESKS)
            .filter(|i| room.at(numbers[*i], Place::Printer))
            .collect();
        assert!(users.len() <= 2);
        for user in users {
            printed[user] = true;
        }
    }
    assert_eq!(printed, [true; DESKS]);
    let mut tiles: Vec<Tile> = numbers
        .iter()
        .map(|number| room.worker(*number).tile)
        .collect();
    tiles.sort_by_key(|tile| (tile.x, tile.y));
    tiles.dedup();
    assert_eq!(tiles.len(), DESKS);
    assert!(numbers.iter().all(|number| room.at(*number, Place::Lounge)));

    // Everybody waits for a job. All of them look at the rack, but never all at the same time.
    for agent in &mut room.agents {
        agent.background_active = 1;
    }
    let (mut looks, mut most) = ([0; DESKS], 0);
    for _ in 0..frames(120.0) {
        let before: Vec<usize> = numbers
            .iter()
            .map(|number| room.worker(*number).errands.len())
            .collect();
        room.frame();
        let mut out = 0;
        for (i, number) in numbers.iter().enumerate() {
            let worker = room.worker(*number);
            looks[i] += u32::from(before[i] == 0 && !worker.errands.is_empty());
            out += u32::from(worker.place == Place::ServerRack);
        }
        most = most.max(out);
    }
    assert!(
        looks.iter().all(|looks| *looks >= 3) && most <= 2,
        "{looks:?} {most}"
    );
    for agent in &mut room.agents {
        agent.background_active = 0;
    }
    room.run(15.0);

    // Everybody talks to the same worker, more than there are tiles beside it at a time.
    for number in &numbers[1..] {
        room.event(*number, peer(numbers[0]));
    }
    room.run(60.0);
    for number in &numbers {
        assert!(room.at(*number, Place::Lounge) && room.worker(*number).errands.is_empty());
    }
}

#[test]
fn meetings_and_breaks_are_at_the_coffee_table() {
    let mut room = Room::full();
    let numbers = room.numbers();
    // A break is for idle workers, also for one that still sits at its desk.
    room.turn(numbers[0], true);
    room.expect(numbers[0], Place::Desk, 20.0);
    room.event(numbers[1], work());
    room.expect(numbers[1], Place::Desk, 15.0);
    room.sim.gather(Gathering::Break);
    room.run(12.0);
    assert!(room.at(numbers[0], Place::Desk));
    let mut spots: Vec<_> = numbers[1..]
        .iter()
        .map(|number| {
            assert!(room.at(*number, Place::CoffeeTable));
            room.worker(*number).errands[0].spot.unwrap()
        })
        .collect();
    spots.sort_unstable();
    spots.dedup();
    assert_eq!(spots.len(), DESKS - 1);
    // Work ends the break of one worker. The others go back to the lounge after it.
    room.turn(numbers[2], true);
    room.expect(numbers[2], Place::Desk, 15.0);
    room.run(40.0);
    assert!(
        numbers[3..]
            .iter()
            .all(|number| room.at(*number, Place::Lounge))
    );

    // A meeting is for everybody. An interrupted errand goes on after it.
    room.event(numbers[3], todo());
    room.frame();
    room.sim.gather(Gathering::Meeting);
    let mut came = [false; DESKS];
    for _ in 0..frames(12.0) {
        room.frame();
        for (i, number) in numbers.iter().enumerate() {
            came[i] |= room.at(*number, Place::CoffeeTable);
        }
    }
    assert_eq!(came, [true; DESKS]);
    assert_eq!(room.worker(numbers[0]).badge(), Some(Badge::Speech));
    room.expect(numbers[3], Place::Whiteboard, 25.0);
    // The ones with a turn stay until it ends, but not for all time.
    assert!(room.at(numbers[0], Place::CoffeeTable) && room.at(numbers[2], Place::CoffeeTable));
    room.turn(numbers[0], false);
    room.expect(numbers[0], Place::Lounge, 25.0);
    assert!(room.at(numbers[2], Place::CoffeeTable));
    room.expect(numbers[2], Place::Desk, 120.0);
}

#[test]
fn fired_employees_leave_with_the_elevator() {
    let mut room = Room::full();
    // The desk is free at once, and a new agent does not stop the old one.
    room.fire(25);
    assert!(room.sim.worker(id(25)).is_none());
    room.hire(35, 5);
    room.turn(35, true);
    room.expect_exit(25, 5);
    room.expect(35, Place::Desk, 20.0);
    // Work on the way in waits until the box is unpacked.
    room.fire(24);
    room.hire(34, 4);
    room.turn(34, true);
    room.event(34, todo());
    room.expect_entry(34, 4);
    room.expect(34, Place::Whiteboard, 15.0);
    room.expect(34, Place::Desk, 15.0);
    // An employee that is fired on the way in turns around with its box.
    room.fire(34);
    room.hire(44, 4);
    room.run(1.0);
    room.fire(44);
    assert_eq!(room.leaver(44).unwrap().stage, LeaverStage::ToElevator);
    room.run(10.0);
    assert!(room.leaver(44).is_none());
    room.hire(54, 4);
    // It also leaves from its chair, and a new agent can have its desk in the same moment.
    room.fire(35);
    room.hire(45, 5);
    room.expect_exit(35, 5);
    assert_eq!(room.worker(45).info.desk.get(), 5);
    // More employees than places: everybody who still has a place leaves.
    for round in 0..3 {
        for desk in 2..=8 {
            let old = room
                .agents
                .iter()
                .find(|agent| agent.desk.get() == desk)
                .unwrap()
                .id;
            room.fire(old.get());
            room.hire(100 + 10 * round + u32::from(desk), desk);
        }
        room.run(1.0);
    }
    room.run(30.0);
    assert!(room.sim.leavers().is_empty() && room.agents.len() == DESKS);
    room.run(3.0);
    assert!(!room.sim.elevator.is_moving());
}

#[test]
fn the_point_test_finds_the_image_of_a_worker() {
    let mut room = Room::with_one();
    room.turn(11, true);
    room.expect(11, Place::Desk, 20.0);
    let area = room.worker(11).area();
    let found = room.sim.worker_at(area.x as f32 + 1.0, area.y as f32 + 1.0);
    assert_eq!(found.unwrap().info.id, id(11));
    // Also above its tile when it sits.
    assert!(area.y < room.worker(11).tile.y * TILE);
    assert!(room.sim.worker_at(1.0, 1.0).is_none());
}

#[test]
fn the_first_agents_are_already_in_the_room() {
    let mut room = Room::full();
    room.frame();
    for worker in room.sim.workers() {
        assert!(!worker.carrying_box && worker.arrived && worker.place == Place::Lounge);
    }
    assert!(!room.sim.elevator.is_moving());
}

#[test]
fn a_sleeping_employee_lies_on_the_sofa_and_wakes_for_work() {
    let mut room = Room::full();
    room.run(1.0);
    let seats = room.sim.map().spots(Zone::Sofa).len();
    for number in 21..=27 {
        room.edit(number).process = ProcessState::Sleeping;
    }
    room.run(15.0);
    // There are six seats. The next one stays at its place in the lounge.
    for number in 21..=26 {
        assert!(room.at(number, Place::Sofa) && room.worker(number).is_on_sofa());
    }
    assert!(seats == 6 && room.at(27, Place::Lounge));
    // The sofa at the coffee table is used first, and then the one that shows its back.
    let on = |facing| {
        let workers = (21..=26).map(|number| room.worker(number));
        let mut seats: Vec<i32> = workers
            .filter(|worker| worker.facing == facing)
            .map(|worker| worker.tile.x)
            .collect();
        seats.sort_unstable();
        seats
    };
    assert_eq!(on(Facing::Down), [24, 25, 26]);
    assert_eq!(on(Facing::Up), [21, 22, 23]);
    for number in 21..=27 {
        assert_eq!(room.worker(number).badge(), Some(Badge::Sleep));
    }

    // Work removes the badge at once. The free seat goes to the next one that sleeps.
    room.edit(21).process = ProcessState::Starting;
    room.turn(21, true);
    room.frame();
    assert_eq!(room.worker(21).badge(), Some(Badge::Speech));
    assert!(!room.worker(21).is_on_sofa());
    room.run(20.0);
    assert!(room.at(27, Place::Sofa) && room.at(21, Place::Desk));
    // A process that starts without a turn does not sleep.
    room.edit(22).process = ProcessState::Running;
    room.frame();
    assert_eq!(room.worker(22).badge(), None);
    room.expect(22, Place::Lounge, 10.0);

    // An employee that is asleep when the office opens is on the sofa from the start.
    let mut late = agent(1, 3);
    late.process = ProcessState::Sleeping;
    let room = Room::new(vec![late]);
    assert!(room.worker(1).is_on_sofa() && !room.sim.is_moving());
}

/// On all floors, a full room sleeps, has a break, and works. Nobody shares a tile.
#[test]
fn nobody_shares_a_place_on_any_floor() {
    for number in 1..=5 {
        let mut room = Room::full();
        room.sim = Sim::new(RoomMap::office(floor(number), &[]));
        room.run(1.0);
        let alone = |room: &Room| {
            // Somebody can stand before a sofa where another one sleeps.
            let areas = room.sim.workers().map(Worker::area);
            let mut areas: Vec<_> = areas.map(|area| (area.x, area.y)).collect();
            areas.sort_unstable();
            areas.dedup();
            assert!(room.sim.workers().all(|worker| worker.arrived));
            assert_eq!(areas.len(), DESKS, "floor {number}");
        };
        for agent in 21..=24 {
            room.edit(agent).process = ProcessState::Sleeping;
        }
        room.run(20.0);
        alone(&room);
        room.sim.gather(Gathering::Break);
        room.run(14.0);
        alone(&room);
        for agent in 21..=28 {
            room.edit(agent).process = ProcessState::Running;
            room.turn(agent, true);
        }
        room.run(45.0);
        alone(&room);
        assert!((21..=28).all(|agent| room.at(agent, Place::Desk)));
    }
}

#[test]
fn the_first_matching_badge_wins() {
    let mut sleeper = agent(1, 1);
    sleeper.process = ProcessState::Sleeping;
    let mut room = Room::new(vec![sleeper, agent(2, 2)]);
    room.frame();
    let badge = |room: &Room| room.worker(1).badge();
    assert_eq!(badge(&room), Some(Badge::Sleep));
    room.edit(1).background_active = 1;
    room.frame();
    assert_eq!(badge(&room), Some(Badge::Hourglass));
    room.edit(1).process = ProcessState::Running;
    room.turn(1, true);
    room.frame();
    assert_eq!(badge(&room), Some(Badge::Speech));
    room.event(1, reply(true));
    assert_eq!(badge(&room), None);
    room.edit(1).process = ProcessState::Failed;
    room.frame();
    assert_eq!(badge(&room), Some(Badge::Error));
    room.edit(1).waiting = true;
    room.frame();
    assert_eq!(badge(&room), Some(Badge::Question));
    room.edit(1).away = Some(Away {
        reason: AwayReason::Exited,
        detail: None,
        until: None,
        substitute: None,
    });
    room.frame();
    assert_eq!(badge(&room), None);
}

#[test]
fn an_away_agent_has_an_empty_desk() {
    let mut room = Room::with_one();
    room.edit(11).away = Some(Away {
        reason: AwayReason::UsageLimit,
        detail: None,
        until: None,
        substitute: None,
    });
    room.frame();
    let worker = room.worker(11);
    assert!(worker.is_away() && !worker.is_seated());
    assert_eq!(
        worker.tile,
        spot_tile(room.sim.map().seat(worker.info.desk))
    );
    let area = worker.area();
    assert!(
        room.sim
            .worker_at(area.x as f32 + 1.0, area.y as f32 + 1.0)
            .is_none()
    );
    // Its notice is a popup, but its tools move nobody.
    room.event(
        11,
        Activity::Away {
            text: "usage limit".into(),
            substitute: None,
        },
    );
    room.event(11, todo());
    assert_eq!(room.worker(11).toast.text, "usage limit");
    assert!(room.worker(11).errands.is_empty());
    // It comes back at its desk and goes to the lounge.
    room.edit(11).away = None;
    room.frame();
    room.event(11, Activity::Returned { substitute: None });
    assert_eq!(room.worker(11).toast.text, "Returned");
    room.expect(11, Place::Lounge, 15.0);
    // A fired away agent has no employee to leave.
    room.edit(11).away = Some(Away {
        reason: AwayReason::Exited,
        detail: None,
        until: None,
        substitute: None,
    });
    room.frame();
    room.fire(11);
    assert!(room.sim.leavers().is_empty());
}

#[test]
fn a_ticket_tool_leads_to_the_first_bay() {
    let mut room = Room::full();
    let machines: Vec<_> = office_machines::builtin::machines()
        .iter()
        .map(OfficeMachine::view)
        .collect();
    room.sim
        .set_map(RoomMap::office(floor(FRONT_DESK), &machines));
    let tickets = Activity::Machine {
        machine: office_machines::builtin::id::TICKETS.parse().unwrap(),
        tool: office_machines::builtin::TICKET_LIST.into(),
    };
    room.event(21, tickets);
    room.expect(21, Place::Machine(Bay::TICKETS), 20.0);
    assert_eq!(room.worker(21).tile.y, 13);
    // The plan of the ticket is on the whiteboard.
    let tickets = office_machines::builtin::machines()
        .into_iter()
        .find(|machine| machine.id().as_str() == office_machines::builtin::id::TICKETS)
        .unwrap();
    let plan = tickets.activity(office_machines::builtin::TICKET_PLAN);
    assert!(matches!(plan, Some(Activity::Todo { .. })), "{plan:?}");
}

#[test]
fn an_agent_reads_its_ticket_at_the_machine() {
    let mut room = Room::full();
    let ticket = Activity::ReadTicket {
        ticket: office_core::ids::TicketId::new(13).unwrap(),
    };
    room.event(21, ticket.clone());
    assert!(room.worker(21).errands.is_empty(), "there is no machine");
    let machines: Vec<_> = office_machines::builtin::machines()
        .iter()
        .map(OfficeMachine::view)
        .collect();
    room.sim
        .set_map(RoomMap::office(floor(FRONT_DESK), &machines));
    room.event(21, ticket);
    room.event(21, todo());
    room.frame();
    assert_eq!(room.worker(21).toast.left, 0.0, "it says it at the machine");
    room.expect(21, Place::Machine(Bay::TICKETS), 20.0);
    assert_eq!(room.worker(21).toast.text, "Reading ticket #13");
    assert_eq!(room.worker(21).facing, Facing::Down);
    room.expect(21, Place::Whiteboard, 20.0);
    assert_eq!(room.worker(21).toast.left, 0.0);
}

#[test]
fn an_agent_brings_its_letters_to_the_mailbox() {
    let mut room = Room::full();
    let mail = |number: u32| MailId::new(number).unwrap();
    let send = |number: u32| Activity::SendMail {
        mail: mail(number),
        subject: "Which format?".into(),
    };
    room.event(21, send(1));
    assert!(room.worker(21).errands.is_empty(), "there is no mailbox");
    assert_eq!(room.sim.carried_letters().count(), 0);
    let machines: Vec<_> = office_machines::builtin::machines()
        .iter()
        .map(OfficeMachine::view)
        .collect();
    room.sim
        .set_map(RoomMap::office(floor(FRONT_DESK), &machines));
    // Two mails and another message in the first one are one visit.
    for number in [1, 2, 1] {
        room.event(21, send(number));
    }
    room.event(22, send(3));
    room.frame();
    assert!(room.worker(21).carries_letter());
    assert_eq!(room.worker(21).errands.len(), 1);
    let mut carried: Vec<_> = room.sim.carried_letters().collect();
    carried.sort_unstable();
    assert_eq!(carried, [mail(1), mail(2), mail(3)]);
    assert!(room.sim.take_letters().is_empty());

    let place = Place::Machine(Bay::MAIL);
    room.expect(21, place, 20.0);
    let mut brought = Vec::new();
    for _ in 0..frames(20.0) {
        brought.extend(room.sim.take_letters());
        room.frame();
    }
    brought.sort_unstable();
    assert_eq!(brought, [mail(1), mail(2), mail(3)]);
    assert!(!room.worker(21).carries_letter() && !room.worker(22).carries_letter());
    assert_eq!(room.sim.carried_letters().count(), 0);

    // A fired agent does not bring its letter. The mail is in the box at once.
    room.event(21, send(4));
    room.frame();
    assert_eq!(room.sim.carried_letters().count(), 1);
    room.fire(21);
    assert_eq!(room.sim.carried_letters().count(), 0);
}

#[test]
fn a_tool_of_an_external_machine_leads_to_its_bay() {
    let mut room = Room::full();
    let machines = [machine("radar", bay(3)), machine("tests", bay(6))];
    room.sim
        .set_map(RoomMap::office(floor(FRONT_DESK), &machines));
    let call = |name: &str| Activity::Machine {
        machine: name.parse().unwrap(),
        tool: "run".into(),
    };
    let bay = |room: &Room, name: &str| room.sim.map().bay_of(&name.parse().unwrap()).unwrap();
    let (radar, tests) = (bay(&room, "radar"), bay(&room, "tests"));
    room.event(21, call("radar"));
    room.event(22, call("radar"));
    room.event(23, call("radar"));
    room.event(24, call("tests"));
    room.event(25, call("missing"));
    assert!(room.worker(25).errands.is_empty());
    room.expect(21, Place::Machine(radar), 20.0);
    room.expect(22, Place::Machine(radar), 5.0);
    assert_eq!(room.worker(21).facing, Facing::Down);
    assert!(room.worker(21).tile.y == 13 && [1, 2].contains(&room.worker(21).tile.x));
    assert_ne!(room.worker(21).tile, room.worker(22).tile);
    room.expect(23, Place::Machine(radar), 10.0);
    room.expect(24, Place::Lounge, 20.0);
    room.event(24, call("tests"));
    room.expect(24, Place::Machine(tests), 20.0);
    // The machine goes away during the visit.
    room.sim
        .set_map(RoomMap::office(floor(FRONT_DESK), &machines[..1]));
    room.frame();
    assert!(room.worker(24).errands.is_empty());
    room.expect(24, Place::Lounge, 20.0);
}

#[test]
fn two_floors_with_equal_ids_do_not_mix() {
    let mut first = Room::new(vec![agent(1, 1), agent(2, 2)]);
    let mut second = Room::new(vec![agent(1, 1), agent(2, 2)]);
    first.edit(1).name = "Ada".into();
    second.edit(1).name = "Bob".into();
    first.event(1, reply(true));
    second.turn(1, true);
    second.event(1, work());
    first.fire(2);
    for _ in 0..frames(10.0) {
        first.frame();
        second.frame();
    }
    assert_eq!(
        (
            first.worker(1).info.name.as_str(),
            second.worker(1).info.name.as_str()
        ),
        ("Ada", "Bob")
    );
    assert!(first.at(1, Place::Lounge) && second.at(1, Place::Desk));
    assert_eq!(second.worker(1).toast.text, "");
    assert!(first.sim.worker(id(2)).is_none() && second.at(2, Place::Lounge));
}

#[test]
fn the_same_calls_have_the_same_result() {
    let play = || {
        let mut room = Room::full();
        for number in room.numbers() {
            room.event(number, todo());
            room.event(number, peer(21));
        }
        room.run(20.0);
        let areas: Vec<Area> = room.sim.workers().map(Worker::area).collect();
        areas
    };
    assert_eq!(play(), play());
}

#[test]
fn desks_have_their_index() {
    let map = RoomMap::office(floor(FRONT_DESK), &[]);
    for (index, seat) in map.spots(Zone::Desks).iter().enumerate() {
        let desk = agent(1, index as u8 + 1).desk;
        assert_eq!((desk_index(desk), map.seat(desk)), (index, *seat));
    }
}
