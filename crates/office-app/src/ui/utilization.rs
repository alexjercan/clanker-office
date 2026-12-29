//! How much of the computer the project uses: the meters, the disk, and the agents and jobs.

use office_core::utilization::{DiskUsage, ProcessOwner, ProcessUsage, UtilizationView};

use super::canvas::{Color, Rect};
use super::command::{is_narrow, scaled};
use super::computer::Place;
use super::controls::{ButtonKind, ListState, Scroll};
use super::prop::Frame;
use super::{GAP, Ui, columns};

const LEFT_PERCENT: f32 = 47.0;
const NARROW_LEFT_PERCENT: f32 = 44.0;
/// With less columns, the values are close together.
const WIDE_COLUMNS: i32 = 92;
const PROJECT: &str = "This project";
const OTHER: &str = "Other";
const CPU: &str = "CPU";
const RAM: &str = "RAM";
const GPU: &str = "GPU";
const VRAM: &str = "VRAM";
const DISK: &str = "Disk";
const PROCESSES: &str = "Processes";
const SCAN: &str = "Scan disk";
const UNAVAILABLE: &str = "Unavailable";
/// A value that nothing can tell.
const NOTHING: &str = "-";
/// The parts of the disk, in the order of `disk_parts`.
const DISK_PARTS: [&str; 5] = [
    "Build output",
    "Work copies",
    "Project files",
    "Printer files",
    "Office state",
];
/// The real value is larger.
const MORE: &str = ">";
/// A colored square before a name.
const MARK: i32 = 9;
const MARK_SPACE: i32 = 15;
/// The parts of a bar, and the space after each of them.
const BLOCK: i32 = 4;
const BLOCK_SPACE: i32 = 2;
/// Of the values beside a bar in a low window.
const VALUE_COLUMNS: i32 = 14;
const NARROW_VALUE_COLUMNS: i32 = 12;
const NAME_COLUMNS: i32 = 5;
/// The columns of the table, from its right end.
const TABLE: [(&str, i32, i32); 3] = [(CPU, 22, 4), (RAM, 12, 8), (GPU, 3, 4)];
const NARROW_TABLE: [(&str, i32, i32); 3] = [(CPU, 14, 4), (RAM, 6, 7), (GPU, 1, 4)];

const GIB: f64 = (1u64 << 30) as f64;
const MIB: f64 = (1u64 << 20) as f64;

fn size_text(bytes: u64) -> String {
    let bytes = bytes as f64;
    if bytes < 0.1 * GIB {
        format!("{:.0} MB", (bytes / MIB).ceil())
    } else {
        format!("{:.1} GB", bytes / GIB)
    }
}

fn percent_text(percent: f32) -> String {
    format!("{percent:.0}%")
}

fn share(part: f64, total: f64) -> f64 {
    if total > 0.0 {
        (part / total).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn disk_parts(disk: &DiskUsage) -> [u64; DISK_PARTS.len()] {
    [
        disk.build,
        disk.works,
        disk.project,
        disk.printer,
        disk.state,
    ]
}

/// A value of the complete computer, and the part of the project.
struct Meter {
    used: f64,
    total: f64,
    project: Option<f64>,
}

impl Meter {
    fn percent(used: Option<f32>, project: Option<f32>) -> Option<Self> {
        Some(Self {
            used: used?.into(),
            total: 100.0,
            project: project.map(Into::into),
        })
    }

    fn bytes(used: Option<u64>, total: Option<u64>, project: Option<u64>) -> Option<Self> {
        Some(Self {
            used: used? as f64,
            total: total? as f64,
            project: project.map(|bytes| bytes as f64),
        })
    }
}

#[derive(Clone, Copy)]
enum Unit {
    Percent,
    Bytes,
}

impl Unit {
    fn text(self, meter: &Meter) -> String {
        match self {
            Self::Percent => percent_text(meter.used as f32),
            Self::Bytes => format!("{:.1} / {:.0} GB", meter.used / GIB, meter.total / GIB),
        }
    }
}

/// The colors of the parts of the disk.
fn disk_colors(ui: &Ui) -> [Color; DISK_PARTS.len()] {
    let theme = &ui.theme;
    [
        theme.run_border,
        theme.ok_border,
        theme.diff_hunk,
        theme.danger_border,
        theme.text,
    ]
}

/// A colored square and a name.
fn draw_mark(ui: &mut Ui, name: &str, x: f32, y: f32, color: Color) -> f32 {
    let (size, space) = (scaled(ui, MARK), scaled(ui, MARK_SPACE));
    let line = ui.line as f32;
    ui.fill(
        Rect::new(x, y + ((line - size) / 2.0).trunc(), size, size),
        color,
    );
    let width = (columns(name) * ui.cell) as f32;
    let text = ui.theme.text;
    ui.label(name, Rect::new(x + space, y, width, line), text);
    x + space + width
}

/// The height of the left side in a low window: the meters, the disk and its parts.
fn low_height(ui: &Ui) -> i32 {
    const METERS: i32 = 4;
    let step = (ui.border / 2).max(1);
    let parts = DISK_PARTS.len() as i32;
    (METERS + 1) * (ui.line + 3 * step) + parts * (ui.line - step)
}

/// The height of the left side with each bar below its name.
fn high_height(ui: &Ui) -> i32 {
    const ROWS: i32 = 5;
    let step = (ui.border / 2).max(1);
    let parts = DISK_PARTS.len() as i32;
    ROWS * (2 * ui.line + 8 * step) + 5 * step + parts * ui.line
}

/// A text that ends at the right end of an area.
pub fn label_right(ui: &mut Ui, text: &str, area: Rect, color: Color) {
    let width = ((columns(text) * ui.cell) as f32).min(area.width);
    let x = area.right() - width;
    ui.label(text, Rect { x, width, ..area }, color);
}

/// The blocks of a part of a bar.
#[derive(Clone, Copy)]
enum Look {
    Full(Color),
    /// Nobody knows whose part it is.
    Hollow(Color),
}

/// A bar of blocks. Each part that is not empty has one block or more.
fn draw_bar(ui: &mut Ui, area: Rect, parts: &[(f64, Look)]) {
    ui.sunken(area, false);
    let unit = (ui.border / 2).max(1);
    let (block, step) = (BLOCK * unit, (BLOCK + BLOCK_SPACE) * unit);
    let inner = area.shrink((2 * ui.border) as f32);
    let count = (inner.width as i32 + BLOCK_SPACE * unit) / step;
    let mut at = 0;
    for (index, (share, look)) in parts.iter().enumerate() {
        if *share <= 0.0 {
            continue;
        }
        let after = parts[index + 1..].iter().filter(|(share, _)| *share > 0.0);
        let limit = count - after.count() as i32;
        let blocks = ((share * f64::from(count)).round() as i32).max(1);
        let end = (at + blocks).min(limit).max(at);
        for index in at..end {
            let x = inner.x as i32 + index * step;
            let area = Rect::new(x as f32, inner.y, block as f32, inner.height);
            match *look {
                Look::Full(color) => ui.fill(area, color),
                Look::Hollow(color) => {
                    let hole = ui.theme.input;
                    ui.fill(area, color);
                    ui.fill(area.shrink(unit as f32), hole);
                }
            }
        }
        at = end;
    }
}

#[derive(Clone, Debug, Default)]
pub struct Utilization {
    /// The first scan starts when the window opens.
    asked: bool,
    list: ListState,
    /// Of the left side, if the window is too low for it.
    scroll: Scroll,
}

/// The rows of the left side.
struct Column {
    x: f32,
    y: f32,
    width: f32,
    low: bool,
    /// Of the values beside a bar.
    value_columns: i32,
}

impl Column {
    /// A name with its value and a bar.
    fn row(&mut self, ui: &mut Ui, name: &str, value: Option<&str>, parts: &[(f64, Look)]) {
        let line = ui.line as f32;
        let step = (ui.border / 2).max(1) as f32;
        let row = Rect::new(self.x, self.y, self.width, line);
        let heading = ui.theme.heading;
        let color = if value.is_some() {
            ui.theme.text
        } else {
            ui.theme.muted
        };
        ui.label(name, row, heading);
        label_right(ui, value.unwrap_or(UNAVAILABLE), row, color);
        let bar = if self.low {
            let start = (NAME_COLUMNS * ui.cell) as f32;
            let width = self.width - start - ((self.value_columns + 1) * ui.cell) as f32;
            Rect::new(
                self.x + start,
                self.y + 2.0 * step,
                width,
                line - 4.0 * step,
            )
        } else {
            let y = self.y + line + step;
            Rect::new(self.x, y, self.width, line - 2.0 * step)
        };
        draw_bar(ui, bar, parts);
        self.y = if self.low {
            self.y + line + 3.0 * step
        } else {
            bar.bottom() + 9.0 * step
        };
    }

    fn meter(&mut self, ui: &mut Ui, name: &str, meter: Option<&Meter>, unit: Unit) {
        let Some(meter) = meter else {
            return self.row(ui, name, None, &[]);
        };
        let value = unit.text(meter);
        let Some(project) = meter.project else {
            let unknown = Look::Hollow(ui.theme.text);
            let parts = [(share(meter.used, meter.total), unknown)];
            return self.row(ui, name, Some(&value), &parts);
        };
        let project = project.min(meter.used);
        let (own, other) = (ui.theme.ok_border, ui.theme.muted);
        let parts = [
            (share(project, meter.total), Look::Full(own)),
            (share(meter.used - project, meter.total), Look::Full(other)),
        ];
        self.row(ui, name, Some(&value), &parts);
    }

    fn disk(&mut self, ui: &mut Ui, disk: Option<&DiskUsage>) {
        let step = (ui.border / 2).max(1) as f32;
        let colors = disk_colors(ui);
        let mark = if disk.is_some_and(|disk| disk.partial) {
            MORE
        } else {
            ""
        };
        self.y += if self.low { 2.0 } else { 8.0 } * step;
        let value = disk.map_or_else(
            || NOTHING.to_owned(),
            |disk| format!("{mark}{}", size_text(disk.total())),
        );
        let sizes = disk.map(disk_parts);
        let total = disk.map_or(0, DiskUsage::total) as f64;
        let bytes = sizes.unwrap_or_default();
        let shares = bytes.map(|bytes| share(bytes as f64, total));
        let parts: Vec<_> = shares.into_iter().zip(colors.map(Look::Full)).collect();
        self.row(ui, DISK, Some(&value), &parts);
        self.y -= if self.low { 2.0 } else { 3.0 } * step;
        let height = ui.line as f32 - if self.low { step } else { 0.0 };
        for (index, name) in DISK_PARTS.into_iter().enumerate() {
            draw_mark(ui, name, self.x, self.y, colors[index]);
            let value = sizes.map_or_else(|| NOTHING.to_owned(), |sizes| size_text(sizes[index]));
            let row = Rect::new(self.x, self.y, self.width, ui.line as f32);
            let muted = ui.theme.muted;
            label_right(ui, &value, row, muted);
            self.y += height;
        }
    }
}

/// The agents and jobs with their names, and the busiest first.
fn processes(place: &Place, view: &UtilizationView) -> Vec<(String, ProcessUsage)> {
    let jobs = place.floor.rack_jobs();
    let commands = place.floor.rack_commands().unwrap_or_default();
    let name = |owner| match owner {
        ProcessOwner::Agent(agent) => Some(place.view.agent(agent)?.summary.name.clone()),
        ProcessOwner::Job(key) => {
            // A job can end before the next numbers.
            let job = jobs.iter().find(|job| job.key == key)?;
            let mut commands = commands.iter().map(|row| &row.command);
            let command = commands.find(|command| Some(command.id) == job.command_id);
            Some(
                command
                    .map_or(&job.description, |command| &command.name)
                    .clone(),
            )
        }
    };
    let named = |process: &ProcessUsage| Some((name(process.owner)?, *process));
    let mut rows: Vec<_> = view.processes.iter().filter_map(named).collect();
    let cpu = |process: &ProcessUsage| process.usage.cpu.unwrap_or_default();
    rows.sort_by(|(_, left), (_, right)| cpu(right).total_cmp(&cpu(left)));
    rows
}

impl Utilization {
    pub fn update(&mut self, ui: &mut Ui, frame: Frame) {
        let Frame {
            place,
            header,
            body,
            ..
        } = frame;
        let view = place.floor.utilization();
        if !std::mem::replace(&mut self.asked, true) && !view.scanning {
            place.floor.scan_disk();
        }
        let mut right = header.right();
        let scan = ui.from_right(&mut right, header.y, SCAN);
        if ui.button(SCAN, "", scan, !view.scanning, ButtonKind::Plain) {
            place.floor.scan_disk();
        }
        let y = header.y + ((header.height - ui.line as f32) / 2.0).trunc();
        let (own, other) = (ui.theme.ok_border, ui.theme.muted);
        let end = draw_mark(ui, PROJECT, header.x, y, own);
        draw_mark(ui, OTHER, end + 2.0 * ui.cell as f32, y, other);

        let narrow = is_narrow(ui, body, WIDE_COLUMNS);
        let (percent, value_columns) = if narrow {
            (NARROW_LEFT_PERCENT, NARROW_VALUE_COLUMNS)
        } else {
            (LEFT_PERCENT, VALUE_COLUMNS)
        };
        let width = (body.width * percent / 100.0).trunc();
        let low = body.height < high_height(ui) as f32;
        let content = if low { low_height(ui) } else { 0 };
        let area = Rect { width, ..body };
        let left = ui.pane(area, content, &mut self.scroll);
        // The edge of a glyph can be one pixel after its cell.
        let width_of_text = left.width + ui.border as f32;
        ui.begin_clip(Rect {
            width: width_of_text,
            ..left
        });
        let mut column = Column {
            x: left.x,
            y: left.y - self.scroll.offset as f32,
            width: left.width,
            low,
            value_columns,
        };
        let (host, project) = (view.host, view.project);
        let cpu = Meter::percent(host.cpu, project.cpu);
        let memory = Meter::bytes(host.memory, view.memory_total, project.memory);
        let gpu = Meter::percent(host.gpu, project.gpu);
        let gpu_memory = Meter::bytes(host.gpu_memory, view.gpu_memory_total, project.gpu_memory);
        column.meter(ui, CPU, cpu.as_ref(), Unit::Percent);
        column.meter(ui, RAM, memory.as_ref(), Unit::Bytes);
        column.meter(ui, GPU, gpu.as_ref(), Unit::Percent);
        column.meter(ui, VRAM, gpu_memory.as_ref(), Unit::Bytes);
        column.disk(ui, view.disk.as_ref());
        ui.end_clip();
        let x = body.x + width + (2 * GAP) as f32;
        let area = Rect::new(x, body.y, body.right() - x, body.height);
        let table = if narrow { NARROW_TABLE } else { TABLE };
        self.draw_processes(ui, &processes(place, &view), table, area);
    }

    fn draw_processes(
        &mut self,
        ui: &mut Ui,
        rows: &[(String, ProcessUsage)],
        table: [(&str, i32, i32); 3],
        area: Rect,
    ) {
        let line = ui.line as f32;
        let cell = ui.cell as f32;
        let (heading, muted, text) = (ui.theme.heading, ui.theme.muted, ui.theme.text);
        let title = Rect {
            height: line,
            ..area
        };
        ui.label(PROCESSES, title, heading);
        let top = line + ui.border as f32 * 1.5;
        let area = Rect::new(area.x, area.y + top, area.width, area.height - top);
        let height = ui.line + 3 * ui.border;
        let list = ui.high_list(area, rows.len(), height, false, &mut self.list);
        let row = list.row(list.first);
        // The place of a column in a row, and its width.
        let part = |row: Rect, from_right: i32, columns: i32| Rect {
            x: row.right() - (from_right + columns) as f32 * cell,
            width: columns as f32 * cell,
            ..row
        };
        for (name, from_right, columns) in table {
            let place = part(row, from_right, columns);
            label_right(
                ui,
                name,
                Rect {
                    y: title.y,
                    height: line,
                    ..place
                },
                muted,
            );
        }
        for index in list.first..list.end.min(rows.len()) {
            let (name, process) = &rows[index];
            let usage = process.usage;
            let mark = if process.partial { MORE } else { "" };
            let row = list.row(index);
            let values = [
                usage.cpu.map(percent_text),
                usage
                    .memory
                    .map(|bytes| format!("{mark}{}", size_text(bytes))),
                usage.gpu.map(percent_text),
            ];
            for ((_, from_right, columns), value) in table.into_iter().zip(values) {
                let place = part(row, from_right, columns);
                let color = if value.is_some() { text } else { muted };
                label_right(ui, value.as_deref().unwrap_or(NOTHING), place, color);
            }
            let (_, from_right, columns) = table[0];
            let end = part(row, from_right, columns).x;
            let area = Rect {
                x: row.x + cell,
                width: end - row.x - 2.0 * cell,
                ..row
            };
            ui.label(name, area, text);
            draw_separator(ui, row, index + 1 == rows.len());
        }
    }
}

/// A thin line below a row. The last row has none.
pub fn draw_separator(ui: &mut Ui, row: Rect, is_last: bool) {
    if !is_last {
        let height = (ui.border / 2).max(1) as f32;
        let y = row.bottom() - height;
        let color = ui.theme.border;
        ui.fill(Rect { y, height, ..row }, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_shares_are_short() {
        assert_eq!(size_text(0), "0 MB");
        assert_eq!(size_text(3 << 20), "3 MB");
        assert_eq!(size_text(3 << 29), "1.5 GB");
        assert_eq!(percent_text(45.6), "46%");
        let meter = Meter::percent(Some(52.0), None).unwrap();
        assert_eq!(Unit::Percent.text(&meter), "52%");
        let meter = Meter::bytes(Some(17 << 30), Some(31 << 30), None).unwrap();
        assert_eq!(Unit::Bytes.text(&meter), "17.0 / 31 GB");
        assert!(Meter::bytes(Some(1), None, None).is_none());
        assert_eq!(share(1.0, 0.0), 0.0);
    }
}
