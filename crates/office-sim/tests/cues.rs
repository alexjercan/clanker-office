//! Which sound each event of the windows and the room makes.

mod common;

use common::{agent, floor, id};
use office_core::agent::{Away, AwayReason, ProcessState, TurnState};
use office_core::event::{Activity, AgentEvent};
use office_core::ids::TodoId;
use office_core::machine::Bay;
use office_core::machine::Facing;
use office_sim::cues::{Cue, OpenWindows, Pointer, RoomCues, WindowCues};
use office_sim::map::{Area, PropKind, RoomMap, Tile};
use office_sim::sim::{Errand, Leaver, LeaverStage, Place, Sim, Visit, Worker};

const FRAME: f32 = 0.05;
const TICK: i64 = 300;
const TYPE_PAUSE: f32 = 20.0;

#[test]
fn one_sound_of_the_windows_in_a_frame() {
    let none = OpenWindows::default();
    let open = |windows: &[(u32, Option<u8>)]| OpenWindows {
        windows: windows.to_vec(),
        ..OpenWindows::default()
    };
    let desk = open(&[(1, Some(2))]);
    let (first, second) = (Area::new(0, 0, 10, 10), Area::new(20, 0, 10, 10));
    let mut cues = WindowCues::default();
    let mut x = 0.0;
    let at = |x: f32, pressed: bool| Pointer { x, y: 0.0, pressed };
    assert_eq!(cues.finish(desk.clone(), at(x, false)), None); // Open before the start.
    assert_eq!(cues.finish(none.clone(), at(x, false)), Some(Cue::UiClose));
    assert_eq!(cues.finish(none.clone(), at(x, true)), None); // A click on nothing.

    // Hover: once for each control, and only if the mouse moved.
    cues.point(first);
    assert_eq!(cues.finish(none.clone(), at(x, false)), None);
    assert_eq!(cues.finish(none.clone(), at(x, false)), None);
    for (control, cue) in [
        (first, Some(Cue::UiHover)),
        (first, None),
        (second, Some(Cue::UiHover)),
    ] {
        x += 1.0;
        cues.point(control);
        assert_eq!(cues.finish(none.clone(), at(x, false)), cue);
    }
    cues.point(second);
    assert_eq!(cues.finish(none.clone(), at(x, true)), Some(Cue::UiClick));

    // The most important one.
    cues.point(second);
    assert_eq!(cues.finish(desk.clone(), at(x, true)), Some(Cue::UiOpen));
    for (open, cue) in [
        // The same window shows another computer, and then the page behind it.
        (open(&[(1, Some(3))]), Cue::UiOpen),
        (open(&[(1, None)]), Cue::UiClose),
        (open(&[(1, None), (2, None)]), Cue::UiOpen),
        (open(&[(2, None)]), Cue::UiClose),
        (
            OpenWindows {
                clock: true,
                ..open(&[(3, None)])
            },
            Cue::ClockTick,
        ),
        (
            OpenWindows {
                directory: true,
                ..OpenWindows::default()
            },
            Cue::DoorOpen,
        ),
        (
            OpenWindows {
                over_all: true,
                ..OpenWindows::default()
            },
            Cue::UiOpen,
        ),
        (none.clone(), Cue::UiClose),
    ] {
        assert_eq!(cues.finish(open, at(x, true)), Some(cue));
    }
    cues.point(second);
    cues.send();
    assert_eq!(cues.finish(none.clone(), at(x, true)), Some(Cue::UiSend));
    assert_eq!(cues.finish(none.clone(), at(x, false)), None);

    // An error sounds when it appears, not while it stays.
    cues.send();
    cues.error("Bad");
    cues.error("");
    assert_eq!(cues.finish(none.clone(), at(x, true)), Some(Cue::UiError));
    for (text, cue) in [
        ("Bad", None),
        ("Worse", Some(Cue::UiError)),
        ("", None),
        ("Worse", Some(Cue::UiError)),
    ] {
        cues.error(text);
        assert_eq!(cues.finish(none.clone(), at(x, false)), cue);
    }
}

struct Room {
    sim: Sim,
    cues: RoomCues,
    now: i64,
}

impl Room {
    fn new() -> Self {
        Self {
            sim: Sim::new(RoomMap::office(floor(1), &[])),
            cues: RoomCues::default(),
            now: 1000 * TICK,
        }
    }

    fn put(&mut self, worker: Worker) {
        let desk = usize::from(worker.info.desk.get()) - 1;
        self.sim.scene_mut().0[desk] = Some(worker);
    }

    fn edit(&mut self, desk: usize) -> &mut Worker {
        self.sim.scene_mut().0[desk - 1].as_mut().unwrap()
    }

    /// Exactly these sounds, and the same state again is no event.
    #[track_caller]
    fn expect(&mut self, cues: &[Cue]) {
        assert_eq!(self.cues.update(&self.sim, FRAME, self.now), cues);
        assert_eq!(self.cues.update(&self.sim, FRAME, self.now), []);
    }
}

fn worker(number: u32, desk: u8, place: Place) -> Worker {
    let mut worker = Worker::standing(agent(number, desk), Tile::new(10, 11), Facing::Down, place);
    worker.arrived = true;
    worker
}

#[test]
fn the_room_makes_a_sound_for_each_change() {
    let mut room = Room::new();
    let mut start = worker(5, 2, Place::Whiteboard);
    start.info.waiting = true;
    start.info.process = ProcessState::Failed;
    start.info.background_active = 1;
    start.toast.left = 3.0;
    room.put(start);
    room.expect(&[]); // It was there before the start.
    room.put(worker(5, 2, Place::Lounge));
    room.expect(&[Cue::AlertJobDone]);

    room.edit(2).info.waiting = true;
    room.expect(&[Cue::AlertQuestion]);
    room.edit(2).info.waiting = false;
    room.expect(&[]);
    room.edit(2).info.process = ProcessState::Failed;
    room.expect(&[Cue::AlertError]);
    room.edit(2).info.process = ProcessState::Running;
    room.edit(2).info.background_active = 2;
    room.expect(&[Cue::AlertHourglass]);
    room.edit(2).info.background_active = 1;
    room.expect(&[Cue::AlertJobDone]);
    room.edit(2).info.background_active = 0;
    room.expect(&[Cue::AlertJobDone]);

    // Sleep is silent. The end of it is not.
    room.edit(2).info.process = ProcessState::Sleeping;
    room.expect(&[]);
    room.edit(2).info.process = ProcessState::Starting;
    room.expect(&[Cue::AgentWake]);
    room.edit(2).info.process = ProcessState::Running;
    room.expect(&[]);

    for (left, cues) in [
        (7.0, &[Cue::SpeechPop] as &[Cue]),
        (4.0, &[]),
        (7.0, &[Cue::SpeechPop]), // The next text.
        (0.0, &[]),
    ] {
        room.edit(2).toast.left = left;
        room.expect(cues);
    }
    let bay = Bay::try_from(3).unwrap();
    for (place, cues) in [
        (Place::Whiteboard, &[Cue::WhiteboardWrite] as &[Cue]),
        (Place::Printer, &[Cue::PrinterPrint]),
        (Place::ServerRack, &[Cue::ServerBeep]),
        (Place::Machine(bay), &[Cue::ServerBeep]),
        (Place::Machine(Bay::MAIL), &[]), // The letter makes the sound.
        (Place::CoffeeTable, &[]),
        (Place::Agent, &[]),
    ] {
        room.edit(2).place = place;
        room.edit(2).arrived = false;
        room.expect(&[]); // On the way.
        room.edit(2).arrived = true;
        room.expect(cues);
    }
    room.edit(2).arrived = false;
    room.expect(&[]);
    // Only a look at a running job.
    let check = Errand::new(Place::ServerRack, Visit::Check, 1.0);
    room.edit(2).errands = vec![check];
    room.edit(2).place = Place::ServerRack;
    room.edit(2).arrived = true;
    room.expect(&[]);
    room.edit(2).errands.clear();
    room.edit(2).place = Place::Lounge;
    room.expect(&[]);

    room.now += TICK - 1;
    room.expect(&[]);
    room.now += 1;
    room.expect(&[Cue::ClockTick]);
}

#[test]
fn typing_is_rare() {
    let mut room = Room::new();
    room.put(worker(5, 2, Place::Lounge));
    room.expect(&[]);
    room.edit(2).place = Place::Desk;
    room.edit(2).info.turn = TurnState::Active;
    room.expect(&[Cue::DeskType]);
    let mut typed = 0;
    for _ in 0..(3.5 * TYPE_PAUSE / FRAME) as u32 {
        // Also if somebody starts again.
        let arrived = room.edit(2).arrived;
        room.edit(2).arrived = !arrived;
        for cue in room.cues.update(&room.sim, FRAME, room.now) {
            assert_eq!(cue, Cue::DeskType);
            typed += 1;
        }
    }
    assert_eq!(typed, 3);
}

#[test]
fn the_team_makes_a_sound() {
    let mut room = Room::new();
    room.expect(&[]);
    let mut new = worker(8, 4, Place::Desk);
    new.arrived = false;
    new.carrying_box = true;
    room.put(new);
    room.expect(&[Cue::AgentHire]);
    room.edit(4).unpack_left = 0.8;
    room.expect(&[Cue::AgentUnpack]);
    room.edit(4).unpack_left = 0.0;
    room.edit(4).carrying_box = false;
    room.expect(&[]);
    room.edit(4).info.background_active = 1;
    room.expect(&[Cue::AlertHourglass]);

    let (workers, leavers) = room.sim.scene_mut();
    leavers.push(Leaver {
        worker: workers[3].take().unwrap(),
        stage: LeaverStage::ToDesk,
        pack_left: 0.0,
        age: 0.0,
    });
    room.expect(&[Cue::AgentFire]); // Its job ends too, but that is not a result.
    room.sim.scene_mut().1[0].stage = LeaverStage::ToElevator;
    room.expect(&[]);
    room.sim.elevator.call();
    room.expect(&[Cue::ElevatorChime]);
    room.sim.scene_mut().1.clear();
    room.expect(&[]);

    // Another office has other employees, and they are there already.
    let mut other = Room::new();
    let mut failed = worker(1, 1, Place::Lounge);
    failed.info.process = ProcessState::Failed;
    other.put(failed);
    other.expect(&[]);
}

#[test]
fn each_approval_makes_the_stamp_sound() {
    let mut room = Room::new();
    let approve = |room: &mut Room| {
        room.sim.event(&AgentEvent {
            agent: id(5),
            activity: Activity::ApproveWork {
                todo: TodoId::new(3).unwrap(),
            },
        });
    };
    approve(&mut room);
    room.expect(&[]); // It was before the first frame.
    approve(&mut room);
    room.expect(&[Cue::WorkStamp]); // The agent of the to-do is not in the room.
    approve(&mut room);
    approve(&mut room);
    room.expect(&[Cue::WorkStamp]); // Two in one frame are one sound.

    let mut away = worker(5, 2, Place::Desk);
    away.info.away = Some(Away {
        reason: AwayReason::UsageLimit,
        detail: None,
        until: None,
        substitute: None,
    });
    room.put(away);
    room.expect(&[Cue::AgentHire]);
    approve(&mut room);
    room.expect(&[Cue::WorkStamp]);
}

#[test]
fn a_dart_sounds_when_it_hits() {
    let mut room = Room::new();
    room.expect(&[]);
    let mut props = room.sim.map().props().iter();
    let board = props.find(|prop| prop.kind == PropKind::Dartboard);
    let board = board.unwrap().clone();
    room.sim.decor.click(&board, 0);
    room.expect(&[]);
    room.sim.decor.update(1.0);
    room.expect(&[Cue::DartHit]);
}

#[test]
fn each_cue_has_its_own_file() {
    let files: std::collections::HashSet<_> = Cue::ALL.iter().map(|cue| cue.file()).collect();
    assert_eq!(files.len(), Cue::ALL.len());
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/office/sfx");
    for cue in Cue::ALL {
        assert!(
            folder.join(cue.file()).with_extension("wav").is_file(),
            "{cue:?}"
        );
        assert!(cue.cooldown_ms() >= 80);
    }
}
