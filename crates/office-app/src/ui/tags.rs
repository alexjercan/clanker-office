//! The tags of a to-do: in a row of a list, and in a field that adds and removes them.

use std::collections::BTreeSet;

use office_core::todo::{TodoError, check_tag};

use super::canvas::Rect;
use super::controls::{FIELD_PAD, LIST_BAR_SPACE, Pill};
use super::editor::{Editor, FIELD_PADDING};
use super::scroll::Drag;
use super::{ELLIPSIS, Ui, columns};
use crate::input::{HiddenPointer, Key};

/// A row of a list has at most this number of tags.
const TAGS_IN_ROW: usize = 2;
/// The field grows to this number of rows. More rows scroll.
const ROWS: i32 = 3;
const REMOVE: &str = "x";
/// The name of the control that removes a tag.
const REMOVE_TAG: &str = "Remove tag";
const HINT: &str = "Add a tag";
/// The name of the rows in the list of known tags.
const SUGGESTION: &str = "Suggestion";
const SUGGESTION_ROWS: usize = 6;
const SUGGESTION_COLUMNS: i32 = 24;

fn look(ui: &Ui, is_dim: bool) -> Pill {
    let theme = &ui.theme;
    Pill {
        border: theme.tool_border,
        fill: theme.tool,
        text: if is_dim { theme.muted } else { theme.text },
    }
}

fn gap(ui: &Ui) -> i32 {
    2 * ui.border
}

/// The columns of the tags that fit into a width. A long first tag gets shorter. There is always space for
/// the sign that some tags are missing.
fn fit(tags: &[&str], width: i32, cell: i32, gap: i32) -> Vec<i32> {
    let mut fitting = Vec::new();
    let mut left = width;
    for (i, tag) in tags.iter().enumerate().take(TAGS_IN_ROW) {
        let is_last = i + 1 == tags.len();
        let sign = if is_last {
            0
        } else {
            gap + columns(ELLIPSIS) * cell
        };
        let most = (left - sign) / cell;
        let mut wanted = columns(tag) + 2;
        if i == 0 {
            wanted = wanted.min(most);
        }
        if wanted > most {
            break;
        }
        fitting.push(wanted);
        left -= wanted * cell + gap;
    }
    fitting
}

/// Draw the tags of a row. The chosen ones come first.
pub fn draw_tags(ui: &mut Ui, tags: &[String], chosen: &BTreeSet<String>, area: Rect, fits: bool) {
    let mut tags: Vec<&str> = tags.iter().map(String::as_str).collect();
    tags.sort_by_key(|tag| (!chosen.contains(*tag), *tag));
    let gap = gap(ui);
    let look = look(ui, !fits);
    let mut x = area.x;
    let fitting = fit(&tags, area.width as i32, ui.cell, gap);
    for (tag, columns) in tags.iter().zip(&fitting) {
        let pill = ui.pill(tag, x, area, *columns, look);
        x = pill.right() + gap as f32;
    }
    if fitting.len() < tags.len() {
        let rest = Rect {
            x,
            width: area.right() - x,
            ..area
        };
        let color = ui.theme.muted;
        ui.label(ELLIPSIS, rest, color);
    }
}

/// The row and the left end of a part of the field.
type Spot = (i32, i32);

/// Break the parts into rows.
fn flow(widths: impl Iterator<Item = i32>, width: i32, gap: i32) -> Vec<Spot> {
    let (mut row, mut x) = (0, 0);
    let place = |part: i32| {
        if x > 0 && x + part > width {
            row += 1;
            x = 0;
        }
        let spot = (row, x);
        x += part + gap;
        spot
    };
    widths.map(place).collect()
}

/// The columns and the place of each tag if all tags show.
fn spread(ui: &Ui, tags: &[String], width: i32) -> Vec<(i32, Spot)> {
    let most = width / ui.cell;
    let sizes: Vec<i32> = tags
        .iter()
        .map(|tag| (columns(tag) + 2).min(most))
        .collect();
    let spots = flow(sizes.iter().map(|size| size * ui.cell), width, gap(ui));
    sizes.into_iter().zip(spots).collect()
}

/// The height of all tags in rows.
pub fn all_height(ui: &Ui, tags: &[String], width: i32) -> i32 {
    let spots = spread(ui, tags, width);
    spots.last().map_or(0, |(_, (row, _))| (row + 1) * ui.line)
}

/// Draw all tags from the top of an area.
pub fn draw_all(ui: &mut Ui, tags: &[String], area: Rect) {
    let look = look(ui, false);
    let spots = spread(ui, tags, area.width as i32);
    for (tag, (columns, (row, x))) in tags.iter().zip(spots) {
        let line = Rect {
            y: area.y + (row * ui.line) as f32,
            height: ui.line as f32,
            ..area
        };
        ui.pill(tag, area.x + x as f32, line, columns, look);
    }
}

const fn is_end(c: char) -> bool {
    matches!(c, ' ' | ',')
}

/// Move the finished tags from the text to the list. The last one is finished only with `all`. Returns true
/// if the text had one.
fn take_tags(text: &mut String, tags: &mut Vec<String>, all: bool) -> Result<bool, TodoError> {
    let end = if all {
        text.len()
    } else {
        text.rfind(is_end).map_or(0, |at| at + 1)
    };
    let new: Vec<_> = text[..end]
        .split(is_end)
        .filter(|t| !t.is_empty())
        .collect();
    for tag in &new {
        check_tag(tag)?;
    }
    let found = !new.is_empty();
    for tag in new {
        if !tags.iter().any(|known| known == tag) {
            tags.push(tag.to_owned());
            tags.sort();
        }
    }
    text.drain(..end);
    Ok(found)
}

/// The known tags for a text: first those that start with it, then those that have it inside. The number is
/// that of the first kind.
fn suggestions<'a>(
    text: &str,
    known: &BTreeSet<&'a str>,
    tags: &[String],
) -> (Vec<&'a str>, usize) {
    if text.is_empty() {
        return (Vec::new(), 0);
    }
    let text = text.to_ascii_lowercase();
    let new = known.iter().copied();
    let new = new.filter(|tag| tag.contains(&text) && !tags.iter().any(|own| own == tag));
    let (mut fitting, inside): (Vec<_>, Vec<_>) = new.partition(|tag| tag.starts_with(&text));
    let count = fitting.len();
    fitting.extend(inside);
    (fitting, count)
}

/// The open list of known tags.
#[derive(Clone, Debug, Default)]
struct Suggestions {
    /// The row that Enter takes. Without one, Enter adds the text as it is.
    selected: Option<usize>,
    /// Where the last frame drew it. A new list has no place.
    area: Option<Rect>,
}

/// The input that the open list took before the controls behind it.
pub struct Held {
    choice: Option<String>,
    pointer: Option<HiddenPointer>,
}

/// The state of the field.
#[derive(Clone, Debug, Default)]
pub struct TagField {
    pub editor: Editor,
    text: String,
    /// The text has a wrong tag, and the user knows the reason.
    is_wrong: bool,
    /// The first visible row.
    first: i32,
    drag: Drag,
    /// The pointer is over the field, and the wheel moves its rows.
    pub takes_wheel: bool,
    list: Option<Suggestions>,
    /// The field, from the place of the text. `None` if the text is not visible.
    text_place: Option<Rect>,
}

/// The parts of the field in a width.
struct Parts {
    /// The columns and the place of each tag.
    tags: Vec<(i32, Spot)>,
    input: Spot,
    rows: i32,
    /// The width without the scrollbar.
    width: i32,
}

impl Parts {
    fn new(ui: &Ui, tags: &[String], width: i32) -> Self {
        let parts = Self::in_width(ui, tags, width);
        if parts.rows > ROWS {
            Self::in_width(ui, tags, width - LIST_BAR_SPACE)
        } else {
            parts
        }
    }

    fn in_width(ui: &Ui, tags: &[String], width: i32) -> Self {
        let cell = ui.cell;
        // The tag, a space, the sign, and one column at each end.
        let sizes: Vec<i32> = tags
            .iter()
            .map(|tag| (columns(tag) + 4).min(width / cell))
            .collect();
        let input = (columns(HINT) + 1) * cell;
        let widths = sizes.iter().map(|size| size * cell);
        let mut spots = flow(widths.chain([input]), width, gap(ui));
        let input = spots.pop().unwrap_or_default();
        Self {
            tags: sizes.into_iter().zip(spots).collect(),
            input,
            rows: input.0 + 1,
            width,
        }
    }

    fn shown(&self) -> i32 {
        self.rows.min(ROWS)
    }
}

impl TagField {
    /// The user typed a tag and did not finish it.
    pub fn has_text(&self) -> bool {
        !self.text.trim().is_empty()
    }

    /// Close the list of known tags. Returns false if it is not open.
    pub fn close_list(&mut self) -> bool {
        self.list.take().is_some()
    }

    /// Call it before the controls that the list can cover. The list takes its input first.
    pub fn hold(&mut self, ui: &mut Ui, known: &BTreeSet<&str>, tags: &[String]) -> Held {
        let (choices, _) = suggestions(&self.text, known, tags);
        let choice = self.take_list_keys(ui, &choices).map(str::to_owned);
        let list = self.list.as_ref().and_then(|list| list.area);
        let is_over = ui.accept && list.is_some_and(|list| list.contains(ui.input.mouse()));
        let pointer = is_over.then(|| ui.input.take_pointer());
        Held { choice, pointer }
    }

    fn take_list_keys<'a>(&mut self, ui: &mut Ui, choices: &[&'a str]) -> Option<&'a str> {
        let list = self.list.as_mut().filter(|_| ui.accept)?;
        let last = choices.len().checked_sub(1)?;
        let input = &mut ui.input;
        if input.take_key(Key::KEY_DOWN) {
            list.selected = Some(list.selected.map_or(0, |selected| (selected + 1).min(last)));
        }
        if input.take_key(Key::KEY_UP) {
            list.selected = Some(list.selected.map_or(last, |row| row.saturating_sub(1)));
        }
        let selected = *choices.get(list.selected?)?;
        let keys = [Key::KEY_ENTER, Key::KEY_KP_ENTER, Key::KEY_TAB];
        let takes = keys.map(|key| input.take_key(key)).contains(&true);
        takes.then_some(selected)
    }

    /// Call it after these controls. The list stays in `area`. Returns true if the user took a tag.
    pub fn release(
        &mut self,
        ui: &mut Ui,
        known: &BTreeSet<&str>,
        tags: &mut Vec<String>,
        area: Rect,
        held: Held,
    ) -> bool {
        if let Some(pointer) = held.pointer {
            ui.input.give_pointer(pointer);
        }
        let clicked = self.draw_list(ui, known, tags, area);
        let Some(tag) = held.choice.or(clicked) else {
            return false;
        };
        self.list = None;
        self.text.clear();
        self.is_wrong = false;
        tags.push(tag);
        tags.sort();
        // The next frame stops at the last row.
        self.first = tags.len() as i32;
        true
    }

    /// Returns the tag of a click.
    fn draw_list(
        &mut self,
        ui: &mut Ui,
        known: &BTreeSet<&str>,
        tags: &[String],
        area: Rect,
    ) -> Option<String> {
        let (choices, _) = suggestions(&self.text, known, tags);
        let list = self.list.as_mut()?;
        let Some(place) = self.text_place else {
            // The next frame shows the text of a new list.
            if list.area.is_some() {
                self.list = None;
            }
            return None;
        };
        if choices.is_empty() || !self.editor.focused {
            self.list = None;
            return None;
        }
        let most = choices.len().min(SUGGESTION_ROWS);
        let (popup, shown) = ui.typing_box(place, area, SUGGESTION_COLUMNS, 1..=most);
        list.area = Some(popup);
        let rows = popup.shrink(ui.border as f32);
        let step = ui.typing_step();
        // The selected row is always visible.
        let first = (list.selected.unwrap_or(0) + 1).saturating_sub(shown);
        let mut clicked = None;
        for (row, (index, tag)) in choices
            .iter()
            .enumerate()
            .skip(first)
            .take(shown)
            .enumerate()
        {
            let place = Rect {
                y: rows.y + (row as i32 * step) as f32,
                height: step as f32,
                ..rows
            };
            if list.selected == Some(index) || ui.hovers(place) {
                let color = ui.theme.accent;
                ui.fill(place, color);
            }
            let text = Rect {
                x: place.x + FIELD_PAD as f32,
                width: place.width - (2 * FIELD_PAD) as f32,
                ..place
            };
            let color = ui.theme.text;
            ui.label(tag, text, color);
            if ui.is_clicked(SUGGESTION, tag, place) {
                clicked = Some((*tag).to_owned());
            }
        }
        clicked
    }

    /// The user typed. A tag that only has the text inside is not selected, so that Enter still adds a new
    /// tag.
    fn open_list(&mut self, known: &BTreeSet<&str>, tags: &[String]) {
        let (choices, starting) = suggestions(&self.text, known, tags);
        self.list = (!choices.is_empty()).then(|| Suggestions {
            selected: (starting > 0).then_some(0),
            area: None,
        });
    }

    /// Add the tag that the user typed.
    pub fn finish(&mut self, tags: &mut Vec<String>) -> Result<bool, TodoError> {
        self.take(tags, true)
    }

    fn take(&mut self, tags: &mut Vec<String>, all: bool) -> Result<bool, TodoError> {
        let result = take_tags(&mut self.text, tags, all);
        self.is_wrong = result.is_err();
        result
    }

    fn inner_width(ui: &Ui, width: f32) -> i32 {
        width as i32 - 2 * (ui.border + FIELD_PAD)
    }

    pub fn height(&self, ui: &Ui, tags: &[String], width: f32) -> f32 {
        let parts = Parts::new(ui, tags, Self::inner_width(ui, width));
        (parts.shown() * ui.line + 2 * FIELD_PAD) as f32
    }

    /// Draw the field and handle its input. Returns true if the tags changed, or if the user
    /// corrected a wrong tag.
    pub fn update(
        &mut self,
        ui: &mut Ui,
        name: &str,
        known: &BTreeSet<&str>,
        tags: &mut Vec<String>,
        area: Rect,
    ) -> Result<bool, TodoError> {
        let parts = Parts::new(ui, tags, Self::inner_width(ui, area.width));
        let line = ui.line;
        ui.sunken(area, self.editor.focused);
        let view = Rect::new(
            area.x + (ui.border + FIELD_PAD) as f32,
            area.y + FIELD_PAD as f32,
            parts.width as f32,
            (parts.shown() * line) as f32,
        );
        self.takes_wheel = parts.rows > ROWS && ui.hovers(area);
        ui.wheel_rows(view, line, parts.rows as usize, &mut self.first);
        let inside = area.shrink(ui.border as f32);
        let size = (parts.shown(), parts.rows);
        let over_bar = ui.thin_scroll(
            inside,
            LIST_BAR_SPACE,
            size,
            &mut self.drag,
            &mut self.first,
        );
        let first = self.first;
        let row = |(row, x): Spot| Rect {
            x: view.x + x as f32,
            y: view.y + ((row - first) * line) as f32,
            width: view.width - x as f32,
            height: line as f32,
        };

        ui.begin_clip(view);
        let mut removed = None;
        for (i, (tag, (columns, spot))) in tags.iter().zip(&parts.tags).enumerate() {
            if (first..first + parts.shown()).contains(&spot.0)
                && draw_chip(ui, tag, row(*spot), *columns)
            {
                removed = Some(i);
            }
        }
        // The text starts at the place of the input, not after a space.
        let input = row(parts.input);
        let input = Rect {
            x: input.x - FIELD_PADDING as f32,
            width: input.width + FIELD_PADDING as f32,
            ..input
        };
        let is_shown = (first..first + parts.shown()).contains(&parts.input.0);
        self.text_place = (is_shown && ui.is_visible(input.center())).then_some(Rect {
            y: area.y,
            height: area.height,
            ..input
        });
        let before = self.text.clone();
        let removes_last = ui.accept
            && self.editor.focused
            && before.is_empty()
            && ui.input.step(Key::KEY_BACKSPACE);
        ui.bare_field(name, &mut self.editor, &mut self.text, input, HINT);
        ui.end_clip();

        if let Some(index) = removed {
            tags.remove(index);
            return Ok(true);
        }
        let mut reveals = false;
        if ui.input.clicked() && ui.hovers(area) && !over_bar {
            self.editor.focus(ui.clock.elapsed);
            reveals = true;
        }
        let mut changed = false;
        let enters = ui.accept && self.editor.focused && ui.input.enter();
        if removes_last {
            changed = tags.pop().is_some();
        } else if enters || self.text != before {
            reveals = true;
            self.text.make_ascii_lowercase();
            let was_wrong = self.is_wrong;
            self.list = None;
            changed = self.take(tags, enters)?;
            self.open_list(known, tags);
            if was_wrong && !changed {
                // The last tag is not finished, but it can still be the wrong one.
                self.is_wrong = !self.text.is_empty() && check_tag(&self.text).is_err();
                changed = !self.is_wrong;
            }
        }
        if changed || reveals {
            // The next frame knows the new rows, and stops at the last one.
            self.first = parts.rows;
        }
        Ok(changed)
    }
}

/// A tag with the sign that removes it. Returns true for a click on the sign.
fn draw_chip(ui: &mut Ui, tag: &str, row: Rect, columns: i32) -> bool {
    let cell = ui.cell as f32;
    let look = look(ui, false);
    let area = ui.pill("", row.x, row, columns, look);
    let text = Rect {
        x: area.x + cell,
        width: area.width - 4.0 * cell,
        ..row
    };
    ui.label(tag, text, look.text);
    let sign = Rect {
        x: area.right() - 3.0 * cell,
        width: 3.0 * cell,
        ..area
    };
    let color = if ui.hovers(sign) {
        ui.theme.danger_border
    } else {
        ui.theme.muted
    };
    let place = Rect {
        x: sign.x + cell,
        width: cell,
        ..row
    };
    ui.label(REMOVE, place, color);
    ui.is_clicked(REMOVE_TAG, tag, sign)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tags_that_start_with_the_text_come_first() {
        let known = BTreeSet::from(["bug", "debug", "docs", "ui", "ui-old"]);
        let find = |text: &str, tags: &[&str]| {
            let tags: Vec<_> = tags.iter().map(|&tag| tag.to_owned()).collect();
            suggestions(text, &known, &tags)
        };
        assert_eq!(find("bu", &[]), (vec!["bug", "debug"], 1));
        assert_eq!(find("DO", &[]), (vec!["docs"], 1));
        assert_eq!(find("ebu", &[]), (vec!["debug"], 0));
        assert_eq!(find("ui", &[]), (vec!["ui", "ui-old"], 2));
        assert_eq!(find("ui", &["ui"]), (vec!["ui-old"], 1));
        assert_eq!(find("new", &[]), (vec![], 0));
        assert_eq!(find("", &[]), (vec![], 0));
    }

    #[test]
    fn a_row_has_two_tags_or_the_sign_for_more() {
        let fit = |tags: &[&str]| fit(tags, 27 * 6, 6, 4);
        assert_eq!(fit(&[]), [0; 0]);
        assert_eq!(fit(&["bug"]), [5]);
        assert_eq!(fit(&["bug", "input"]), [5, 7]);
        assert_eq!(fit(&["bug", "input", "ui"]), [5, 7]);
        assert_eq!(fit(&["accessibility", "sprint-1", "ui"]), [15]);
        // The first tag gets shorter, with or without the sign.
        let long = "a-very-long-name-of-one-tag";
        assert_eq!(fit(&[long]), [27]);
        assert_eq!(fit(&[long, "ui"]), [23]);
    }

    #[test]
    fn the_parts_break_into_rows() {
        let spots = flow([40, 50, 30, 200, 20].into_iter(), 100, 4);
        assert_eq!(spots, [(0, 0), (0, 44), (1, 0), (2, 0), (3, 0)]);
    }

    #[test]
    fn a_space_a_comma_or_enter_ends_a_tag() {
        let mut tags = vec!["ui".to_owned()];
        let mut text = "bug".to_owned();
        assert_eq!(take_tags(&mut text, &mut tags, false), Ok(false));
        assert_eq!((text.as_str(), tags.len()), ("bug", 1));
        text = "bug, docs  ui,spr".into();
        assert_eq!(take_tags(&mut text, &mut tags, false), Ok(true));
        assert_eq!(
            (text.as_str(), tags.join(" ")),
            ("spr", "bug docs ui".into())
        );
        assert_eq!(take_tags(&mut text, &mut tags, true), Ok(true));
        assert_eq!((text.as_str(), tags.len()), ("", 4));
        // The text stays if one of the tags is wrong.
        text = "new a.b ".into();
        assert_eq!(take_tags(&mut text, &mut tags, false), Err(TodoError::Tag));
        assert_eq!((text.as_str(), tags.len()), ("new a.b ", 4));
    }
}
