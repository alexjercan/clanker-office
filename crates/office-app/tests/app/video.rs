//! The videos in the window of the printer. The shell for the checks has FFmpeg.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;

use office_app::input::{Event, Key};
use office_app::ui::canvas::{Draw, Picture, Point};
use office_core::api::{Command as Change, FileChange, FloorApi};
use office_sim::map::PropKind;

use crate::desktop::{Desktop, PROJECT, floor};
use crate::printer::{Files, TO_PRINTER};

const NAME: &str = "demo.mp4";
const VIEW_VIDEO: &str = "View video";
const TIME_BAR: &str = "Time bar";

/// 20 seconds with 10 pictures in each second.
fn clip() -> &'static [u8] {
    static CLIP: OnceLock<Vec<u8>> = OnceLock::new();
    CLIP.get_or_init(|| {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(NAME);
        let status = Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-f", "lavfi", "-i"])
            .arg("testsrc2=s=320x240:r=10:d=20")
            .args(["-threads", "1", "-c:v", "mpeg4"])
            .arg(&path)
            .status()
            .expect("ffmpeg of the ci shell");
        assert!(status.success());
        fs::read(path).unwrap()
    })
}

fn videos() -> Files {
    let files = Files::new();
    files.present(1, "notes.txt", "Some notes", 1);
    files.present(1, NAME, clip(), 2);
    files
}

impl Desktop {
    /// The number of the picture of the video in the window.
    fn picture_number(&self) -> u64 {
        let mut commands = self.app.ui.canvas.commands.iter();
        let version = commands.find_map(|command| match command {
            Draw::Image {
                picture: Picture::Pixels(pixels),
                ..
            } => Some(pixels.version),
            _ => None,
        });
        version.expect("a picture")
    }

    /// A place on the bar, from 0 to 1.
    fn time_bar(&self, part: f32) -> Point {
        let area = self.control(TIME_BAR, "").unwrap();
        Point::new(area.x + part * area.width, area.center().y)
    }

    fn space(&mut self) {
        self.app.ui.input.push(Event::Text(' '));
        self.frame();
    }

    fn plays_on(&mut self) {
        let before = self.picture_number();
        self.until("the next pictures", |desktop| {
            desktop.picture_number() > before + 2
        });
    }

    fn stands_still(&mut self) {
        self.settle();
        let before = self.picture_number();
        self.wait(1.0);
        assert_eq!(self.picture_number(), before);
    }
}

fn playing(files: &Files) -> Desktop {
    let mut desktop = files.desktop();
    desktop.open_printer();
    desktop.press(VIEW_VIDEO, "");
    desktop
}

/// The decoders of the video of these files.
#[cfg(target_os = "linux")]
fn decoders(files: &Files) -> usize {
    let path = files.floor.view().printer.newest()[0].path.clone();
    let path = path.to_str().unwrap();
    let processes = fs::read_dir("/proc").unwrap().flatten();
    // A process can end while the test looks at it.
    let commands = processes.filter_map(|entry| fs::read(entry.path().join("cmdline")).ok());
    commands
        .filter(|command| String::from_utf8_lossy(command).contains(path))
        .count()
}

#[test]
fn a_video_shows_its_first_picture_and_its_facts() {
    let files = videos();
    let mut desktop = files.desktop();
    desktop.open_printer();
    desktop.sees(&["Size  320 x 240, 0:20, "]);
    assert!(desktop.offers(VIEW_VIDEO) && desktop.offers("Video"));
    desktop.stands_still();
    desktop.press("Open", "");
    assert!(desktop.opened.take().is_some());

    desktop.show_file("notes.txt");
    assert!(!desktop.offers(VIEW_VIDEO) && desktop.offers("Open"));
    // Without a picture, only another program can help.
    files.present(1, "broken.mp4", "no video", 3);
    desktop.settle();
    desktop.show_file("broken.mp4");
    desktop.sees(&["Could not decode video."]);
    assert!(!desktop.offers(VIEW_VIDEO) && desktop.offers("Open"));
}

#[test]
fn a_video_covers_the_window_and_goes_back_to_the_printer() {
    let files = videos();
    let mut desktop = files.desktop();
    desktop.open_printer();
    let ends: [fn(&mut Desktop); 3] = [
        |desktop| desktop.press(TO_PRINTER, ""),
        |desktop| desktop.key(Key::KEY_ESCAPE),
        |desktop| {
            desktop.app.ui.input.push(Event::Back);
            desktop.frame();
        },
    ];
    for (opens, end) in [VIEW_VIDEO, "Video", VIEW_VIDEO].into_iter().zip(ends) {
        desktop.press(opens, "");
        assert!(desktop.offers(TO_PRINTER) && !desktop.offers("File"));
        desktop.sees(&[NAME, "Pause", " / 0:20", "Loop"]);
        desktop.plays_on();
        #[cfg(target_os = "linux")]
        assert_eq!(decoders(&files), 1);
        end(&mut desktop);
        assert!(desktop.has_window() && !desktop.offers(TO_PRINTER));
        assert!(desktop.offers(VIEW_VIDEO) && desktop.offers("File"));
        #[cfg(target_os = "linux")]
        assert_eq!(decoders(&files), 0);
    }
    // X closes both.
    desktop.press(VIEW_VIDEO, "");
    desktop.plays_on();
    desktop.press("Open", "");
    assert!(desktop.opened.is_some());
    desktop.press("X", "");
    assert!(!desktop.has_window());
    #[cfg(target_os = "linux")]
    assert_eq!(decoders(&files), 0);
    desktop.open_printer();
    assert!(desktop.offers("File"));
}

#[test]
fn space_and_the_button_stop_and_start_a_video() {
    let files = videos();
    let mut desktop = playing(&files);
    desktop.plays_on();
    desktop.space();
    desktop.sees(&["Play"]);
    desktop.stands_still();
    desktop.space();
    desktop.sees(&["Pause"]);
    desktop.plays_on();
    desktop.press("Pause", "");
    desktop.stands_still();
    desktop.press("Play", "");
    desktop.plays_on();
}

#[test]
fn a_drag_on_the_time_bar_moves_the_video() {
    let files = videos();
    let mut desktop = playing(&files);
    desktop.plays_on();
    let at = desktop.time_bar(0.25);
    desktop.hold(at);
    desktop.sees(&["0:05 / 0:20", "Pause"]);
    // The pointer rests, so the picture does, too.
    desktop.stands_still();
    desktop.sees(&["0:05 / 0:20"]);
    let before = desktop.picture_number();
    desktop.hold(desktop.time_bar(0.5));
    desktop.sees(&["0:10 / 0:20"]);
    desktop.until("the picture of the new time", |desktop| {
        desktop.picture_number() > before
    });
    desktop.point(desktop.time_bar(0.5));
    desktop.plays_on();
    desktop.sees(&["Pause"]);

    // A video that stands still does not start with a drag.
    desktop.space();
    desktop.click_at(desktop.time_bar(0.75));
    desktop.sees(&["0:15 / 0:20", "Play"]);
    desktop.stands_still();
}

#[test]
fn a_video_stops_at_its_end_or_starts_again() {
    let files = videos();
    let mut desktop = playing(&files);
    desktop.click_at(desktop.time_bar(0.97));
    desktop.until("the end", |desktop| desktop.shows("0:20 / 0:20"));
    desktop.sees(&["Play"]);
    desktop.stands_still();

    desktop.press("Play", "");
    desktop.until("the start", |desktop| desktop.shows("0:00 / 0:20"));
    desktop.press("Loop", "");
    desktop.click_at(desktop.time_bar(0.97));
    desktop.sees(&["0:19 / 0:20"]);
    desktop.until("the start", |desktop| desktop.shows("0:00 / 0:20"));
    desktop.sees(&["Pause"]);
}

#[test]
fn a_video_closes_if_its_file_goes() {
    let files = videos();
    let mut desktop = playing(&files);
    desktop.plays_on();
    let id = files.floor.view().printer.newest()[0].file.id;
    let delete = Change::File(FileChange::Delete { file: id });
    files.floor.execute(delete).unwrap();
    desktop.frame();
    assert!(desktop.has_window() && !desktop.offers(TO_PRINTER));
    assert_eq!(desktop.items("File"), ["notes.txt"]);
}

#[test]
fn a_video_stops_on_another_floor() {
    let files = videos();
    let other = floor(2, "/projects/beta", &[]);
    let mut desktop = Desktop::new(&[files.floor.clone(), other]);
    desktop.open(&PropKind::Printer);
    desktop.settle();
    desktop.press(VIEW_VIDEO, "");
    desktop.plays_on();
    desktop.app.open(Path::new("/projects/beta"));
    desktop.frame();
    desktop.app.open(Path::new(PROJECT));
    desktop.frame();
    desktop.sees(&["Play"]);
    desktop.stands_still();
}

#[test]
fn the_buttons_of_a_video_never_cover_each_other() {
    let files = videos();
    let mut desktop = files.desktop();
    desktop.open_printer();
    let names = ["Delete...", "Copy path", "Keep", "Open", VIEW_VIDEO];
    for width in (640..=1440).step_by(20) {
        desktop.size = (width, 700);
        desktop.frame();
        if desktop.offers("File") && !desktop.offers(VIEW_VIDEO) {
            desktop.show_file(NAME);
        }
        let areas = names.iter().filter_map(|name| desktop.control(name, ""));
        let areas: Vec<_> = areas.collect();
        assert!(areas.len() >= 4, "{width}: {:?}", desktop.controls());
        for pair in areas.windows(2) {
            assert!(pair[0].right() <= pair[1].x, "{width}: {areas:?}");
        }
    }
}
