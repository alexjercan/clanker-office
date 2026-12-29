//! The app on fixture data, with input of the user and with the text of the canvas.

use std::path::PathBuf;
use std::sync::Arc;

use jiff::tz::TimeZone;
use office_app::app::App;
use office_app::input::{Event, Key, Modifiers, Poll};
use office_app::ui::Screen;
use office_app::ui::canvas::{Color, Draw, Point, Rect};
use office_app::ui::clock::Clock;
use office_core::api::{Command, FloorApi};
use office_core::event::Activity;
use office_core::resources::Resources;
use office_core::theme::Themes;
use office_sim::cues::Cue;
use office_sim::map::{PropKind, View};
use office_sim::sim::Worker;

use crate::common::{FakeFloor, FakeOffice, FakeSettings, agent, agent_id, floor_id};

pub const PROJECT: &str = "/projects/alpha";
pub const CELL: f32 = 6.0;
pub const FRAME: f32 = 1.0 / 60.0;
pub const HELD: Modifiers = Modifiers {
    shift: false,
    control: true,
    alt: false,
    logo: false,
};
/// A window of this office has its largest size, and the room has its smallest scale.
pub const OFFICE: (i32, i32) = (1440, 900);
/// A place without a prop in the room of floor 1.
pub const FLOOR: Point = Point { x: 368.0, y: 176.0 };

pub struct Desktop {
    pub app: App,
    pub office: Arc<FakeOffice>,
    pub settings: Arc<FakeSettings>,
    elapsed: f64,
    /// Unix time in seconds.
    pub now: i64,
    /// The last text for the clipboard.
    pub copied: Option<String>,
    /// The last file for another program.
    pub opened: Option<PathBuf>,
    /// The last page for the browser.
    pub browsed: Option<String>,
    pub size: (i32, i32),
    /// All sounds until now.
    pub cues: Vec<Cue>,
}

impl Desktop {
    pub fn closed(floors: &[Arc<FakeFloor>]) -> Self {
        Self::closed_with(floors, FakeSettings::new())
    }

    fn closed_with(floors: &[Arc<FakeFloor>], settings: Arc<FakeSettings>) -> Self {
        let root = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        let themes = Themes::load(&Resources::at(root).unwrap()).unwrap();
        let office = FakeOffice::new(floors);
        let app = App::new(office.clone(), settings.clone(), themes, PROJECT.into());
        Self {
            app,
            office,
            settings,
            elapsed: 0.0,
            now: 43_200,
            copied: None,
            opened: None,
            browsed: None,
            size: OFFICE,
            cues: Vec::new(),
        }
    }

    /// Open the project of the first floor.
    pub fn new(floors: &[Arc<FakeFloor>]) -> Self {
        Self::with(floors, FakeSettings::new())
    }

    /// The same, with settings from before the start of the app.
    pub fn with(floors: &[Arc<FakeFloor>], settings: Arc<FakeSettings>) -> Self {
        let mut desktop = Self::closed_with(floors, settings);
        desktop.app.open(&floors[0].view().path);
        desktop.frame();
        desktop.point(FLOOR);
        desktop
    }

    pub fn advance(&mut self, delta: f32) {
        self.elapsed += f64::from(delta);
        let screen = Screen {
            width: self.size.0,
            height: self.size.1,
            scale: 1,
            cell: CELL as i32,
        };
        let clock = Clock {
            elapsed: self.elapsed,
            delta,
            now: self.now,
            zone: TimeZone::UTC,
            ..Clock::default()
        };
        self.app.ui.input.begin_frame();
        self.cues.extend(self.app.frame(&screen, clock));
        if let Some(text) = &self.app.ui.copied {
            self.copied = Some(text.clone());
        }
        if let Some(path) = &self.app.ui.opened {
            self.opened = Some(path.clone());
        }
        if let Some(address) = &self.app.ui.browsed {
            self.browsed = Some(address.clone());
        }
    }

    /// Draw frames until the app used all input. The last one shows the result.
    pub fn frame(&mut self) {
        self.advance(FRAME);
        while self.app.ui.input.has_news() {
            self.advance(FRAME);
        }
        self.advance(FRAME);
    }

    /// Use a control by its name, and by its item if there are several.
    pub fn press(&mut self, name: &str, item: &str) {
        let area = self
            .control(name, item)
            .unwrap_or_else(|| panic!("no {name} {item:?} in {:?}", self.controls()));
        self.click_at(area.center());
    }

    /// The last control is in front.
    pub fn control(&self, name: &str, item: &str) -> Option<Rect> {
        let mut controls = self.app.ui.controls.iter().rev();
        let found = controls
            .find(|control| control.name == name && (item.is_empty() || control.item == item))?;
        Some(found.area)
    }

    pub fn offers(&self, control: &str) -> bool {
        self.control(control, "").is_some()
    }

    pub fn controls(&self) -> Vec<(&str, &str)> {
        let controls = self.app.ui.controls.iter();
        controls
            .map(|control| (control.name.as_str(), control.item.as_str()))
            .collect()
    }

    /// The items of all controls with this name.
    pub fn items(&self, name: &str) -> Vec<&str> {
        let controls = self.controls().into_iter();
        controls
            .filter(|control| control.0 == name)
            .map(|control| control.1)
            .collect()
    }

    /// Replace the text of a field.
    pub fn fill(&mut self, name: &str, text: &str) {
        self.press(name, "");
        self.key_with(Key::KEY_A, HELD);
        self.key(Key::KEY_BACKSPACE);
        self.write(text);
    }

    pub fn wait(&mut self, seconds: f32) {
        for _ in 0..(seconds / FRAME) as u32 {
            self.advance(FRAME);
        }
    }

    pub fn point(&mut self, mouse: Point) {
        self.app.ui.input.add(Poll {
            mouse,
            ..Poll::default()
        });
        self.frame();
    }

    pub fn click_at(&mut self, at: Point) {
        self.point(at);
        let modifiers = Modifiers::default();
        self.app.ui.input.push(Event::Click { at, modifiers });
        self.frame();
    }

    /// Hold the button at a place, for a drag.
    pub fn hold(&mut self, mouse: Point) {
        self.drag(mouse, true);
    }

    pub fn drag_to(&mut self, mouse: Point) {
        self.drag(mouse, false);
    }

    fn drag(&mut self, mouse: Point, click: bool) {
        self.app.ui.input.add(Poll {
            mouse,
            click,
            button_down: true,
            ..Poll::default()
        });
        self.frame();
    }

    /// Drag a window by its title. Its corner goes to this place.
    pub fn move_window(&mut self, title: &str, to: Point) {
        let area = self.app.window_area(title).expect(title);
        self.hold(Point::new(area.x + 40.0, area.y + 6.0));
        self.drag_to(Point::new(to.x + 40.0, to.y + 6.0));
        self.point(Point::new(to.x + 40.0, to.y + 6.0));
    }

    /// Move a window from the middle to the lower left corner, so that it covers less of the room.
    pub fn put_aside(&mut self, title: &str) {
        let area = self.app.window_area(title).expect(title);
        let bottom = self.size.1 as f32 - area.height;
        self.move_window(title, Point::new(8.0, bottom - 8.0));
    }

    pub fn wheel(&mut self, mouse: Point, wheel: f32) {
        self.app.ui.input.add(Poll {
            mouse,
            wheel,
            ..Poll::default()
        });
        self.frame();
    }

    /// The middle of a prop in the room.
    pub fn prop(&self, kind: &PropKind) -> Point {
        let map = self.app.sim(self.app.active().unwrap()).unwrap().map();
        let mut props = map.props().iter();
        let area = props.find(|prop| prop.kind == *kind).unwrap().sprite;
        self.room(Point::new(
            area.x as f32 + area.width as f32 / 2.0,
            area.y as f32 + area.height as f32 / 2.0,
        ))
    }

    /// The place of a room pixel on the screen, if the room did not move.
    pub fn room(&self, at: Point) -> Point {
        let view = View::fit(self.size.0, self.size.1);
        let scale = view.scale as f32;
        Point::new(view.x as f32 + at.x * scale, view.y as f32 + at.y * scale)
    }

    /// Open the window of a prop.
    pub fn open(&mut self, kind: &PropKind) {
        let at = self.prop(kind);
        self.click_at(at);
        let is_open = self.app.prop().is_some() || self.app.clock().is_some();
        assert!(is_open, "{kind:?}:\n{}", self.text());
    }

    pub fn has_window(&self) -> bool {
        self.app.prop().is_some()
    }

    /// The line at the bottom of the window of a prop.
    pub fn message(&self) -> &str {
        self.app.prop().expect("the window is open").message()
    }

    /// An area of a button has a color.
    pub fn is_filled(&self, area: Rect, wanted: Color) -> bool {
        let mut commands = self.app.ui.canvas.commands.iter();
        commands.any(|command| {
            matches!(command, Draw::Fill { area: fill, color }
                if *color == wanted && area.contains(fill.center()) && fill.width > area.width / 2.0)
        })
    }

    pub fn click(&mut self, label: &str) {
        let area = self
            .find(label)
            .unwrap_or_else(|| panic!("no {label} in:\n{}", self.text()));
        self.click_at(area.center());
    }

    pub fn key(&mut self, key: Key) {
        self.key_with(key, Modifiers::default());
    }

    pub fn key_with(&mut self, key: Key, modifiers: Modifiers) {
        self.app.ui.input.push(Event::Key { key, modifiers });
        self.frame();
    }

    pub fn write(&mut self, text: &str) {
        for c in text.chars() {
            self.app.ui.input.push(Event::Text(c));
        }
        self.frame();
    }

    pub fn send(&mut self, text: &str) {
        self.write(text);
        self.key(Key::KEY_ENTER);
    }

    pub fn text(&self) -> String {
        self.app.ui.canvas.text()
    }

    pub fn shows(&self, text: &str) -> bool {
        self.find(text).is_some()
    }

    pub fn sees(&self, texts: &[&str]) {
        for text in texts {
            assert!(self.shows(text), "no {text:?} in:\n{}", self.text());
        }
    }

    /// The last place of a text on one row. The last drawn text is in front.
    pub fn find(&self, wanted: &str) -> Option<Rect> {
        let glyphs: Vec<(char, Point)> = self
            .app
            .ui
            .canvas
            .commands
            .iter()
            .filter_map(|command| match command {
                Draw::Glyph { glyph, at, .. } => Some((*glyph, *at)),
                _ => None,
            })
            .collect();
        // Spaces have no glyph, so compare the columns.
        let wanted: Vec<(usize, char)> = wanted
            .chars()
            .enumerate()
            .filter(|(_, c)| *c != ' ')
            .collect();
        let start = (0..glyphs.len()).rev().find(|&start| {
            let first = glyphs[start].1;
            let mut found = glyphs[start..].iter().filter(|(glyph, _)| *glyph != ' ');
            wanted.iter().all(|(column, c)| {
                found.next().is_some_and(|(glyph, at)| {
                    let column = (column - wanted[0].0) as f32 * CELL;
                    glyph == c && at.y == first.y && (at.x - first.x - column).abs() < 1.0
                })
            })
        })?;
        let at = glyphs[start].1;
        let columns = wanted.last()?.0 + 1;
        Some(Rect {
            x: at.x,
            y: at.y,
            width: columns as f32 * CELL,
            height: 2.0 * CELL,
        })
    }

    pub fn worker(&self, floor: u32, agent: u32) -> &Worker {
        let sim = self.app.sim(floor_id(floor)).unwrap();
        sim.worker(agent_id(agent)).unwrap()
    }

    pub fn click_worker(&mut self, agent: u32) {
        let floor = self.app.active().unwrap().get();
        let area = self.worker(floor, agent).area();
        let at = Point::new((area.x + 16) as f32, (area.y + 20) as f32);
        self.click_at(self.room(at));
    }

    pub fn draft(&self) -> &str {
        &self.app.bubble().expect("the bubble is open").chat.draft
    }

    pub fn problem(&self) -> Option<&str> {
        self.app.bubble().unwrap().chat.notice.as_deref()
    }
}

pub fn floor(id: u32, path: &str, names: &[&str]) -> Arc<FakeFloor> {
    let floor = FakeFloor::new(id, path);
    floor.change(|view| {
        for (i, name) in names.iter().enumerate() {
            view.agents.push(agent(i as u32 + 1, name, i as u8 + 1));
        }
    });
    floor
}

pub fn alpha() -> Arc<FakeFloor> {
    floor(1, PROJECT, &["Boss", "Helper"])
}

pub fn prompt(text: &str) -> Command {
    Command::Prompt {
        agent: agent_id(1),
        text: text.into(),
    }
}

pub fn reply(text: &str) -> Activity {
    Activity::Reply {
        text: text.into(),
        direct: true,
    }
}
