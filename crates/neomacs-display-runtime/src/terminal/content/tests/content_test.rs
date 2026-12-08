use super::*;

#[test]
fn test_render_cell_creation() {
    let cell = RenderCell {
        col: 0,
        row: 0,
        c: 'A',
        composed: None,
        width_cells: 1,
        fg: AnsiColor::Named(NamedColor::Foreground),
        bg: AnsiColor::Named(NamedColor::Background),
        flags: CellFlags::empty(),
    };
    assert_eq!(cell.c, 'A');
    assert_eq!(cell.col, 0);
    assert_eq!(cell.width_cells, 1);
    assert!(cell.composed.is_none());
}

#[test]
fn test_terminal_content_default() {
    let content = TerminalContent {
        cells: vec![],
        cols: 80,
        rows: 24,
        cursor: RenderCursor {
            col: 0,
            row: 0,
            visible: true,
        },
        palette: *crate::terminal::colors::DEFAULT_PALETTE,
    };
    assert_eq!(content.cols, 80);
    assert_eq!(content.rows, 24);
    assert!(content.cursor.visible);
    // A content snapshot taken without a theme palette keeps xterm's colors.
    assert_eq!(content.palette, *crate::terminal::colors::DEFAULT_PALETTE);
}

#[test]
fn test_wide_cell_reports_two_columns() {
    let cell = RenderCell {
        col: 0,
        row: 0,
        c: '你',
        composed: None,
        width_cells: 2,
        fg: AnsiColor::Named(NamedColor::Foreground),
        bg: AnsiColor::Named(NamedColor::Background),
        flags: CellFlags::empty(),
    };
    assert_eq!(cell.width_cells, 2);
}
