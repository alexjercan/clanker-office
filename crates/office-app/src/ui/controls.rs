//! Buttons, lists, scroll areas and fields for the windows.

use std::ops::Range;

use office_core::theme::ThemeColors;

use super::canvas::{Color, Point, Rect, Shade};
use super::editor::{Editor, Layout, Mode, Shape, Text};
use super::scroll::{Bar, Drag};
use super::{GAP, Ui, columns};
use crate::input::Key;

pub const FIELD_PAD: i32 = 4;
const HOVER_LIGHT: f32 = 0.12;
const EDGE_SHADE: f32 = -0.35;
const BAR_WIDTH: i32 = 3;
/// The width of the scrollbar of a list that takes the pointer.
pub const LIST_BAR_SPACE: i32 = 10;
const WHEEL_LINES: i32 = 3;

/// A visible control that accepts a click.
#[derive(Clone, Debug, PartialEq)]
pub struct Control {
    pub name: String,
    /// Selects one of several controls with this name. Can be empty.
    pub item: String,
    pub area: Rect,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonKind {
    #[default]
    Plain,
    Primary,
    Danger,
    DangerSolid,
    /// It starts a program.
    Start,
}

struct Look {
    fill: Color,
    border: Color,
    text: Color,
}

impl ButtonKind {
    fn look(self, theme: &ThemeColors) -> Look {
        let (fill, border, text) = match self {
            Self::Plain => (theme.button, theme.button_border, theme.text),
            Self::Primary => (theme.primary, theme.primary_border, theme.primary_text),
            Self::Danger => (theme.danger, theme.danger_border, theme.danger_text),
            Self::DangerSolid => (theme.danger_solid, theme.danger_border, theme.primary_text),
            Self::Start => (theme.ok, theme.ok_border, theme.ok_text),
        };
        Look { fill, border, text }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadgeKind {
    Ok,
    Run,
    Error,
}

/// The colors of a small box in a row of text.
#[derive(Clone, Copy, Debug)]
pub struct Pill {
    pub border: Color,
    pub fill: Color,
    pub text: Color,
}

/// The scroll position of an area, in pixels.
#[derive(Clone, Copy, Debug, Default)]
pub struct Scroll {
    pub offset: i32,
    drag: Drag,
    /// The user scrolled up from the end.
    above: bool,
    /// The wheel is for a field in the area.
    pub yields: bool,
}

impl Scroll {
    /// Go back to the end of an area that follows its content.
    pub fn follow(&mut self) {
        self.above = false;
    }
}

/// The scroll position and the selection of a list, in rows.
#[derive(Clone, Copy, Debug, Default)]
pub struct ListState {
    pub scroll: i32,
    pub selected: Option<usize>,
    drag: Drag,
}

/// The visible rows of a list.
#[derive(Clone, Debug)]
pub struct List {
    area: Rect,
    row_height: i32,
    pub first: usize,
    pub end: usize,
}

impl List {
    pub fn row(&self, index: usize) -> Rect {
        let y = self.area.y + ((index as i32 - self.first as i32) * self.row_height) as f32;
        Rect {
            y,
            height: self.row_height as f32,
            ..self.area
        }
    }
}

/// Finds the parts of a text with the color of a heading.
type Marks = fn(&str) -> Vec<Range<usize>>;

struct Field<'a> {
    name: &'a str,
    area: Rect,
    shape: Shape,
    enter_adds_line: bool,
    placeholder: &'a str,
    marks: Option<Marks>,
}

impl Ui {
    pub fn hovers(&self, area: Rect) -> bool {
        let mouse = self.input.mouse();
        self.accept && area.contains(mouse) && self.is_visible(mouse)
    }

    /// Not hidden by a clip.
    pub fn is_visible(&self, at: Point) -> bool {
        self.clips.last().is_none_or(|clip| clip.contains(at))
    }

    /// Draw only in this area. The controls outside take no input.
    pub fn begin_clip(&mut self, area: Rect) {
        self.canvas.begin_clip(area);
        let area = self.clips.last().map_or(area, |outer| outer.common(&area));
        self.clips.push(area);
    }

    pub fn end_clip(&mut self) {
        self.canvas.end_clip();
        self.clips.pop();
    }

    /// An invisible button. `item` selects one of several controls with the same name.
    pub fn is_clicked(&mut self, name: &str, item: &str, area: Rect) -> bool {
        if !self.accept {
            return false;
        }
        let visible = self.clips.last().map_or(area, |clip| area.common(clip));
        if visible.width >= area.width / 2.0 && visible.height >= area.height / 2.0 {
            self.controls.push(Control {
                name: name.into(),
                item: item.into(),
                area: visible,
            });
        }
        let hover = self.hovers(visible);
        if hover {
            self.point(visible);
        }
        hover && self.input.clicked()
    }

    /// One line in the middle of the height, cut to the width.
    pub fn label(&mut self, text: &str, area: Rect, color: Color) {
        let columns = area.width as i32 / self.cell;
        if columns > 0 {
            let y = (area.y + (area.height - self.line as f32) / 2.0) as i32;
            self.text(text, area.x as i32, y, columns, color);
        }
    }

    /// An underlined text. `hover` is true if the pointer is on it.
    pub fn draw_link(&mut self, text: &str, area: Rect, hover: bool) {
        let color = if hover {
            self.theme.heading
        } else {
            self.theme.accent_text
        };
        self.label(text, area, color);
        let height = (self.border / 2).max(1) as f32;
        let under = Rect {
            y: area.bottom() - height,
            height,
            ..area
        };
        self.fill(under, color);
    }

    /// Returns true for a click. `item` is the name of the row for a button in a list.
    pub fn button(
        &mut self,
        label: &str,
        item: &str,
        area: Rect,
        enabled: bool,
        kind: ButtonKind,
    ) -> bool {
        let color = self.key(area, enabled, kind);
        let width = columns(label) * self.cell;
        let text = Rect {
            x: area.x + ((area.width - width as f32) as i32 / 2) as f32,
            width: width as f32,
            ..area
        };
        self.label(label, text, color);
        enabled && self.is_clicked(label, item, area)
    }

    /// A button with the corners of a frame: the content gets the complete window. The name is only for tests.
    pub fn expand_button(
        &mut self,
        name: &str,
        area: Rect,
        enabled: bool,
        kind: ButtonKind,
    ) -> bool {
        let color = self.key(area, enabled, kind);
        let b = self.border;
        let (width, height, arm) = (7 * b, 6 * b, 2 * b);
        let left = area.x as i32 + (area.width as i32 - width) / 2;
        // The lower edge of the button is dark.
        let top = area.y as i32 + (area.height as i32 - b - height) / 2;
        for (x, line) in [(left, left), (left + width - arm, left + width - b)] {
            for (y, bar) in [(top, top), (top + height - arm, top + height - b)] {
                self.fill(Rect::at(x, bar, arm, b), color);
                self.fill(Rect::at(line, y, b, arm), color);
            }
        }
        enabled && self.is_clicked(name, "", area)
    }

    /// A square button with a triangle that starts, or with a square that stops. The name is only for tests.
    pub fn run_button(&mut self, name: &str, item: &str, area: Rect, starts: bool) -> bool {
        let kind = if starts {
            ButtonKind::Start
        } else {
            ButtonKind::Danger
        };
        let color = self.key(area, true, kind);
        // The sizes are odd parts, so that the point of the triangle is in the middle.
        let part = (self.border / 2).max(1);
        let size = 9 * part;
        let left = area.x as i32 + (area.width as i32 - size) / 2;
        let top = area.y as i32 + (area.height as i32 - size) / 2;
        if starts {
            self.triangle(area, part, color);
        } else {
            self.fill(Rect::at(left, top, size, size), color);
        }
        self.is_clicked(name, item, area)
    }

    /// The sign for play in the middle of an area. It has 9 rows of `part` pixels.
    pub fn triangle(&mut self, area: Rect, part: i32, color: Color) {
        let size = 9 * part;
        let left = area.x as i32 + (area.width as i32 - size) / 2;
        let top = area.y as i32 + (area.height as i32 - size) / 2;
        for row in 0..9 {
            let width = 2 * (4 - (row - 4_i32).abs()) + 1;
            self.fill(Rect::at(left, top + row * part, width * part, part), color);
        }
    }

    /// Draw a button without its label. Returns the color of the label.
    fn key(&mut self, area: Rect, enabled: bool, kind: ButtonKind) -> Color {
        let theme = &self.theme;
        let mut look = if enabled { kind } else { ButtonKind::Plain }.look(theme);
        if !enabled {
            look.text = theme.button_border;
        } else if self.hovers(area) {
            if kind == ButtonKind::Danger {
                look.fill = theme.danger_solid;
                look.text = theme.primary_text;
            } else {
                look.fill = look.fill.brightness(HOVER_LIGHT);
            }
        }
        let b = self.border;
        self.bordered(area, look.border, look.fill);
        // A dark lower edge, as on a real key.
        self.fill(
            Rect::at(
                area.x as i32 + b,
                area.bottom() as i32 - 2 * b,
                area.width as i32 - 2 * b,
                b,
            ),
            look.fill.brightness(EDGE_SHADE),
        );
        look.text
    }

    /// The area of a button at the right end of a row. Moves the end to the left.
    pub fn from_right(&self, right: &mut f32, y: f32, label: &str) -> Rect {
        let width = self.button_width(label) as f32;
        let area = Rect::new(*right - width, y, width, self.button_height() as f32);
        *right = area.x - GAP as f32;
        area
    }

    /// The box of a choice. Returns the color of its text.
    pub fn choice_box(&mut self, area: Rect, chosen: bool) -> Color {
        let theme = &self.theme;
        let (border, fill, text) = if chosen {
            (theme.accent_border, theme.accent, theme.accent_text)
        } else if self.hovers(area) {
            (theme.border_active, theme.panel, theme.text)
        } else {
            (theme.border, theme.panel, theme.text)
        };
        self.bordered(area, border, fill);
        text
    }

    /// One of several choices. Returns true for a click.
    pub fn choice(&mut self, name: &str, label: &str, area: Rect, chosen: bool) -> bool {
        let text = self.choice_box(area, chosen);
        let pad = (self.border + FIELD_PAD) as f32;
        let inner = Rect {
            x: area.x + pad,
            width: area.width - pad - self.border as f32,
            ..area
        };
        self.label(label, inner, text);
        self.is_clicked(name, label, area)
    }

    /// A state in a small box, with its right end at `right`. Returns the left end.
    pub fn badge(&mut self, label: &str, right: f32, y: f32, kind: BadgeKind) -> f32 {
        let theme = &self.theme;
        let (fill, border, color) = match kind {
            BadgeKind::Ok => (theme.ok, theme.ok_border, theme.ok_text),
            BadgeKind::Run => (theme.run, theme.run_border, theme.run_text),
            BadgeKind::Error => (theme.err, theme.err_border, theme.err_text),
        };
        let cell = self.cell as f32;
        let text = columns(label) as f32 * cell;
        let height = self.button_height() as f32;
        let area = Rect::new(right - text - 2.0 * cell, y, text + 2.0 * cell, height);
        self.bordered(area, border, fill);
        self.label(label, Rect::new(area.x + cell, y, text, height), color);
        area.x
    }

    /// A small box in a row of text. `columns` is its width with one free column at each end.
    pub fn pill(&mut self, label: &str, x: f32, row: Rect, columns: i32, look: Pill) -> Rect {
        let (b, cell) = (self.border as f32, self.cell as f32);
        let area = Rect::new(x, row.y + b, columns as f32 * cell, row.height - 2.0 * b);
        self.fill(area, look.border);
        self.fill(area.shrink((self.border / 2).max(1) as f32), look.fill);
        let text = Rect {
            x: x + cell,
            width: area.width - 2.0 * cell,
            ..row
        };
        self.label(label, text, look.text);
        area
    }

    /// The box of a field or a list.
    pub fn sunken(&mut self, area: Rect, active: bool) {
        let theme = &self.theme;
        let border = if active {
            theme.border_active
        } else {
            theme.border
        };
        self.bordered(area, border, theme.input);
    }

    pub fn thin_bar(&mut self, thumb: Rect) {
        let width = BAR_WIDTH as f32;
        let area = Rect {
            x: thumb.right() - width,
            width,
            ..thumb
        };
        self.fill(area, self.theme.border_active);
    }

    /// A framed list of rows. It scrolls with the wheel. Up and Down move the selection if `keys` is
    /// true. The rows are higher if they have buttons.
    pub fn list(
        &mut self,
        area: Rect,
        count: usize,
        buttons: bool,
        keys: bool,
        state: &mut ListState,
    ) -> List {
        let height = if buttons {
            self.button_height() + 2 * self.border
        } else {
            self.line
        };
        self.high_list(area, count, height, keys, state)
    }

    /// The same with any height of the rows.
    pub fn high_list(
        &mut self,
        area: Rect,
        count: usize,
        row_height: i32,
        keys: bool,
        state: &mut ListState,
    ) -> List {
        let b = self.border;
        let mut rows = area.shrink(b as f32);
        let count = count as i32;
        let visible = (rows.height as i32 / row_height).clamp(1, count.max(1));
        self.sunken(area, false);
        if self.hovers(area) {
            state.scroll -= self.input.wheel_steps();
        }
        let step =
            i32::from(self.input.step(Key::KEY_DOWN)) - i32::from(self.input.step(Key::KEY_UP));
        if self.accept && keys && count > 0 && step != 0 {
            let selected = state
                .selected
                .map_or(0, |selected| (selected as i32 + step).clamp(0, count - 1));
            state.selected = Some(selected as usize);
            state.scroll = state.scroll.clamp(selected - visible + 1, selected);
        }
        let hidden = (count - visible).max(0);
        state.scroll = state.scroll.clamp(0, hidden);
        if hidden > 0 {
            rows.width -= LIST_BAR_SPACE as f32;
            let bar = Bar {
                track: Rect {
                    x: rows.right(),
                    width: LIST_BAR_SPACE as f32,
                    ..rows
                },
                visible,
                content: count,
                minimum: self.line,
            };
            let hover = self.hovers(bar.track);
            let thumb = self.scroll_bar(&bar, hover, &mut state.drag, &mut state.scroll);
            self.thin_bar(thumb);
        }
        List {
            area: rows,
            row_height,
            first: state.scroll as usize,
            end: (state.scroll + visible).min(count) as usize,
        }
    }

    /// Cut the area of a button off the right end of a row. A click in the gap between them does nothing.
    pub fn cut_button(&self, row: &mut Rect, label: &str) -> Rect {
        let b = self.border as f32;
        let width = self.button_width(label) as f32;
        let area = Rect::new(
            row.right() - width - b,
            row.y + b,
            width,
            row.height - 2.0 * b,
        );
        row.width = area.x - GAP as f32 * self.scale - row.x;
        area
    }

    /// Draw the background of a row.
    pub fn list_row(&mut self, row: Rect, selected: bool) {
        if selected {
            self.fill(row, self.theme.accent);
        } else if self.hovers(row) {
            self.fill(row, self.theme.panel);
        }
    }

    /// The width inside of a scroll area.
    pub fn scroll_width(&self, area: Rect) -> i32 {
        area.width as i32 - 2 * (self.border + GAP) - 2 * BAR_WIDTH
    }

    /// A framed area for content that can be higher. Returns the visible part. The content starts at its
    /// top minus the offset. Call `end_scroll` after the content. With `follow`, the end stays visible
    /// until the user scrolls up.
    pub fn scroll_area(
        &mut self,
        name: &str,
        area: Rect,
        content: i32,
        follow: bool,
        scroll: &mut Scroll,
    ) -> Rect {
        let inset = (self.border + GAP) as f32;
        let view = Rect::new(
            area.x + inset,
            area.y + inset,
            self.scroll_width(area) as f32,
            area.height - 2.0 * inset,
        );
        let width = BAR_WIDTH as f32;
        let bar = Bar {
            track: Rect::new(
                area.right() - self.border as f32 - 3.0 * width,
                view.y,
                2.0 * width,
                view.height,
            ),
            visible: view.height as i32,
            content,
            minimum: self.line,
        };
        let limit = bar.limit();
        self.sunken(area, false);
        self.is_clicked(name, "", area);
        if follow && !scroll.above {
            scroll.offset = limit;
        }
        if self.hovers(area) && !scroll.yields {
            scroll.offset -= (self.input.wheel() * (WHEEL_LINES * self.line) as f32) as i32;
        }
        scroll.offset += self.take_drag_scroll(view);
        scroll.offset = scroll.offset.clamp(0, limit);
        if limit > 0 {
            let hover = self.hovers(bar.track);
            let thumb = self.scroll_bar(&bar, hover, &mut scroll.drag, &mut scroll.offset);
            self.fill(thumb, self.theme.border_active);
        }
        scroll.above = scroll.offset < limit;
        self.begin_clip(view);
        view
    }

    pub fn end_scroll(&mut self) {
        self.end_clip();
    }

    /// Scroll content whose rows go from edge to edge. The bar takes its space only if the content is
    /// higher. Returns the visible part. The content starts at its top minus the offset.
    pub fn pane(&mut self, area: Rect, content: i32, scroll: &mut Scroll) -> Rect {
        let mut view = area;
        let bar = Bar {
            track: Rect {
                x: area.right() - LIST_BAR_SPACE as f32,
                width: LIST_BAR_SPACE as f32,
                ..area
            },
            visible: area.height as i32,
            content,
            minimum: self.line,
        };
        if self.hovers(area) && !scroll.yields {
            scroll.offset -= (self.input.wheel() * (WHEEL_LINES * self.line) as f32) as i32;
        }
        let limit = bar.limit();
        scroll.offset = scroll.offset.clamp(0, limit);
        if limit > 0 {
            view.width -= LIST_BAR_SPACE as f32;
            let hover = self.hovers(bar.track);
            let thumb = self.scroll_bar(&bar, hover, &mut scroll.drag, &mut scroll.offset);
            self.thin_bar(thumb);
        }
        view
    }

    /// Update and draw a field. With `follow`, the end stays visible until the user moves.
    fn framed_field(
        &mut self,
        editor: &mut Editor,
        mut text: Text,
        field: &Field,
        follow: Option<&mut bool>,
    ) -> Layout {
        let (area, border) = (field.area, self.border);
        let mut layout = Layout::default();
        let place = (area.x + border as f32, area.y as i32);
        let width = area.width as i32 - 2 * border;
        layout.place(self, text.get(), place, width, field.shape);
        editor.keep_caret(text.get());
        self.is_clicked(field.name, "", area);
        if self.accept {
            let mode = Mode {
                enabled: true,
                enter_adds_line: field.enter_adds_line,
            };
            editor.update(self, &mut text, &mut layout, field.shape, mode);
        }
        if let Some(follow) = follow {
            let moved = editor.focused || (self.hovers(area) && self.input.wheel() != 0.0);
            if *follow && !moved {
                editor.top = layout.last_top();
            }
            *follow = editor.top >= layout.last_top();
        }
        self.sunken(area, editor.focused);
        layout.marks = field.marks.map_or_else(Vec::new, |marks| marks(text.get()));
        editor.draw(self, &layout, text.get(), field.placeholder, true);
        layout
    }

    /// A field with one line.
    pub fn line_field(
        &mut self,
        name: &str,
        editor: &mut Editor,
        text: &mut String,
        area: Rect,
        placeholder: &str,
    ) {
        let height = area.height as i32;
        let field = Field {
            name,
            area,
            shape: Shape::Line { height },
            enter_adds_line: false,
            placeholder,
            marks: None,
        };
        self.framed_field(editor, Text::Edit(text), &field, None);
    }

    /// The same without a box, for a field in a box with other parts.
    pub fn bare_field(
        &mut self,
        name: &str,
        editor: &mut Editor,
        text: &mut String,
        area: Rect,
        placeholder: &str,
    ) {
        let height = area.height as i32;
        let shape = Shape::Line { height };
        let mut layout = Layout::default();
        let place = (area.x, area.y as i32);
        layout.place(self, text, place, area.width as i32, shape);
        editor.keep_caret(text);
        self.is_clicked(name, "", area);
        if self.accept {
            let mode = Mode {
                enabled: true,
                enter_adds_line: false,
            };
            editor.update(self, &mut Text::Edit(text), &mut layout, shape, mode);
        }
        editor.draw(self, &layout, text, placeholder, true);
    }

    /// A field with several lines. Enter adds a line.
    pub fn text_field(
        &mut self,
        name: &str,
        editor: &mut Editor,
        text: &mut String,
        area: Rect,
        placeholder: &str,
    ) {
        let height = area.height as i32;
        let field = Field {
            name,
            area,
            shape: Shape::Area { height },
            enter_adds_line: true,
            placeholder,
            marks: None,
        };
        self.framed_field(editor, Text::Edit(text), &field, None);
    }

    /// The same with marked parts. Returns the place of a position of the text.
    pub fn marked_field(
        &mut self,
        name: &str,
        editor: &mut Editor,
        text: &mut String,
        area: Rect,
        marks: Marks,
        at: impl FnOnce(&Editor, &str) -> Option<usize>,
    ) -> Option<Rect> {
        let height = area.height as i32;
        let field = Field {
            name,
            area,
            shape: Shape::Area { height },
            enter_adds_line: true,
            placeholder: "",
            marks: Some(marks),
        };
        let layout = self.framed_field(editor, Text::Edit(text), &field, None);
        let at = at(editor, text)?;
        editor.place_of(self, &layout, text, at)
    }

    /// A field for one line that wraps. A pasted line break becomes a space.
    pub fn wrapped_field(
        &mut self,
        name: &str,
        editor: &mut Editor,
        text: &mut String,
        area: Rect,
    ) {
        let height = area.height as i32;
        let field = Field {
            name,
            area,
            shape: Shape::Compact { height },
            enter_adds_line: false,
            placeholder: "",
            marks: None,
        };
        self.framed_field(editor, Text::Edit(text), &field, None);
        if text.contains('\n') {
            *text = text.replace('\n', " ");
        }
    }

    /// A field for a message. Shift+Enter starts a new line. Returns true for Enter.
    pub fn message_field(
        &mut self,
        name: &str,
        editor: &mut Editor,
        text: &mut String,
        area: Rect,
        placeholder: &str,
    ) -> bool {
        let height = area.height as i32;
        let field = Field {
            name,
            area,
            shape: Shape::Area { height },
            enter_adds_line: false,
            placeholder,
            marks: None,
        };
        self.framed_field(editor, Text::Edit(text), &field, None);
        self.accept && editor.focused && !self.input.shift() && self.input.enter()
    }

    /// Text that the user can select and copy. With `follow`, the end stays visible until the user moves.
    pub fn viewer(
        &mut self,
        name: &str,
        editor: &mut Editor,
        text: &str,
        area: Rect,
        follow: Option<&mut bool>,
    ) {
        let height = area.height as i32;
        let field = Field {
            name,
            area,
            shape: Shape::Area { height },
            enter_adds_line: true,
            placeholder: "",
            marks: None,
        };
        self.framed_field(editor, Text::Read(text), &field, follow);
    }
}

#[cfg(test)]
mod tests {
    use super::super::canvas::Point;
    use super::super::tests::{frame, ui};
    use super::*;
    use crate::input::{Event, Modifiers, Poll};

    fn at(ui: &mut Ui, x: f32, y: f32, click: bool, wheel: f32) {
        ui.input.add(Poll {
            mouse: Point::new(x, y),
            click,
            wheel,
            ..Poll::default()
        });
        frame(ui);
    }

    #[test]
    fn a_button_takes_a_click_only_if_it_is_enabled() {
        let mut ui = ui();
        let area = Rect::at(10, 10, 60, 25);
        at(&mut ui, 20.0, 20.0, true, 0.0);
        assert!(!ui.button("Save", "", area, false, ButtonKind::Primary));
        assert!(ui.controls.is_empty());
        assert!(ui.button("Save", "one", area, true, ButtonKind::Primary));
        assert_eq!(ui.controls[0].item, "one");
        ui.accept = false;
        assert!(!ui.button("Save", "", area, true, ButtonKind::Primary));
    }

    #[test]
    fn a_list_scrolls_with_the_wheel_and_the_keys() {
        let mut ui = ui();
        let area = Rect::at(0, 0, 200, 4 * 21 + 4);
        let mut state = ListState::default();
        at(&mut ui, 5.0, 5.0, false, -2.0);
        let list = ui.list(area, 10, false, true, &mut state);
        assert_eq!((list.first, list.end), (2, 6));
        assert_eq!(list.row(3).y, 2.0 + 21.0);
        for _ in 0..8 {
            ui.input.push(Event::Key {
                key: Key::KEY_DOWN,
                modifiers: Modifiers::default(),
            });
            frame(&mut ui);
            ui.list(area, 10, false, true, &mut state);
        }
        assert_eq!((state.selected, state.scroll), (Some(7), 4));
        at(&mut ui, 5.0, 5.0, false, 0.0);
        let list = ui.list(area, 2, false, true, &mut state);
        assert_eq!((list.first, list.end), (0, 2));
    }

    #[test]
    fn a_scroll_area_follows_its_end_until_the_user_moves() {
        let mut ui = ui();
        let area = Rect::at(0, 0, 200, 116);
        let mut scroll = Scroll::default();
        let mut show = |ui: &mut Ui, wheel, content| {
            at(ui, 5.0, 5.0, false, wheel);
            ui.scroll_area("Log", area, content, true, &mut scroll);
            ui.end_scroll();
            scroll.offset
        };
        assert_eq!(show(&mut ui, 0.0, 300), 200);
        assert_eq!(show(&mut ui, 0.0, 400), 300);
        assert_eq!(show(&mut ui, 1.0, 400), 237);
        assert_eq!(show(&mut ui, 0.0, 500), 237);
        assert_eq!(show(&mut ui, -10.0, 500), 400);
        assert_eq!(show(&mut ui, 0.0, 600), 500);
    }

    #[test]
    fn a_viewer_follows_its_text() {
        let mut ui = ui();
        let area = Rect::at(0, 0, 200, 85);
        let (mut editor, mut follow) = (Editor::default(), true);
        let mut text = "line\n".repeat(20);
        frame(&mut ui);
        ui.viewer("Output", &mut editor, &text, area, Some(&mut follow));
        assert_eq!((editor.top, follow), (18, true));
        text.push_str("more\n");
        frame(&mut ui);
        ui.viewer("Output", &mut editor, &text, area, Some(&mut follow));
        assert_eq!((editor.top, follow), (19, true));
        at(&mut ui, 5.0, 5.0, false, 1.0);
        ui.viewer("Output", &mut editor, &text, area, Some(&mut follow));
        assert_eq!((editor.top, follow), (18, false));
    }

    #[test]
    fn an_area_in_an_area_shows_only_the_common_part() {
        let mut ui = ui();
        at(&mut ui, 20.0, 80.0, true, 0.0);
        ui.begin_clip(Rect::at(0, 0, 100, 60));
        ui.begin_clip(Rect::at(10, 40, 100, 100));
        assert!(!ui.is_visible(Point::new(20.0, 80.0)));
        assert!(ui.is_visible(Point::new(20.0, 50.0)));
        let low = Rect::at(10, 70, 60, 25);
        assert!(!ui.button("Low", "", low, true, ButtonKind::Plain));
        assert!(ui.controls.is_empty());
        ui.end_clip();
        assert!(ui.is_visible(Point::new(5.0, 5.0)));
        ui.end_clip();
        assert!(ui.button("Low", "", low, true, ButtonKind::Plain));
    }
}
