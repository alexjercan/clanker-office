//! The scenes of the printer: the store of all files. Its window is new in version 2.

use std::fs;

use office_core::api::{Command, FileChange, FloorApi};
use office_core::ids::{FileId, TicketId};
use office_core::ticket::{AttachmentData, NewAttachment, TicketSource};

use crate::common::wav;
use crate::computer::themes;
use crate::scenes::{Scene, Stage, Stand, Step, lounge, scene, seat};
use crate::tickets::{
    ADA, BOB, CARD, CLEO, FOOTER, MINUTE, NOON, TEAM, WINDOW_SIZE, app_window, bytes, cards, page,
};

const PRINTER: (f32, f32) = (704.0, 80.0);
/// The 25 December.
const DAY: i64 = 358;
pub const FILE: &str = "File";
const REPORT: &str = "test-report.md";
const LOG: &str = "build.log";
const COVERAGE: &str = "coverage.html";
const SHOT: &str = "browser-14.png";
const REPORT_TEXT: &str = "# Test report\n\nThe build passed on **both** systems.\n\n\
                           - Linux: 55 tests\n- Windows: 2 builds\n\n\
                           ```c\nint main(void) { return 0; }\n```\n";

impl Stage {
    /// The day and the minutes after 12 o'clock in each theme.
    pub fn date(&mut self, minutes: [i64; 3]) {
        self.day = DAY;
        self.hour = 12;
        self.minute = self.by_theme(minutes);
    }

    /// An agent presents a file. Minutes from noon.
    fn present(&self, agent: u32, minutes: i64, name: &str, content: &[u8]) -> FileId {
        let path = self.files.as_ref().unwrap().path().join(name);
        fs::write(&path, content).unwrap();
        self.floor.present(agent, &path, NOON + minutes * MINUTE)
    }

    pub fn open_printer(&mut self) {
        self.open_prop(PRINTER);
    }
}

/// Files of the agents, the user and the browser.
fn files(stage: &mut Stage) {
    stage.install_tickets();
    stage.present(
        CLEO,
        -230,
        COVERAGE,
        b"<h1>Coverage</h1>\n<p>91 percent</p>\n",
    );
    let long: String = (0..60_000)
        .map(|i| format!("{i:06} a line of a long file\n"))
        .collect();
    stage.present(BOB, -95, LOG, long.as_bytes());
    let kept = stage.present(ADA, -64, "release-notes.txt", b"Version 2\n");
    let keep = Command::File(FileChange::Keep {
        file: kept,
        kept: true,
    });
    stage.floor.execute(keep).unwrap();
    let attach = vec![
        bytes("before.png", app_window()),
        bytes(
            "notes.md",
            b"# Notes\n\nThe size is in the settings.\n".to_vec(),
        ),
    ];
    stage.ticket(-40, WINDOW_SIZE, "", attach, TicketSource::user());
    stage.present(ADA, -12, REPORT, REPORT_TEXT.as_bytes());
    let source = page("Pricing", "pricing", "#plans");
    stage.ticket(4, CARD, "", vec![bytes(SHOT, cards())], source);
}

pub fn used(stage: &mut Stage) {
    files(stage);
    stage.open_printer();
}

fn dangling(stage: &mut Stage) {
    used(stage);
    stage.choose(FILE, REPORT);
}

fn selected(stage: &mut Stage) {
    dangling(stage);
    stage.mark((491.0, 284.0), (601.0, 325.0));
}

fn kept(stage: &mut Stage) {
    dangling(stage);
    stage.press("Keep");
}

fn delete(stage: &mut Stage) {
    dangling(stage);
    stage.press("Delete...");
}

fn copied(stage: &mut Stage) {
    dangling(stage);
    stage.press("Copy path");
}

fn long_text(stage: &mut Stage) {
    used(stage);
    stage.choose(FILE, LOG);
}

const CHART: &str = "build-times.png";

/// A chart that is larger than each window, with thin lines to see the zoom.
fn chart() -> Vec<u8> {
    let (width, height) = (2400, 1350);
    let bars = [420, 610, 380, 890, 760, 1010, 540, 700];
    let picture = image::RgbImage::from_fn(width, height, |x, y| {
        let bar = bars.get((x / 270) as usize).copied().unwrap_or(0);
        let is_bar = (60..230).contains(&(x % 270)) && height - y < bar + 80;
        image::Rgb(match () {
            () if y > height - 80 => [44, 62, 80],
            () if is_bar && (x + y) % 24 < 4 => [250, 200, 90],
            () if is_bar => [235, 120, 60],
            () if y % 90 < 2 => [190, 200, 210],
            () => [245, 247, 250],
        })
    });
    let mut png = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut png, image::ImageFormat::Png).unwrap();
    png.into_inner()
}

pub fn image_page(stage: &mut Stage) {
    files(stage);
    stage.present(CLEO, 6, CHART, &chart());
    stage.open_printer();
}

fn image_fit(stage: &mut Stage) {
    image_page(stage);
    stage.press("View image");
}

fn image_zoom(stage: &mut Stage) {
    image_fit(stage);
    stage.press("1:1");
    stage.steps.push(Step::Point(480.0, 260.0));
    stage.steps.push(Step::Wheel(5.0));
}

/// It has fewer pixels than the window.
fn image_own_size(stage: &mut Stage) {
    used(stage);
    stage.press("View image");
}

fn image_small(stage: &mut Stage) {
    image_fit(stage);
    stage.steps.push(Step::Resize(640, 360));
}

fn no_preview(stage: &mut Stage) {
    files(stage);
    stage.present(BOB, 5, "demo.mp4", &[0; 5000]);
    stage.open_printer();
}

/// A test picture of FFmpeg with a clock. It is the newest file.
pub fn video_page(stage: &mut Stage) {
    files(stage);
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("video.mp4");
    let status = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-f", "lavfi", "-i"])
        .arg("testsrc2=s=1280x720:r=24:d=14")
        .args(["-c:v", "mpeg4"])
        .arg(&path)
        .status()
        .expect("ffmpeg of the ci shell");
    assert!(status.success());
    stage.present(CLEO, 6, "game-run.mp4", &fs::read(path).unwrap());
    stage.open_printer();
}

fn video_plays(stage: &mut Stage) {
    video_page(stage);
    stage.press("View video");
    stage.press("Time bar");
}

fn video_small(stage: &mut Stage) {
    video_plays(stage);
    stage.press("Loop");
    stage.press("Pause");
    stage.steps.push(Step::Resize(640, 360));
}

const LOOP: &str = "ambient-loop.wav";
const LOOP_SECONDS: f32 = 18.0;
const STAMP: &[u8] = include_bytes!("../../../../assets/office/sfx/work_stamp.wav");

/// A short sound of the user is the newest file. An agent made a longer one.
fn sounds(stage: &mut Stage) {
    files(stage);
    let volume = |time: f32| {
        let part = (time / LOOP_SECONDS * std::f32::consts::PI).sin();
        part * (0.55 + 0.25 * (time * 5.3).sin() + 0.2 * (time * 13.7).sin())
    };
    let bytes = wav(48_000, 2, LOOP_SECONDS, volume);
    stage.present(CLEO, 6, LOOP, &bytes);
    stage.present(ADA, 7, "work-stamp.wav", STAMP);
    stage.open_printer();
}

fn sound_plays(stage: &mut Stage) {
    sounds(stage);
    stage.choose(FILE, LOOP);
    stage.press("Play");
    stage.steps.push(Step::Play(7.3));
}

fn sound_small(stage: &mut Stage) {
    sound_plays(stage);
    stage.steps.push(Step::Resize(640, 360));
}

fn missing(stage: &mut Stage) {
    files(stage);
    let newest = stage.floor.view().printer.newest()[0].path.clone();
    fs::remove_file(newest).unwrap();
    stage.open_printer();
}

fn two_tickets(stage: &mut Stage) {
    files(stage);
    let file = stage.floor.view().printer.newest()[0].file.id;
    for title in [FOOTER, "Compare the cards of the start page"] {
        let attach = vec![NewAttachment {
            name: SHOT.into(),
            data: AttachmentData::Printer(file),
        }];
        stage.ticket(5, title, "", attach, TicketSource::user());
    }
    stage.open_printer();
}

/// The ticket goes. Its file stays for 24 hours.
fn ticket_gone(stage: &mut Stage) {
    files(stage);
    stage.floor.set_ticket_time(NOON + 5 * MINUTE);
    stage.floor.change_tickets(|list| {
        list.delete(TicketId::new(2).unwrap()).unwrap();
    });
    stage.open_printer();
}

fn many(stage: &mut Stage) {
    stage.install_tickets();
    for i in 0..30 {
        let name = format!("file-{i:02}.txt");
        stage.present(ADA, i - 30, &name, name.as_bytes());
    }
    stage.open_printer();
    stage.hover(FILE, "file-27.txt");
    stage.steps.push(Step::Wheel(-5.0));
}

fn empty(stage: &mut Stage) {
    stage.install_tickets();
    stage.open_printer();
}

fn error(stage: &mut Stage) {
    used(stage);
    stage.steps.push(Step::Drop(&["missing.txt"]));
}

fn small(stage: &mut Stage) {
    dangling(stage);
    stage.steps.push(Step::Resize(640, 360));
}

fn small_used(stage: &mut Stage) {
    two_tickets(stage);
    stage.steps.push(Step::Resize(640, 360));
}

fn hover_room(stage: &mut Stage) {
    files(stage);
    stage.pointer = Some(PRINTER);
}

const HOVER: &[Stand] = &[seat(ADA), lounge(BOB), lounge(CLEO)];

pub const PRINTER_SCENES: &[Scene] = themes! {
    "v2-printer-used", used, TEAM;
    "v2-printer-dangling", dangling, TEAM;
    "v2-select-file", selected, TEAM;
    "v2-printer-kept", kept, TEAM;
    "v2-printer-delete", delete, TEAM;
    "v2-printer-copied", copied, TEAM;
    "v2-printer-long-text", long_text, TEAM;
    "v2-printer-no-preview", no_preview, TEAM;
    "v2-printer-image", image_page, TEAM;
    "v2-printer-image-fit", image_fit, TEAM;
    "v2-printer-image-zoom", image_zoom, TEAM;
    "v2-printer-image-own-size", image_own_size, TEAM;
    "v2-printer-image-small", image_small, TEAM;
    "v2-printer-video", video_page, TEAM;
    "v2-printer-video-playing", video_plays, TEAM;
    "v2-printer-video-small", video_small, TEAM;
    "v2-printer-audio-stopped", sounds, TEAM;
    "v2-printer-audio-playing", sound_plays, TEAM;
    "v2-printer-audio-small", sound_small, TEAM;
    "v2-printer-missing", missing, TEAM;
    "v2-printer-two-tickets", two_tickets, TEAM;
    "v2-printer-ticket-gone", ticket_gone, TEAM;
    "v2-printer-many", many, TEAM;
    "v2-printer-empty", empty, TEAM;
    "v2-printer-error", error, TEAM;
    "v2-printer-small", small, TEAM;
    "v2-printer-small-used", small_used, TEAM;
    "v2-printer-hover", hover_room, HOVER;
};
