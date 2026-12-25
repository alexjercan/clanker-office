//! Compare a picture with its reference.

use std::error::Error;
use std::path::Path;

use raylib::prelude::{Color, Image, Rectangle, Vector2};

/// The elevator of version 2 replaces the door of version 1.
const DOOR: [i32; 4] = [480, 0, 64, 64];
const ROOM: [i32; 2] = [960, 512];
const GAP: i32 = 8;
const GAP_COLOR: Color = Color::new(0xff, 0x00, 0xff, 0xff);
const DIFFERENT: Color = Color::new(0xff, 0x00, 0x00, 0xff);
/// The equal pixels of the third picture are darker.
const DIM: u8 = 4;

pub struct Reference {
    image: Image,
    pixels: Vec<Color>,
}

impl Reference {
    pub fn load(path: &Path) -> Result<Self, Box<dyn Error>> {
        let image = Image::load_image(&path.to_string_lossy())
            .map_err(|error| format!("{}: {error}", path.display()))?;
        let pixels = image.get_image_data().to_vec();
        Ok(Self { image, pixels })
    }
}

/// The difference in the area that both pictures have. A reference picture also has the message bar of
/// its host app below the room.
pub struct Comparison {
    /// The number of different pixels without the elevator.
    pub pixels: usize,
    /// The number of different pixels in the elevator.
    pub elevator: usize,
    /// Left, top, right and bottom of the different pixels without the elevator.
    bounds: Option<[i32; 4]>,
    map: Vec<bool>,
}

const fn is_equal(a: Color, b: Color) -> bool {
    a.r == b.r && a.g == b.g && a.b == b.b
}

impl Comparison {
    pub fn new(image: &Image, reference: &Reference) -> Self {
        let (width, height) = (image.width, image.height);
        assert!(width == reference.image.width && height <= reference.image.height);
        // Large pictures have the room at a larger scale. Small ones show only its middle.
        let scale = (width / ROOM[0]).max(1);
        let [left, top] = [
            (width - ROOM[0] * scale) / 2,
            (height - ROOM[1] * scale) / 2,
        ];
        let pixels = image.get_image_data();
        let mut result = Self {
            pixels: 0,
            elevator: 0,
            bounds: None,
            map: vec![false; (width * height) as usize],
        };
        for y in 0..height {
            for x in 0..width {
                let index = (y * width + x) as usize;
                if is_equal(pixels[index], reference.pixels[index]) {
                    continue;
                }
                result.map[index] = true;
                let (room_x, room_y) = ((x - left) / scale, (y - top) / scale);
                if room_x >= DOOR[0]
                    && room_y >= DOOR[1]
                    && room_x < DOOR[0] + DOOR[2]
                    && room_y < DOOR[1] + DOOR[3]
                {
                    result.elevator += 1;
                    continue;
                }
                result.pixels += 1;
                let [left, up, right, down] = result.bounds.unwrap_or([x, y, x, y]);
                result.bounds = Some([left.min(x), up.min(y), right.max(x), down.max(y)]);
            }
        }
        result
    }

    pub fn area(&self) -> String {
        self.bounds.map_or_else(
            || "equal".to_owned(),
            |[left, top, right, bottom]| {
                let (width, height) = (right - left + 1, bottom - top + 1);
                format!("{left},{top} {width}x{height}")
            },
        )
    }

    /// The new picture, the reference, and the different pixels in red.
    pub fn side_by_side(&self, image: &Image, reference: &Reference) -> Image {
        let (width, height) = (image.width, image.height);
        let mut result = image.clone();
        result.resize_canvas(3 * width + 2 * GAP, height, 0, 0, GAP_COLOR);
        let area = |x: i32| Rectangle::new(x as f32, 0.0, width as f32, height as f32);
        let second = width + GAP;
        result.draw(&reference.image, area(0), area(second), Color::WHITE);
        for y in 0..height {
            for x in 0..width {
                let index = (y * width + x) as usize;
                let old = reference.pixels[index];
                let color = if self.map[index] {
                    DIFFERENT
                } else {
                    Color::new(old.r / DIM, old.g / DIM, old.b / DIM, u8::MAX)
                };
                let at = Vector2::new((2 * second + x) as f32, y as f32);
                result.draw_pixel_v(at, color);
            }
        }
        result
    }
}
