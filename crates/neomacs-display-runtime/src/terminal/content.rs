//! Terminal content extraction — snapshot of terminal state for rendering.
//!
//! Each frame, the render thread extracts a `TerminalContent` from the
//! `rio_vt::crosswords::Crosswords` and converts cells to rendering
//! primitives.
//!
//! Colors stay in the terminal's own [`AnsiColor`] space here.  The default
//! foreground/background are theme properties of the *frame*, not of the
//! terminal, so they are resolved at paint time in
//! `render_thread::media::expand_terminal_cells` — resolving them during
//! extraction would freeze the terminal on a palette captured before the
//! frame was even built.

use super::colors;
use crate::core::types::Color;
use rio_vt::config::colors::{AnsiColor, NamedColor};
use rio_vt::crosswords::pos::{Column, Line, Pos};
use rio_vt::crosswords::square::{ContentTag, Square, Wide};
use rio_vt::crosswords::style::{Style, StyleFlags as CellFlags};
use rio_vt::crosswords::{Crosswords, Mode};
use rio_vt::event::EventListener;

/// A single cell ready for GPU rendering.
#[derive(Debug, Clone)]
pub struct RenderCell {
    /// Grid column (0-based).
    pub col: usize,
    /// Grid row (0-based, 0 = top of visible area).
    pub row: usize,
    /// Character to display (space for empty cells).
    pub c: char,
    /// Zero-width marks belonging to `c` (combining accents, ZWJ sequences,
    /// variation selectors).  `None` for the common single-codepoint cell.
    pub composed: Option<Box<str>>,
    /// Width in cells: 2 for double-width characters (CJK, emoji
    /// presentation).  The trailing spacer cell of such a character is not
    /// emitted at all.
    pub width_cells: u8,
    /// Foreground color in terminal color space.
    pub fg: AnsiColor,
    /// Background color in terminal color space.
    pub bg: AnsiColor,
    /// Cell flags (bold, italic, underline, etc.).
    pub flags: CellFlags,
}

/// Cursor state for rendering.
#[derive(Debug, Clone)]
pub struct RenderCursor {
    pub col: usize,
    pub row: usize,
    pub visible: bool,
}

/// Snapshot of terminal state for one frame.
#[derive(Debug, Clone)]
pub struct TerminalContent {
    /// All visible cells.
    pub cells: Vec<RenderCell>,
    /// Grid dimensions (columns x rows).
    pub cols: usize,
    pub rows: usize,
    /// Cursor info.
    pub cursor: RenderCursor,
    /// The 16 ANSI colors this terminal draws palette indices with.
    pub palette: [Color; 16],
}

/// Resolve a square's fg color, bg color, and style flags. Squares store a
/// packed style id (or a bg-only fast path) rather than inline colors, so
/// the per-grid style table is consulted for full styling.
fn square_style(square: &Square, styles: &[Style]) -> (AnsiColor, AnsiColor, CellFlags) {
    match square.content_tag() {
        ContentTag::Codepoint => {
            let style = styles
                .get(square.style_id() as usize)
                .copied()
                .unwrap_or_default();
            (style.fg, style.bg, style.flags)
        }
        ContentTag::BgPalette => (
            AnsiColor::Named(NamedColor::Foreground),
            AnsiColor::Indexed(square.bg_palette_index()),
            CellFlags::empty(),
        ),
        ContentTag::BgRgb => {
            let (r, g, b) = square.bg_rgb();
            (
                AnsiColor::Named(NamedColor::Foreground),
                AnsiColor::Spec(rio_vt::config::colors::ColorRgb { r, g, b }),
                CellFlags::empty(),
            )
        }
    }
}

impl TerminalContent {
    /// Extract renderable content from a rio-vt terminal.
    pub fn from_term<T: EventListener>(term: &Crosswords<T>) -> Self {
        let num_cols = term.columns();
        let num_lines = term.screen_lines();
        let styles = term.grid.styles();

        let mut cells = Vec::with_capacity(num_cols * num_lines);

        for row_idx in 0..num_lines {
            let line = Line(row_idx as i32);
            let row = &term.grid[line];
            for col_idx in 0..num_cols {
                let square = &row[Column(col_idx)];

                let width_cells = match square.wide() {
                    // The trailing half of a double-width character: the
                    // leading cell already carries the glyph and both columns.
                    Wide::Spacer | Wide::LeadingSpacer => continue,
                    Wide::Wide => 2,
                    Wide::Narrow => 1,
                };

                let (sq_fg, sq_bg, flags) = square_style(square, styles);

                // A background-only square reuses the codepoint bits for its
                // color, so reading `Square::c` there would invent a character
                // (often a control codepoint that renders as nothing).
                let is_text = matches!(square.content_tag(), ContentTag::Codepoint);
                let (c, composed) = if is_text {
                    let text: String = term
                        .grid
                        .cell_text(Pos::new(line, Column(col_idx)))
                        .collect();
                    let mut chars = text.chars();
                    let base = match chars.next() {
                        Some('\0') | None => ' ',
                        Some(base) => base,
                    };
                    let marks: String = chars.collect();
                    // The renderer substitutes `composed` for `char` when it
                    // looks the glyph up, so the cluster has to carry the base
                    // codepoint as well; marks alone would draw a floating
                    // accent and drop the letter.
                    let composed = if marks.is_empty() {
                        None
                    } else {
                        let mut cluster = String::with_capacity(base.len_utf8() + marks.len());
                        cluster.push(base);
                        cluster.push_str(&marks);
                        Some(cluster.into_boxed_str())
                    };
                    (base, composed)
                } else {
                    (' ', None)
                };

                cells.push(RenderCell {
                    col: col_idx,
                    row: row_idx,
                    c,
                    composed,
                    width_cells,
                    fg: sq_fg,
                    bg: sq_bg,
                    flags,
                });
            }
        }

        let cursor_pos = term.cursor().pos;
        let cursor = RenderCursor {
            col: cursor_pos.col.0,
            row: cursor_pos.row.0.max(0) as usize,
            visible: term.mode().contains(Mode::SHOW_CURSOR),
        };

        TerminalContent {
            cells,
            cols: num_cols,
            rows: num_lines,
            cursor,
            palette: *colors::DEFAULT_PALETTE,
        }
    }
}

/// Extract text from a terminal grid region as a String.
pub fn extract_text<T: EventListener>(
    term: &Crosswords<T>,
    start_row: usize,
    start_col: usize,
    end_row: usize,
    end_col: usize,
) -> String {
    let num_cols = term.columns();
    let num_lines = term.screen_lines();
    let mut text = String::new();

    for row in start_row..=end_row {
        let col_start = if row == start_row { start_col } else { 0 };
        let col_end = if row == end_row {
            end_col
        } else {
            num_cols.saturating_sub(1)
        };

        if row < num_lines {
            let line = Line(row as i32);
            for col in col_start..=col_end {
                if col < num_cols {
                    let square = &term.grid[line][Column(col)];
                    if matches!(square.wide(), Wide::Spacer | Wide::LeadingSpacer) {
                        continue;
                    }
                    if !matches!(square.content_tag(), ContentTag::Codepoint) {
                        text.push(' ');
                        continue;
                    }
                    text.extend(term.grid.cell_text(Pos::new(line, Column(col))));
                }
            }
        }
        if row < end_row {
            text.push('\n');
        }
    }

    // Trim trailing whitespace per line
    text.lines()
        .map(|l| l.trim_end())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
#[path = "content/tests/content_test.rs"]
mod tests;
