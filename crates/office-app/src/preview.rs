//! The content of a file that an agent presented. Another thread reads it, so that no frame waits.

use std::ffi::OsStr;
use std::fmt;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::thread;
use std::time::SystemTime;

use image::ImageReader;

/// The viewer shows the start of a longer text, and tells the user.
const TEXT_LIMIT: u64 = 64 * 1024;
const IMAGE_LIMIT: u64 = 16 * 1024 * 1024;
const PIXEL_LIMIT: u64 = 12 * 1024 * 1024;
const SIDE_LIMIT: u32 = 8192;
/// The viewer is smaller than this on all screens. The window thread must copy each pixel to the graphics card.
const SHOWN_SIDE: u32 = 1280;
/// An agent can change the file while the window is open.
const CHECK_SECONDS: f64 = 3.0;
const MISSING: &str = "File missing or inaccessible.";
const NOT_READ: &str = "Could not read file.";
const NO_PREVIEW: &str = "No preview available for this file type.";
const BINARY: &str = "No preview available for binary or non-UTF-8 data.";
const LARGE_FILE: &str = "Image exceeds the preview size limit.";
const LARGE_IMAGE: &str = "Image exceeds preview dimensions.";
const BAD_IMAGE: &str = "Could not decode image.";
const VIDEO: &str = "Click Open to play this video.";

/// The type of a file for the user. The order is the one of the icons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Other,
    Web,
    Image,
    Video,
    Audio,
    Text,
    Pdf,
    Data,
    Code,
    Archive,
}

/// What the preview can show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shows {
    Nothing,
    Text,
    Image,
    Video,
}

/// Names without a useful extension.
const NAMES: [(FileKind, &[&str]); 2] = [
    (
        FileKind::Text,
        &["README", "LICENSE", "COPYING", "CHANGELOG", "AUTHORS"],
    ),
    (
        FileKind::Code,
        &[
            "Makefile",
            "Dockerfile",
            "Containerfile",
            ".gitignore",
            ".editorconfig",
        ],
    ),
];

const EXTENSIONS: [(FileKind, Shows, &[&str]); 12] = [
    (FileKind::Web, Shows::Nothing, &["html", "htm", "xhtml"]),
    (
        FileKind::Image,
        Shows::Nothing,
        &["svg", "ico", "avif", "psd"],
    ),
    (
        FileKind::Image,
        Shows::Image,
        &[
            "png", "jpg", "jpeg", "webp", "gif", "bmp", "tga", "pnm", "ppm", "pgm",
        ],
    ),
    (
        FileKind::Video,
        Shows::Video,
        &[
            "webm", "mp4", "m4v", "mov", "mkv", "avi", "mpeg", "mpg", "ogv",
        ],
    ),
    (
        FileKind::Audio,
        Shows::Nothing,
        &["wav", "mp3", "ogg", "flac", "m4a", "opus"],
    ),
    (FileKind::Pdf, Shows::Nothing, &["pdf"]),
    (
        FileKind::Data,
        Shows::Text,
        &["json", "csv", "tsv", "toml", "yaml", "yml", "xml", "ini"],
    ),
    (
        FileKind::Data,
        Shows::Nothing,
        &["jsonl", "db", "sqlite", "xlsx", "ods"],
    ),
    (
        FileKind::Archive,
        Shows::Nothing,
        &[
            "zip", "tar", "gz", "tgz", "xz", "bz2", "zst", "7z", "rar", "xpi",
        ],
    ),
    (
        FileKind::Code,
        Shows::Text,
        &[
            "c", "h", "cc", "cpp", "hpp", "rs", "go", "py", "js", "jsx", "ts", "tsx", "sh", "fish",
            "java", "cs", "rb", "lua", "zig", "nix", "css", "sql", "diff", "patch",
        ],
    ),
    (
        FileKind::Text,
        Shows::Text,
        &["txt", "log", "out", "rst", "md", "mdown", "markdown"],
    ),
    (FileKind::Other, Shows::Nothing, &[]),
];

fn classify(path: &Path) -> (FileKind, Shows) {
    let text = |part: Option<&OsStr>| part.unwrap_or_default().to_string_lossy().into_owned();
    let (name, extension) = (text(path.file_name()), text(path.extension()));
    let is = |known: &&str, text: &str| known.eq_ignore_ascii_case(text);
    let names = NAMES.iter();
    if let Some((kind, _)) = names
        .clone()
        .find(|(_, known)| known.iter().any(|known| is(known, &name)))
    {
        return (*kind, Shows::Text);
    }
    let mut extensions = EXTENSIONS.iter();
    extensions
        .find(|(_, _, known)| known.iter().any(|known| is(known, &extension)))
        .map_or((FileKind::Other, Shows::Nothing), |(kind, shows, _)| {
            (*kind, *shows)
        })
}

impl FileKind {
    pub fn of(path: &Path) -> Self {
        classify(path).0
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Other => "File",
            Self::Web => "Web page",
            Self::Image => "Image",
            Self::Video => "Video",
            Self::Audio => "Sound",
            Self::Text => "Text",
            Self::Pdf => "PDF",
            Self::Data => "Data",
            Self::Code => "Code",
            Self::Archive => "Archive",
        }
    }
}

/// A decoded image, with 4 bytes for each pixel.
pub struct Pixels {
    /// No two images have the same number.
    pub id: u64,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Pixels {
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            width,
            height,
            rgba,
        }
    }
}

impl fmt::Debug for Pixels {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Pixels({}, {}x{})", self.id, self.width, self.height)
    }
}

impl PartialEq for Pixels {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Text(String),
    Image(Arc<Pixels>),
    /// Why there is nothing to see.
    Note(&'static str),
}

/// What a file has.
#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    /// Bytes. `None` if there is no such file.
    pub size: Option<u64>,
    /// The width and the height of an image.
    pub dimensions: Option<(u32, u32)>,
    /// Only the start of the text is visible.
    pub truncated: bool,
    pub content: Content,
}

/// Tells if a file changed.
type Identity = (u64, Option<SystemTime>);

impl Preview {
    fn note(size: Option<u64>, note: &'static str) -> Self {
        Self {
            size,
            dimensions: None,
            truncated: false,
            content: Content::Note(note),
        }
    }
}

fn read_text(file: File, size: u64) -> Preview {
    let mut bytes = Vec::new();
    if file.take(TEXT_LIMIT + 1).read_to_end(&mut bytes).is_err() {
        return Preview::note(Some(size), NOT_READ);
    }
    let truncated = bytes.len() as u64 > TEXT_LIMIT;
    bytes.truncate(TEXT_LIMIT as usize);
    let text = match String::from_utf8(bytes) {
        Ok(text) => Some(text),
        // The limit can be in the middle of a character.
        Err(error) if truncated && error.utf8_error().error_len().is_none() => {
            let end = error.utf8_error().valid_up_to();
            let mut bytes = error.into_bytes();
            bytes.truncate(end);
            String::from_utf8(bytes).ok()
        }
        Err(_) => None,
    };
    let is_binary = |c: char| c < ' ' && !matches!(c, '\n' | '\r' | '\t' | '\u{c}');
    match text.filter(|text| !text.contains(is_binary)) {
        Some(text) => Preview {
            size: Some(size),
            dimensions: None,
            truncated,
            content: Content::Text(text),
        },
        None => Preview::note(Some(size), BINARY),
    }
}

fn read_image(file: File, size: u64) -> Preview {
    if size > IMAGE_LIMIT {
        return Preview::note(Some(size), LARGE_FILE);
    }
    let mut bytes = Vec::new();
    if file.take(IMAGE_LIMIT + 1).read_to_end(&mut bytes).is_err() {
        return Preview::note(Some(size), NOT_READ);
    }
    let reader = || ImageReader::new(std::io::Cursor::new(&bytes)).with_guessed_format();
    let dimensions = reader().ok().and_then(|image| image.into_dimensions().ok());
    let Some((width, height)) = dimensions else {
        return Preview::note(Some(size), BAD_IMAGE);
    };
    let mut preview = Preview::note(Some(size), LARGE_IMAGE);
    preview.dimensions = Some((width, height));
    let pixels = u64::from(width) * u64::from(height);
    if width <= SIDE_LIMIT && height <= SIDE_LIMIT && pixels <= PIXEL_LIMIT {
        let image = reader().ok().and_then(|image| image.decode().ok());
        preview.content = image.map_or(Content::Note(BAD_IMAGE), |image| {
            let image = if width.max(height) > SHOWN_SIDE {
                image.thumbnail(SHOWN_SIDE, SHOWN_SIDE)
            } else {
                image
            };
            let (width, height) = (image.width(), image.height());
            let rgba = image.into_rgba8().into_raw();
            Content::Image(Arc::new(Pixels::new(width, height, rgba)))
        });
    }
    preview
}

/// Read a file. `None` if it is the same as before.
fn load(path: &Path, known: Option<Identity>) -> Option<(Option<Identity>, Preview)> {
    let opened = File::open(path).and_then(|file| Ok((file.metadata()?, file)));
    let (metadata, file) = match opened {
        Ok((metadata, file)) if metadata.is_file() => (metadata, file),
        Ok(_) | Err(_) => return Some((None, Preview::note(None, MISSING))),
    };
    let size = metadata.len();
    let identity = (size, metadata.modified().ok());
    if known == Some(identity) {
        return None;
    }
    let preview = match classify(path).1 {
        Shows::Nothing => Preview::note(Some(size), NO_PREVIEW),
        Shows::Video => Preview::note(Some(size), VIDEO),
        Shows::Text => read_text(file, size),
        Shows::Image => read_image(file, size),
    };
    Some((Some(identity), preview))
}

type Loaded = Option<(Option<Identity>, Preview)>;

/// Reads the selected file again and again.
#[derive(Debug, Default)]
pub struct Previewer {
    path: PathBuf,
    identity: Option<Identity>,
    preview: Option<Preview>,
    loads: Option<Receiver<Loaded>>,
    checked: f64,
}

impl Previewer {
    /// The first load of the file did not end yet.
    pub fn is_loading(&self) -> bool {
        self.loads.is_some() && self.preview.is_none()
    }

    /// Call it in each frame. `None` while the file loads for the first time.
    pub fn show(&mut self, path: &Path, elapsed: f64) -> Option<&Preview> {
        if self.path != path {
            // The other thread can still run. Nobody reads its answer.
            *self = Self {
                path: path.to_owned(),
                ..Self::default()
            };
        }
        match self.loads.as_ref().map(Receiver::try_recv) {
            Some(Ok(loaded)) => {
                self.loads = None;
                self.checked = elapsed;
                if let Some((identity, preview)) = loaded {
                    self.identity = identity;
                    self.preview = Some(preview);
                }
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.loads = None;
                self.checked = elapsed;
                self.preview = Some(Preview::note(None, NOT_READ));
            }
            Some(Err(TryRecvError::Empty)) => {}
            None if self.preview.is_none() || elapsed - self.checked >= CHECK_SECONDS => {
                let (sender, receiver) = channel();
                let (path, known) = (self.path.clone(), self.identity);
                thread::spawn(move || {
                    // The window can be closed already.
                    let _ = sender.send(load(&path, known));
                });
                self.loads = Some(receiver);
            }
            None => {}
        }
        self.preview.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(path: &Path) -> Preview {
        load(path, None).unwrap().1
    }

    #[test]
    fn a_large_image_gets_smaller_but_keeps_its_facts() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("large.png");
        let (width, height) = (2 * SHOWN_SIDE, SHOWN_SIDE);
        image::RgbImage::new(width, height).save(&path).unwrap();
        let preview = read(&path);
        assert_eq!(preview.dimensions, Some((width, height)));
        let Content::Image(pixels) = preview.content else {
            panic!("no image");
        };
        assert_eq!((pixels.width, pixels.height), (SHOWN_SIDE, SHOWN_SIDE / 2));
        assert_eq!(pixels.rgba.len() as u32, SHOWN_SIDE * SHOWN_SIDE / 2 * 4);
    }

    #[test]
    fn the_name_tells_the_kind_and_the_preview() {
        let kinds = [
            ("page.html", FileKind::Web, Shows::Nothing),
            ("drawing.svg", FileKind::Image, Shows::Nothing),
            ("photo.JPG", FileKind::Image, Shows::Image),
            ("clip.mp4", FileKind::Video, Shows::Video),
            ("bell.wav", FileKind::Audio, Shows::Nothing),
            ("notes.txt", FileKind::Text, Shows::Text),
            ("README", FileKind::Text, Shows::Text),
            ("paper.pdf", FileKind::Pdf, Shows::Nothing),
            ("table.csv", FileKind::Data, Shows::Text),
            ("log.jsonl", FileKind::Data, Shows::Nothing),
            ("tool.py", FileKind::Code, Shows::Text),
            ("Makefile", FileKind::Code, Shows::Text),
            ("source.zip", FileKind::Archive, Shows::Nothing),
            ("blob.bin", FileKind::Other, Shows::Nothing),
            ("blob", FileKind::Other, Shows::Nothing),
        ];
        for (name, kind, shows) in kinds {
            assert_eq!(classify(Path::new(name)), (kind, shows), "{name}");
        }
    }

    #[test]
    fn a_file_has_text_an_image_or_a_reason() {
        let folder = tempfile::tempdir().unwrap();
        let write = |name: &str, bytes: &[u8]| {
            let path = folder.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };
        let note = |path: &Path| match read(path).content {
            Content::Note(note) => note,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            read(&write("a.txt", b"One\ttwo\n")).content,
            Content::Text("One\ttwo\n".into())
        );
        assert_eq!(note(&write("b.txt", b"One\0two")), BINARY);
        assert_eq!(note(&write("c.txt", &[0xff, 0xfe])), BINARY);
        assert_eq!(note(&write("d.pdf", b"PDF")), NO_PREVIEW);
        assert_eq!(note(&write("e.mp4", b"")), VIDEO);
        assert_eq!(note(&write("f.png", b"no image")), BAD_IMAGE);
        assert_eq!(note(&folder.path().join("missing.txt")), MISSING);
        assert_eq!(note(folder.path()), MISSING);

        // The limit cuts a character of two bytes.
        let long = format!("a{}", "\u{e9}".repeat(TEXT_LIMIT as usize));
        let preview = read(&write("g.txt", long.as_bytes()));
        assert!(preview.truncated);
        let Content::Text(text) = preview.content else {
            panic!("{:?}", preview.content);
        };
        assert_eq!(text.len() as u64, TEXT_LIMIT - 1);

        let path = folder.path().join("h.png");
        image::RgbaImage::from_pixel(3, 2, image::Rgba([1, 2, 3, 4]))
            .save(&path)
            .unwrap();
        let preview = read(&path);
        assert_eq!(preview.dimensions, Some((3, 2)));
        let Content::Image(pixels) = preview.content else {
            panic!("{:?}", preview.content);
        };
        assert_eq!(pixels.rgba[..4], [1, 2, 3, 4]);
    }

    #[test]
    fn a_changed_file_loads_again() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        std::fs::write(&path, "One").unwrap();
        let mut previewer = Previewer::default();
        let wait = |previewer: &mut Previewer, elapsed, text: &str| {
            let text = Content::Text(text.into());
            for _ in 0..1000 {
                let preview = previewer.show(&path, elapsed);
                if preview.is_some_and(|preview| preview.content == text) {
                    return;
                }
                thread::sleep(std::time::Duration::from_millis(10));
            }
            panic!("{previewer:?}");
        };
        assert_eq!(previewer.show(&path, 0.0), None);
        assert!(previewer.is_loading());
        wait(&mut previewer, 0.0, "One");
        std::fs::write(&path, "Three").unwrap();
        wait(&mut previewer, 0.0, "One");
        wait(&mut previewer, 10.0, "Three");
    }
}
