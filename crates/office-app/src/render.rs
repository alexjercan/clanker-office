//! Draws a canvas with Raylib. Nothing else in the app draws.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::{fs, thread};

use office_core::resources::Resources;
use office_sim::map::{HEIGHT, WIDTH};
use raylib::prelude::*;

use crate::assets::{FOLDER, FONT, Sheet};
use crate::preview::Pixels;
use crate::ui::canvas::{
    Canvas, Color as Tint, Draw, Lamp, LightLayer, Picture, Rect, Stamp, WHITE,
};

/// The Unicode ranges in the font file.
const FONT_RANGES: [std::ops::RangeInclusive<char>; 4] = [
    '\u{20}'..='\u{24f}',
    '\u{2000}'..='\u{206f}',
    '\u{2190}'..='\u{21ff}',
    '\u{2500}'..='\u{259f}',
];
/// All characters have the width of this one.
const CELL: &str = "M";
const PICTURE_TYPE: &str = ".png";
const FONT_TYPE: &str = ".ttf";
/// The place of a project picture that is not loaded.
const MISSING: Tint = Tint {
    r: 0xb9,
    g: 0x1c,
    b: 0x1c,
    a: 255,
};
const MISSING_WIDTH: f32 = 2.0;

#[derive(Debug)]
pub enum RenderError {
    Sheet(PathBuf),
    LightLayer(String),
    Font(PathBuf),
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sheet(path) => write!(f, "Missing image or wrong size: {}", path.display()),
            Self::LightLayer(error) => write!(f, "Could not create the light layer: {error}"),
            Self::Font(path) => write!(f, "Could not load the UI font: {}", path.display()),
        }
    }
}

impl std::error::Error for RenderError {}

type FileResult = (PathBuf, Result<Pixels, String>);

enum File {
    Loading,
    Ready(Texture2D),
    Failed,
}

struct Light {
    target: RenderTexture2D,
    /// What the texture shows.
    shown: Option<LightLayer>,
}

struct PixelTexture {
    texture: Option<Texture2D>,
    version: u64,
    dimensions: (u32, u32),
}

pub struct Renderer {
    sheets: BTreeMap<Sheet, Texture2D>,
    font_path: PathBuf,
    fonts: HashMap<i32, Font>,
    light: Light,
    files: HashMap<PathBuf, File>,
    /// The images of the canvas by their number. `None` if the graphics card has no place.
    images: HashMap<u64, PixelTexture>,
    sender: Sender<FileResult>,
    receiver: Receiver<FileResult>,
}

fn color(color: Tint) -> Color {
    Color::new(color.r, color.g, color.b, color.a)
}

fn rectangle(area: Rect) -> Rectangle {
    Rectangle::new(area.x, area.y, area.width, area.height)
}

fn point(point: crate::ui::canvas::Point) -> Vector2 {
    Vector2::new(point.x, point.y)
}

fn missing(target: &mut impl RaylibDraw, area: Rect) {
    target.draw_rectangle_lines_ex(rectangle(area), MISSING_WIDTH, color(MISSING));
}

/// Read and decode a picture of the project. Call it in another thread than the one of the window.
fn read_picture(path: &Path) -> Result<Pixels, String> {
    let bytes = fs::read(path).map_err(|error| error.to_string())?;
    let image = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
        .map_err(|error| error.to_string())?;
    let (width, height) = (image.width(), image.height());
    Ok(Pixels::new(width, height, image.into_rgba8().into_raw()))
}

fn load_pixels(
    window: &mut RaylibHandle,
    thread: &RaylibThread,
    pixels: &Pixels,
) -> Result<Texture2D, String> {
    let (width, height) = (pixels.width as i32, pixels.height as i32);
    let image = Image::gen_image_color(width, height, Color::BLANK);
    let mut texture = window
        .load_texture_from_image(thread, &image)
        .map_err(|error| error.to_string())?;
    texture
        .update_texture(&pixels.rgba)
        .map_err(|error| error.to_string())?;
    Ok(texture)
}

/// From this scale, an image shows its pixels with hard edges.
const PIXEL_ZOOM: f32 = 2.0;

fn load_image(
    window: &mut RaylibHandle,
    thread: &RaylibThread,
    pixels: &Pixels,
) -> Option<Texture2D> {
    match load_pixels(window, thread, pixels) {
        Ok(texture) => Some(texture),
        Err(error) => {
            eprintln!("office: Could not show an image: {error}");
            None
        }
    }
}

impl Renderer {
    /// Load all pictures of the room.
    pub fn load(
        window: &mut RaylibHandle,
        thread: &RaylibThread,
        resources: &Resources,
    ) -> Result<Self, RenderError> {
        let mut sheets = BTreeMap::new();
        for sheet in Sheet::all() {
            let info = sheet.info();
            let path = resources.path(FOLDER).join(info.file);
            // Raylib gets the bytes, because it cannot open each path on Windows.
            let image = fs::read(&path)
                .ok()
                .and_then(|bytes| Image::load_image_from_mem(PICTURE_TYPE, &bytes).ok());
            let texture = image
                .and_then(|image| window.load_texture_from_image(thread, &image).ok())
                .filter(|texture| {
                    texture.width() == info.width * info.frames && texture.height() == info.height
                })
                .ok_or(RenderError::Sheet(path))?;
            texture.set_texture_filter(thread, TextureFilter::TEXTURE_FILTER_POINT);
            sheets.insert(sheet, texture);
        }
        let target = window
            .load_render_texture(thread, WIDTH as u32, HEIGHT as u32)
            .map_err(|error| RenderError::LightLayer(error.to_string()))?;
        let (sender, receiver) = channel();
        Ok(Self {
            sheets,
            font_path: resources.path(FONT),
            fonts: HashMap::new(),
            light: Light {
                target,
                shown: None,
            },
            files: HashMap::new(),
            images: HashMap::new(),
            sender,
            receiver,
        })
    }

    /// Load the font in a size. Returns the width of a character.
    pub fn use_font(
        &mut self,
        window: &mut RaylibHandle,
        thread: &RaylibThread,
        size: i32,
    ) -> Result<i32, RenderError> {
        if !self.fonts.contains_key(&size) {
            let characters: String = FONT_RANGES.into_iter().flatten().collect();
            let path = &self.font_path;
            let font = fs::read(path)
                .ok()
                .and_then(|bytes| {
                    window
                        .load_font_from_memory(thread, FONT_TYPE, &bytes, size, Some(&characters))
                        .ok()
                })
                // Raylib gives its default font for data that it cannot read.
                .filter(|font| font.is_font_valid() && font.base_size() == size)
                .ok_or_else(|| RenderError::Font(path.clone()))?;
            font.texture()
                .set_texture_filter(thread, TextureFilter::TEXTURE_FILTER_BILINEAR);
            self.fonts.insert(size, font);
        }
        Ok(self.fonts[&size].measure_text(CELL, size as f32, 0.0).x as i32)
    }

    /// Take the project pictures that are loaded. Returns their errors, and if there are new pictures.
    pub fn take_files(
        &mut self,
        window: &mut RaylibHandle,
        thread: &RaylibThread,
    ) -> (bool, Vec<String>) {
        let mut errors = Vec::new();
        let mut news = false;
        while let Ok((path, pixels)) = self.receiver.try_recv() {
            news = true;
            let texture = pixels.and_then(|pixels| load_pixels(window, thread, &pixels));
            let file = match texture {
                Ok(texture) => {
                    texture.set_texture_filter(thread, TextureFilter::TEXTURE_FILTER_POINT);
                    File::Ready(texture)
                }
                Err(error) => {
                    errors.push(format!("Could not load {}: {error}", path.display()));
                    File::Failed
                }
            };
            self.files.insert(path, file);
        }
        (news, errors)
    }

    /// Another thread still reads a picture of the project.
    pub fn is_loading(&self) -> bool {
        self.files
            .values()
            .any(|file| matches!(file, File::Loading))
    }

    fn request(&mut self, path: &Path) {
        if self.files.contains_key(path) {
            return;
        }
        self.files.insert(path.to_owned(), File::Loading);
        let (path, sender) = (path.to_owned(), self.sender.clone());
        thread::spawn(move || {
            let pixels = read_picture(&path);
            // The window can be closed already.
            let _ = sender.send((path, pixels));
        });
    }

    /// Draw the textures that the canvas needs. Call it before the frame starts.
    pub fn prepare(&mut self, window: &mut RaylibHandle, thread: &RaylibThread, canvas: &Canvas) {
        let mut images = HashMap::new();
        for command in &canvas.commands {
            match command {
                Draw::Light(layer) if self.light.shown.as_ref() != Some(layer) => {
                    self.draw_light(window, thread, layer);
                    self.light.shown = Some(layer.clone());
                }
                Draw::Image {
                    picture: Picture::File(path),
                    ..
                } => self.request(path),
                Draw::Image {
                    picture: Picture::Pixels(pixels),
                    source,
                    target,
                    ..
                } => {
                    let dimensions = (pixels.width, pixels.height);
                    let entry = images.entry(pixels.id).or_insert_with(|| {
                        self.images
                            .remove(&pixels.id)
                            .filter(|known| known.dimensions == dimensions)
                            .unwrap_or_else(|| PixelTexture {
                                texture: load_image(window, thread, pixels),
                                version: pixels.version,
                                dimensions,
                            })
                    });
                    if entry.version != pixels.version {
                        if let Some(texture) = &mut entry.texture
                            && let Err(error) = texture.update_texture(&pixels.rgba)
                        {
                            eprintln!("office: {error}");
                            entry.texture = None;
                        }
                        entry.version = pixels.version;
                    }
                    if let Some(texture) = &entry.texture {
                        // The user zooms in to see the pixels.
                        let filter = if target.width >= PIXEL_ZOOM * source.width {
                            TextureFilter::TEXTURE_FILTER_POINT
                        } else {
                            TextureFilter::TEXTURE_FILTER_BILINEAR
                        };
                        texture.set_texture_filter(thread, filter);
                    }
                }
                Draw::Stamp(stamp) => {
                    // The same file has the text of the window, so it is there.
                    if let Err(error) = self.use_font(window, thread, stamp.size) {
                        eprintln!("office: {error}");
                    }
                }
                _ => {}
            }
        }
        // An image that no window shows goes away.
        self.images = images;
    }

    fn draw_light(&mut self, window: &mut RaylibHandle, thread: &RaylibThread, layer: &LightLayer) {
        let mut target = window.begin_texture_mode(thread, &mut self.light.target);
        target.clear_background(color(layer.tint));
        // Add each light without a hard limit, so that lights that overlap keep their color.
        // SAFETY: It only sets three numbers. The window is open, because we have its handle.
        unsafe {
            raylib::ffi::rlSetBlendFactors(
                raylib::ffi::RL_ONE_MINUS_DST_COLOR as i32,
                raylib::ffi::RL_ONE as i32,
                raylib::ffi::RL_FUNC_ADD as i32,
            );
        }
        let mut target = target.begin_blend_mode(BlendMode::BLEND_CUSTOM);
        for lamp in &layer.lamps {
            match *lamp {
                Lamp::Glow {
                    sheet,
                    x,
                    y,
                    strength,
                } => {
                    let info = sheet.info();
                    let (width, height) = (info.width, info.height);
                    let area = Rect::at(x - width / 2, y - height / 2, width, height);
                    target.draw_texture_pro(
                        &self.sheets[&sheet],
                        rectangle(Rect::at(0, 0, width, height)),
                        rectangle(area),
                        Vector2::ZERO,
                        0.0,
                        color(strength),
                    );
                }
                Lamp::Box { area, strength } => {
                    target.draw_rectangle_rec(rectangle(area.into()), color(strength));
                }
                Lamp::Disc {
                    x,
                    y,
                    radius,
                    strength,
                } => target.draw_circle(x, y, radius as f32, color(strength)),
            }
        }
    }

    /// Draw all commands. The parts with a clip are separate.
    pub fn draw(&self, target: &mut impl RaylibDraw, canvas: &Canvas) {
        let mut clip = None;
        let is_clip = |command: &Draw| matches!(command, Draw::Clip(_));
        for part in canvas.commands.split_inclusive(is_clip) {
            match clip {
                None => self.commands(target, part, canvas.text_size),
                Some(area) => {
                    let Rect {
                        x,
                        y,
                        width,
                        height,
                    } = area;
                    let mut target =
                        target.begin_scissor_mode(x as i32, y as i32, width as i32, height as i32);
                    self.commands(&mut target, part, canvas.text_size);
                }
            }
            if let Some(Draw::Clip(next)) = part.last() {
                clip = *next;
            }
        }
    }

    fn commands(&self, target: &mut impl RaylibDraw, commands: &[Draw], text_size: i32) {
        for command in commands {
            match command {
                Draw::Fill { area, color: tint } => {
                    target.draw_rectangle_rec(rectangle(*area), color(*tint));
                }
                Draw::Outline {
                    area,
                    width,
                    color: tint,
                } => target.draw_rectangle_lines_ex(rectangle(*area), *width, color(*tint)),
                Draw::Line {
                    from,
                    to,
                    width,
                    color: tint,
                } => target.draw_line_ex(point(*from), point(*to), *width, color(*tint)),
                Draw::Glyph {
                    glyph,
                    at,
                    color: tint,
                } => target.draw_text_codepoint(
                    &self.fonts[&text_size],
                    *glyph as i32,
                    point(*at),
                    text_size as f32,
                    color(*tint),
                ),
                Draw::Image {
                    picture,
                    source,
                    target: area,
                    tint,
                } => self.image(target, picture, *source, *area, *tint),
                Draw::Light(layer) => {
                    let mut target = target.begin_blend_mode(BlendMode::BLEND_MULTIPLIED);
                    // A render texture is upside down.
                    target.draw_texture_pro(
                        &self.light.target,
                        Rectangle::new(0.0, 0.0, WIDTH as f32, -HEIGHT as f32),
                        rectangle(layer.target),
                        Vector2::ZERO,
                        0.0,
                        color(WHITE),
                    );
                }
                Draw::Stamp(stamp) => self.stamp(target, stamp),
                Draw::Clip(_) => {}
            }
        }
    }

    fn stamp(&self, target: &mut impl RaylibDraw, stamp: &Stamp) {
        let center = point(stamp.center);
        let mut turned = |width: f32, height: f32, tint: Tint| {
            // The place of the box is the one of its center.
            let area = Rectangle::new(center.x, center.y, width, height);
            let origin = Vector2::new(width / 2.0, height / 2.0);
            target.draw_rectangle_pro(area, origin, stamp.angle, color(tint));
        };
        let (width, height) = (stamp.width * stamp.scale, stamp.height * stamp.scale);
        turned(width, height, stamp.edge);
        let edge = 2.0 * stamp.border * stamp.scale;
        turned(width - edge, height - edge, stamp.fill);
        let Some(font) = self.fonts.get(&stamp.size) else {
            return;
        };
        // The letters of one size are enough. Another font for each step of a move is slow.
        let size = stamp.size as f32 * stamp.scale;
        let spacing = stamp.spacing as f32 * stamp.scale;
        let text = font.measure_text(stamp.text, size, spacing);
        let origin = Vector2::new(text.x / 2.0, text.y / 2.0);
        target.draw_text_pro(
            font,
            stamp.text,
            center,
            origin,
            stamp.angle,
            size,
            spacing,
            color(stamp.color),
        );
    }

    fn image(
        &self,
        target: &mut impl RaylibDraw,
        picture: &Picture,
        source: Rect,
        area: Rect,
        tint: Tint,
    ) {
        let (texture, source) = match picture {
            Picture::Sheet(sheet) => (&self.sheets[sheet], source),
            Picture::File(path) => match self.files.get(path) {
                Some(File::Ready(texture)) => {
                    let all = Rect::at(0, 0, texture.width(), texture.height());
                    (texture, all)
                }
                Some(File::Failed) => return missing(target, area),
                Some(File::Loading) | None => return,
            },
            Picture::Pixels(pixels) => match self
                .images
                .get(&pixels.id)
                .and_then(|entry| entry.texture.as_ref())
            {
                Some(texture) => (texture, source),
                None => return missing(target, area),
            },
        };
        target.draw_texture_pro(
            texture,
            rectangle(source),
            rectangle(area),
            Vector2::ZERO,
            0.0,
            color(tint),
        );
    }
}
