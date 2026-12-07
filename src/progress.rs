use std::io::{self, Write};

use gilt::console::Console;
use gilt::progress::{
    Progress, ProgressColumn, Task, TaskId, TaskProgressColumn, TextColumn, TimeRemainingColumn,
};
use gilt::style::Style;
use gilt::text::Text;

use crate::logger::progress_enabled;

/// Cells in the bar. Gilt's own bar glyph is a one-pixel rule and is not
/// configurable, so this column draws full blocks instead.
/// Ceiling: whole cells only, no partial block. Half-blocks would smooth the
/// edge if the steps become visible.
const BAR_CELLS: usize = 40;
const FILL: &str = "rgb(31,111,106)";
const TRACK: &str = "rgb(28,51,50)";

/// `100%`, `-:--:--`, and the three spaces gilt inserts between four columns.
/// An ETA of ten hours or more is one column wider than `-:--:--`.
const FIXED_COLS: usize = 4 + 7 + 3;

/// `█` is ambiguous-width. A terminal that draws it wide wraps the line, and
/// the one-line erase then misses the bar.
const BLOCK_COLS: usize = 2;

/// Columns kept for the folder name before the bar grows. Spare columns past
/// the 40-cell ceiling come back to the name.
const LABEL_FLOOR: usize = 16;

const ELLIPSIS: char = '…';

fn filled_cells(completed: f64, total: f64, cells: usize) -> usize {
    if total <= 0.0 || cells == 0 {
        return 0;
    }
    let ratio = (completed / total).clamp(0.0, 1.0);
    (ratio * cells as f64).round() as usize
}

fn render_bar(completed: f64, total: f64, cells: usize) -> Text {
    let filled = filled_cells(completed, total, cells);
    let mut text = Text::empty();
    if filled > 0 {
        text.append_str(&"█".repeat(filled), Some(Style::parse(FILL)));
    }
    let rest = cells - filled;
    if rest > 0 {
        text.append_str(&"█".repeat(rest), Some(Style::parse(TRACK)));
    }
    text
}

struct ThickBar {
    cells: usize,
}

impl ProgressColumn for ThickBar {
    fn render(&self, task: &Task) -> Text {
        render_bar(task.completed, task.total.unwrap_or(0.0), self.cells)
    }
}

fn columns(bar_cells: usize) -> Vec<Box<dyn ProgressColumn>> {
    vec![
        Box::new(TextColumn::new("{task.description}")),
        Box::new(ThickBar { cells: bar_cells }),
        Box::new(TaskProgressColumn::default()),
        Box::new(TimeRemainingColumn::default()),
    ]
}

struct LineBudget {
    label_cols: usize,
    bar_cells: usize,
}

/// A line that fills the last column makes the terminal wrap, so budget one
/// column less than `width`. Below [`FIXED_COLS`] the percentage and the ETA
/// already overflow; the bar and the label are then empty.
fn line_budget(width: usize) -> LineBudget {
    let room = width.saturating_sub(1).saturating_sub(FIXED_COLS);
    let label_floor = room.min(LABEL_FLOOR);
    let bar_cells = ((room - label_floor) / BLOCK_COLS).min(BAR_CELLS);
    LineBudget {
        label_cols: room - bar_cells * BLOCK_COLS,
        bar_cells,
    }
}

fn fit_label(message: &str, cols: usize) -> String {
    if cols == 0 || message.is_empty() {
        return String::new();
    }
    if gilt::cells::cell_len(message) <= cols {
        return message.to_string();
    }
    let ellipsis_w = gilt::cells::get_character_cell_size(ELLIPSIS).max(1);
    if cols < ellipsis_w {
        return String::new();
    }
    let budget = cols - ellipsis_w;
    let mut out = String::new();
    let mut used = 0;
    for ch in message.chars() {
        let w = gilt::cells::get_character_cell_size(ch);
        if used + w > budget {
            break;
        }
        out.push(ch);
        used += w;
    }
    out.push(ELLIPSIS);
    out
}

/// Gilt progress bar that turns into a no-op when there is nothing to show
/// or the terminal is busy with verbose logs.
pub struct Bar {
    inner: Option<(Progress, TaskId)>,
    label_cols: usize,
}

impl Bar {
    pub fn new(description: &str, total: usize) -> Self {
        if total == 0 || !progress_enabled() {
            return Bar {
                inner: None,
                label_cols: 0,
            };
        }

        let console = Console::builder().markup(true).build();
        let budget = line_budget(console.width());
        let description = fit_label(description, budget.label_cols);
        let mut progress = Progress::new(columns(budget.bar_cells)).with_console(console);
        let task = progress.add_task(&description, Some(total as f64), true);
        progress.start();
        Bar {
            inner: Some((progress, task)),
            label_cols: budget.label_cols,
        }
    }

    pub fn set_message(&mut self, message: &str) {
        if let Some((progress, task)) = &mut self.inner {
            let label = fit_label(message, self.label_cols);
            progress.update(*task, None, None, None, Some(&label), None, None);
        }
    }

    pub fn inc(&mut self) {
        if let Some((progress, task)) = &mut self.inner {
            progress.advance(*task, 1.0);
        }
    }

    pub fn finish(&mut self) {
        if let Some((mut progress, _)) = self.inner.take() {
            // The refresh thread only draws at 10 Hz, so a fast export would
            // otherwise stop before any frame and leave nothing to clear.
            progress.refresh();
            // Transient stop uses restore_cursor, which moves up before
            // erasing. The cursor is on the bar line, so that clears the line
            // above and the summary prints there. A normal stop leaves the
            // cursor on the following line.
            progress.stop();
            let mut out = io::stdout().lock();
            let _ = out.write_all(b"\x1b[1A\r\x1b[2K");
            let _ = out.flush();
        }
    }
}

impl Drop for Bar {
    fn drop(&mut self) {
        self.finish();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn occupied(budget: &LineBudget) -> usize {
        budget.label_cols + budget.bar_cells * BLOCK_COLS + FIXED_COLS
    }

    #[test]
    fn bar_cells_cover_empty_half_and_full() {
        assert_eq!(filled_cells(0.0, 10.0, BAR_CELLS), 0);
        assert_eq!(filled_cells(5.0, 10.0, BAR_CELLS), BAR_CELLS / 2);
        assert_eq!(filled_cells(10.0, 10.0, BAR_CELLS), BAR_CELLS);

        let half = render_bar(5.0, 10.0, BAR_CELLS);
        assert_eq!(half.plain().chars().count(), BAR_CELLS);
        assert_eq!(half.spans.len(), 2);
        assert_eq!(half.spans[0].end - half.spans[0].start, BAR_CELLS / 2);
        assert_eq!(half.spans[0].style, Style::parse(FILL));
        assert_eq!(half.spans[1].style, Style::parse(TRACK));
    }

    #[test]
    fn line_fits_terminal_width() {
        let wide = line_budget(80);
        let narrow = line_budget(40);
        assert!(wide.bar_cells <= BAR_CELLS);
        assert!(narrow.bar_cells < wide.bar_cells);
        assert!(occupied(&wide) <= 80);
        assert!(occupied(&narrow) <= 40);

        let long = "Archive / Clients / 2024 / a-very-long-folder-name";
        let fitted = fit_label(long, wide.label_cols);
        assert!(fitted.ends_with(ELLIPSIS));
        assert!(gilt::cells::cell_len(&fitted) <= wide.label_cols);
        assert_eq!(fit_label("Inbox", wide.label_cols), "Inbox");
    }
}
