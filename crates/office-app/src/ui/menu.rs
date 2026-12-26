//! A box that shows a value, and the list that opens below it: for one choice, or for several.

use super::canvas::Rect;
use super::controls::{FIELD_PAD, LIST_BAR_SPACE};
use super::scroll::{Bar, Drag};
use super::{Ui, columns};
use crate::input::Key;

const ROWS: usize = 8;
const LEADING: i32 = 2;
const ON: &str = "[x]";
const OFF: &str = "[ ]";
/// The name of the rows for a click.
pub const CHOICE: &str = "Choice";

/// The scroll position of an open list.
#[derive(Clone, Copy, Debug, Default)]
pub struct Menu {
    first: i32,
    drag: Drag,
}

/// What the user did with the list in this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Answer {
    pub picked: Option<usize>,
    pub closes: bool,
}

/// A row of an open list.
struct Item<'a> {
    name: &'a str,
    text: String,
    chosen: bool,
}

/// What the pointer did in an open list.
struct Touch {
    picked: Option<usize>,
    popup: Rect,
    over_bar: bool,
}

impl Menu {
    /// Draw the list below its box, or above it near the end of the screen. The controls behind it must
    /// not take the input.
    pub fn update(&mut self, ui: &mut Ui, names: &[&str], place: Rect, screen: Rect) -> Answer {
        let items: Vec<_> = names
            .iter()
            .map(|name| Item {
                name,
                text: (*name).to_owned(),
                chosen: false,
            })
            .collect();
        let touch = self.draw(ui, &items, ROWS, place, screen);
        let leaves = (ui.input.clicked() && !touch.over_bar) || ui.input.pressed(Key::KEY_ESCAPE);
        Answer {
            picked: touch.picked,
            closes: ui.accept && leaves,
        }
    }

    /// The same for several choices. The first row is `all`, and it stands for no choice. The list stays
    /// open for more clicks, and it uses the height of the screen.
    pub fn update_many(
        &mut self,
        ui: &mut Ui,
        all: &str,
        names: &[(&str, bool)],
        place: Rect,
        screen: Rect,
    ) -> Answer {
        let first = Item {
            name: all,
            text: all.to_owned(),
            chosen: !names.iter().any(|(_, chosen)| *chosen),
        };
        let rest = names.iter().map(|&(name, chosen)| Item {
            name,
            text: format!("{} {name}", if chosen { ON } else { OFF }),
            chosen,
        });
        let items: Vec<_> = std::iter::once(first).chain(rest).collect();
        let space = (screen.bottom() - place.bottom()) as i32 - 2 * ui.border;
        let rows = (space / (ui.line + LEADING)).max(1) as usize;
        let touch = self.draw(ui, &items, rows, place, screen);
        let outside = ui.input.clicked() && !touch.popup.contains(ui.input.mouse());
        Answer {
            picked: touch.picked,
            closes: ui.accept && (outside || ui.input.pressed(Key::KEY_ESCAPE)),
        }
    }

    fn draw(
        &mut self,
        ui: &mut Ui,
        items: &[Item],
        most: usize,
        place: Rect,
        screen: Rect,
    ) -> Touch {
        let b = ui.border as f32;
        let row_height = ui.line + LEADING;
        let shown = items.len().clamp(1, most) as i32;
        let height = (shown * row_height) as f32;
        let mut popup = Rect {
            y: place.bottom(),
            height: height + 2.0 * b,
            ..place
        };
        if popup.bottom() > screen.bottom() {
            popup.y = place.y - popup.height;
        }
        let wheel = Rect { height, ..popup };
        ui.wheel_rows(wheel, row_height, items.len(), &mut self.first);
        let border = ui.theme.border_active;
        ui.panel(popup, border);
        let mut rows = popup.shrink(b);
        let size = (shown, items.len() as i32);
        let over_bar = ui.thin_scroll(rows, LIST_BAR_SPACE, size, &mut self.drag, &mut self.first);
        if size.1 > shown {
            rows.width -= LIST_BAR_SPACE as f32;
        }
        let mut picked = None;
        for (i, item) in (0..shown).zip(items.iter().skip(self.first as usize)) {
            let row = Rect {
                y: rows.y + (i * row_height) as f32,
                height: row_height as f32,
                ..rows
            };
            let mut color = if item.chosen {
                ui.theme.heading
            } else {
                ui.theme.text
            };
            if ui.hovers(row) {
                let accent = ui.theme.accent;
                ui.fill(row, accent);
                color = ui.theme.heading;
            }
            let text = Rect {
                x: row.x + FIELD_PAD as f32,
                width: row.width - (2 * FIELD_PAD) as f32,
                ..row
            };
            ui.label(&item.text, text, color);
            if ui.is_clicked(CHOICE, item.name, row) {
                picked = Some((self.first + i) as usize);
            }
        }
        Touch {
            picked,
            popup,
            over_bar,
        }
    }
}

impl Ui {
    /// The box with the value. Returns true for a click that must open the list.
    pub fn select_box(
        &mut self,
        name: &str,
        value: &str,
        area: Rect,
        is_open: bool,
        enabled: bool,
    ) -> bool {
        let active = is_open || (enabled && self.hovers(area));
        self.sunken(area, active);
        let (text, muted, cell) = (self.theme.text, self.theme.muted, self.cell as f32);
        let shows = enabled || is_open;
        let label = Rect {
            x: area.x + (self.border + FIELD_PAD) as f32,
            width: area.width - 3.0 * cell,
            ..area
        };
        self.label(value, label, if shows { text } else { muted });
        if shows {
            let arrow = Rect {
                x: area.right() - 2.0 * cell,
                width: cell,
                ..area
            };
            self.label(if is_open { "^" } else { "v" }, arrow, muted);
        }
        enabled && self.is_clicked(name, "", area)
    }

    /// The width of a box for these columns of text.
    pub fn select_width(&self, text: &str) -> i32 {
        (columns(text) + 3) * self.cell
    }

    /// A thin bar at the right end of an area, in rows or pixels. The pointer takes it in a wider space.
    /// Returns true if the pointer is there.
    pub fn thin_scroll(
        &mut self,
        area: Rect,
        space: i32,
        (visible, content): (i32, i32),
        drag: &mut Drag,
        first: &mut i32,
    ) -> bool {
        if content <= visible {
            return false;
        }
        let space = space as f32;
        let bar = Bar {
            track: Rect::new(area.right() - space, area.y, space, area.height),
            visible,
            content,
            minimum: self.line,
        };
        let hover = self.hovers(bar.track);
        let thumb = self.scroll_bar(&bar, hover, drag, first);
        self.thin_bar(thumb);
        hover
    }

    /// Scroll rows with the wheel. Returns the number of visible rows.
    pub fn wheel_rows(&self, area: Rect, height: i32, count: usize, first: &mut i32) -> i32 {
        let count = count as i32;
        let visible = (area.height as i32 / height).clamp(1, count.max(1));
        if self.hovers(area) {
            *first -= self.input.wheel_steps();
        }
        *first = (*first).clamp(0, (count - visible).max(0));
        visible
    }
}
