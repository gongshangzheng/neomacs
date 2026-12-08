//! Color conversion from rio-vt colors to neomacs Color.

use crate::core::types::Color;
use neomacs_display_protocol::xterm_256_rgb;
use rio_vt::config::colors::{AnsiColor, NamedColor};

/// xterm's extended colors: the 6x6x6 color cube (16-231) followed by the
/// 24-step gray ramp (232-255), stored from index 16 upwards.  These are fixed
/// by the terminal protocol, so no theme can change them.
static EXTENDED: std::sync::LazyLock<[Color; 240]> = std::sync::LazyLock::new(|| {
    std::array::from_fn(|offset| {
        let (red, green, blue) = xterm_256_rgb(offset as u8 + 16);
        Color::from_u8(red, green, blue, 255)
    })
});

/// The 16 ANSI colors used until a theme supplies its own: xterm's 0-15.
pub static DEFAULT_PALETTE: std::sync::LazyLock<[Color; 16]> = std::sync::LazyLock::new(|| {
    std::array::from_fn(|index| {
        let (red, green, blue) = xterm_256_rgb(index as u8);
        Color::from_u8(red, green, blue, 255)
    })
});

/// Convert a rio-vt AnsiColor to a neomacs Color.
///
/// `palette` holds the 16 ANSI colors the terminal should draw, `default_fg`
/// and `default_bg` resolve the terminal-default slots.
pub fn resolve(
    color: &AnsiColor,
    palette: &[Color; 16],
    default_fg: &Color,
    default_bg: &Color,
) -> Color {
    match color {
        // 0-15 are the palette the theme owns.  `Named` (SGR 30-37/90-97) and
        // `Indexed` (SGR 38;5;N) both name these, so they must agree.
        AnsiColor::Indexed(index) if (*index as usize) < palette.len() => palette[*index as usize],
        AnsiColor::Indexed(index) => EXTENDED[*index as usize - palette.len()],
        AnsiColor::Named(named) => named_to_color(*named, palette, default_fg, default_bg),
        AnsiColor::Spec(rgb) => Color::new(
            rgb.r as f32 / 255.0,
            rgb.g as f32 / 255.0,
            rgb.b as f32 / 255.0,
            1.0,
        ),
    }
}

/// Convert a named ANSI color to neomacs Color.
fn named_to_color(
    named: NamedColor,
    palette: &[Color; 16],
    default_fg: &Color,
    default_bg: &Color,
) -> Color {
    match named {
        NamedColor::Foreground => *default_fg,
        NamedColor::Background => *default_bg,
        NamedColor::Cursor => *default_fg,
        NamedColor::Black => palette[0],
        NamedColor::Red => palette[1],
        NamedColor::Green => palette[2],
        NamedColor::Yellow => palette[3],
        NamedColor::Blue => palette[4],
        NamedColor::Magenta => palette[5],
        NamedColor::Cyan => palette[6],
        NamedColor::White => palette[7],
        NamedColor::LightBlack => palette[8],
        NamedColor::LightRed => palette[9],
        NamedColor::LightGreen => palette[10],
        NamedColor::LightYellow => palette[11],
        NamedColor::LightBlue => palette[12],
        NamedColor::LightMagenta => palette[13],
        NamedColor::LightCyan => palette[14],
        NamedColor::LightWhite => palette[15],
        _ => *default_fg,
    }
}

#[cfg(test)]
#[path = "colors/tests/colors_test.rs"]
mod tests;
