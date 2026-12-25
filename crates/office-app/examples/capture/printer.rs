//! The scenes of the printer.

use std::fs;
use std::path::PathBuf;

use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ExtendedColorType, ImageEncoder};
use office_core::floor::PresentedFile;
use office_core::job::JobState;
use office_core::machine::Facing::{Right, Up};
use tempfile::TempDir;

use crate::computer::themes;
use crate::scenes::{Scene, Stage, Stand, Step, scene, walk};

const PRINTER: (f32, f32) = (704.0, 80.0);
/// The 25 December.
pub const DAY: i64 = 358;
const DETACH: &str = "\u{d7} Detach";
const FILE: &str = "File";
const ADA: u32 = 1;
const BOB: u32 = 2;
const PICTURE: &str = "picture.png";
const REPORT: &str = "report.md";
/// The sizes of the pictures of the C tests, which used another encoder.
const SMALL: (u32, u32, usize) = (120, 80, 20259);
const LARGE: (u32, u32, usize) = (320, 180, 95347);

/// A PNG file with a gradient. Bytes after the end of the image give it the same size as in the reference.
fn gradient((width, height, size): (u32, u32, usize)) -> Vec<u8> {
    let pixel = |i: u32| {
        let (x, y) = (i % width, i / width);
        [(x * 255 / width) as u8, (y * 255 / height) as u8, 90]
    };
    let pixels: Vec<u8> = (0..width * height).flat_map(pixel).collect();
    let mut bytes = Vec::new();
    PngEncoder::new_with_quality(&mut bytes, CompressionType::Best, FilterType::Sub)
        .write_image(&pixels, width, height, ExtendedColorType::Rgb8)
        .unwrap();
    assert!(bytes.len() <= size, "{} bytes", bytes.len());
    bytes.resize(size, 0);
    bytes
}

impl Stage {
    /// The day and the minutes after 12 o'clock in each theme.
    pub fn date(&mut self, minutes: [i64; 3]) {
        self.day = DAY;
        self.hour = 12;
        self.minute = self.by_theme(minutes);
    }

    fn present(&mut self, agent: u32, folder: &str, name: &str, content: Option<&[u8]>) {
        let files = self.files.get_or_insert_with(|| TempDir::new().unwrap());
        if let Some(content) = content {
            fs::write(files.path().join(name), content).unwrap();
        }
        self.floor.set_files_folder(files.path().to_owned());
        let file = PresentedFile {
            path: PathBuf::from(folder).join(name),
            at: self.now(),
        };
        self.floor
            .change_agent(agent, |agent| agent.files.push(file));
    }

    /// A job of an earlier test. The lights of the rack show it.
    fn old_job(&self) {
        self.job(ADA, JobState::Running, 1000, &["sleep", "300"]);
    }

    fn open_printer(&mut self) {
        self.open_prop(PRINTER);
    }
}

fn ada_bob(stage: &Stage) {
    stage.hire(ADA, "Ada", 1);
    stage.hire(BOB, "Bob", 2);
}

fn test_folder(stage: &mut Stage) -> &'static str {
    stage.date([6, 25, 20]);
    stage.by_theme([
        "/tmp/office-props-26tl25v_",
        "/tmp/office-props-894glmb_",
        "/tmp/office-props-yjm2zxd8",
    ])
}

fn detach(stage: &mut Stage) {
    ada_bob(stage);
    let folder = test_folder(stage);
    stage.present(BOB, folder, PICTURE, Some(&gradient(SMALL)));
    stage.open_printer();
}

fn retention(stage: &mut Stage) {
    ada_bob(stage);
    let folder = test_folder(stage);
    stage.present(ADA, folder, PICTURE, Some(&gradient(SMALL)));
    stage.open_printer();
}

fn empty(stage: &mut Stage) {
    stage.open_printer();
}

fn project(stage: &mut Stage) {
    stage.hire(ADA, "Ada", 1);
    stage.date([10; 3]);
    let folder = stage.by_theme([
        "/tmp/clanker-chat-492_5ljn/workspace",
        "/tmp/clanker-chat-da_l8cxa/workspace",
        "/tmp/clanker-chat-pjpamwpw/workspace",
    ]);
    let report = "# Report\n\nThe build passed.\n\n- Linux: 55 tests\n- Windows: 2 builds\n\n\
                  ```c\nint main(void) { return 0; }\n```\n";
    stage.present(ADA, folder, REPORT, Some(report.as_bytes()));
    stage.present(ADA, folder, PICTURE, Some(&gradient(LARGE)));
    stage.open_printer();
}

fn text(stage: &mut Stage) {
    project(stage);
    stage.choose(FILE, REPORT);
}

fn kinds(stage: &mut Stage) {
    ada_bob(stage);
    let folder = test_folder(stage);
    let example = Some(b"Example\n".as_slice());
    stage.present(BOB, folder, PICTURE, Some(&gradient(SMALL)));
    let names = [
        REPORT,
        "page.html",
        "drawing.svg",
        "clip.mp4",
        "bell.wav",
        "notes.txt",
        "paper.pdf",
        "table.csv",
        "tool.py",
        "source.zip",
        "blob.bin",
    ];
    for name in names {
        stage.present(ADA, folder, name, example);
    }
    stage.open_printer();
}

fn video(stage: &mut Stage) {
    stage.hire(ADA, "Ada", 1);
    stage.date([19; 3]);
    let folder = stage.by_theme([
        "/tmp/clanker-chat-cg_mor2v/workspace",
        "/tmp/clanker-chat-60vq2p7v/workspace",
        "/tmp/clanker-chat-p0hl2map/workspace",
    ]);
    let log: String = (0..60_000)
        .map(|i| format!("{i:06} a line of a long file\n"))
        .collect();
    stage.present(ADA, folder, "long-log.txt", Some(log.as_bytes()));
    stage.present(ADA, folder, "demo.mp4", Some(&[0; 5000]));
    stage.old_job();
    stage.open_printer();
}

fn long_text(stage: &mut Stage) {
    video(stage);
    stage.choose(FILE, "long-log.txt");
}

fn missing(stage: &mut Stage) {
    ada_bob(stage);
    stage.date([6; 3]);
    let folder = "/tmp/clanker-chat-z3ckbha4/workspace";
    stage.present(BOB, folder, PICTURE, None);
    stage.present(ADA, folder, REPORT, None);
    stage.open_printer();
    stage.hover(DETACH, REPORT);
    stage.old_job();
    if stage.by_theme([true, false, false]) {
        stage.stands = Some(const { &[walk(1, 864, 97, Up), HIDDEN_BOB] });
    }
}

fn scroll(stage: &mut Stage) {
    stage.hire(ADA, "Ada", 1);
    stage.date([7, 19, 19]);
    let folder = stage.by_theme([
        "/tmp/clanker-chat-w30dh0ow/workspace",
        "/tmp/clanker-chat-sut5n56a/workspace",
        "/tmp/clanker-chat-0bxt0jke/workspace",
    ]);
    for i in 0..30 {
        let name = format!("file-{i:02}.txt");
        stage.present(ADA, folder, &name, Some(name.as_bytes()));
    }
    stage.open_printer();
    stage.hover(DETACH, "file-27.txt");
    stage.steps.push(Step::Wheel(-5.0));
}

const HIDDEN_BOB: Stand = walk(2, 544, 256, Right);
const HIDDEN: &[Stand] = &[walk(1, 512, 256, Right)];
const HIDDEN_PAIR: &[Stand] = &[walk(1, 512, 256, Right), HIDDEN_BOB];

/// Only the C test with one theme has this picture.
pub const RETENTION: Scene = scene("printer-retention", 0.0, retention, HIDDEN_PAIR);

pub const PRINTER_SCENES: &[Scene] = themes! {
    "printer-detach", detach, HIDDEN_PAIR;
    "printer-empty", empty, &[];
    "printer-image", project, HIDDEN;
    "printer-kinds", kinds, HIDDEN_PAIR;
    "printer-long-text", long_text, HIDDEN;
    "printer-missing", missing, HIDDEN_PAIR;
    "printer-scroll", scroll, HIDDEN;
    "printer-text", text, HIDDEN;
    "printer-video", video, HIDDEN;
};
