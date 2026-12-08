//! Synthetic geometry for terminal tiling characters.
//!
//! A terminal cell is one font advance wide, but a font's box-drawing and block
//! glyphs are drawn inside its own ink box: `│` is 12 px tall in a 15 px row, and
//! `┼` may come from a fallback symbol font whose cross has nothing to do with the
//! terminal font's line weight. Both break tiling, so these characters are drawn
//! as rectangles instead — the approach Ghostty and kitty take.
//!
//! Geometry is expressed in cell-relative fractions so the tests can assert shape
//! coverage without pixel math; the caller maps the fractions onto the cell rect.

/// One filled rectangle, in fractions of the cell (0..1 on both axes).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Segment {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Alpha multiplier on top of the cell's foreground alpha (shade patterns).
    pub alpha: f32,
}

const fn rect(x: f32, y: f32, w: f32, h: f32) -> Segment {
    Segment {
        x,
        y,
        w,
        h,
        alpha: 1.0,
    }
}

const fn shade(alpha: f32) -> Segment {
    Segment {
        x: 0.0,
        y: 0.0,
        w: 1.0,
        h: 1.0,
        alpha,
    }
}

/// Stroke thickness as a fraction of the cell height. Light lines land on 2
/// physical pixels at a 15 px row height on a 2x backing store.
const T: f32 = 0.12;
/// Half of [`T`]; the centre of a light stroke sits this far from 0.5.
const H: f32 = T / 2.0;
/// The same stroke expressed as a span that reaches from the centre to an edge.
const SPAN: f32 = 0.5 + H;
/// Start of a stroke that reaches back to the cell's origin.
const START: f32 = 0.5 - H;

// Light single-line shapes (U+2500, U+2502, U+250C..U+253C): the ones every TUI
// border uses. Heavy, double, dashed, arc and diagonal variants stay with the
// font, which at least draws something recognisable.
const HL: [Segment; 1] = [rect(0.0, START, 1.0, T)];
const VL: [Segment; 1] = [rect(START, 0.0, T, 1.0)];
const TOP_LEFT: [Segment; 2] = [rect(START, START, SPAN, T), rect(START, START, T, SPAN)];
const TOP_RIGHT: [Segment; 2] = [rect(0.0, START, SPAN, T), rect(START, START, T, SPAN)];
const BOTTOM_LEFT: [Segment; 2] = [rect(START, START, SPAN, T), rect(START, 0.0, T, SPAN)];
const BOTTOM_RIGHT: [Segment; 2] = [rect(0.0, START, SPAN, T), rect(START, 0.0, T, SPAN)];
const TEE_RIGHT: [Segment; 2] = [rect(START, 0.0, T, 1.0), rect(START, START, SPAN, T)];
const TEE_LEFT: [Segment; 2] = [rect(START, 0.0, T, 1.0), rect(0.0, START, SPAN, T)];
const TEE_DOWN: [Segment; 2] = [rect(0.0, START, 1.0, T), rect(START, START, T, SPAN)];
const TEE_UP: [Segment; 2] = [rect(0.0, START, 1.0, T), rect(START, 0.0, T, SPAN)];
const CROSS: [Segment; 2] = [rect(0.0, START, 1.0, T), rect(START, 0.0, T, 1.0)];

// Block elements (U+2580..U+259F).
const UPPER_HALF: [Segment; 1] = [rect(0.0, 0.0, 1.0, 0.5)];
const LOWER_HALF: [Segment; 1] = [rect(0.0, 0.5, 1.0, 0.5)];
const FULL: [Segment; 1] = [rect(0.0, 0.0, 1.0, 1.0)];
const LEFT_HALF: [Segment; 1] = [rect(0.0, 0.0, 0.5, 1.0)];
const RIGHT_HALF: [Segment; 1] = [rect(0.5, 0.0, 0.5, 1.0)];
const UPPER_EIGHTH: [Segment; 1] = [rect(0.0, 0.0, 1.0, 0.125)];
const RIGHT_EIGHTH: [Segment; 1] = [rect(0.875, 0.0, 0.125, 1.0)];
const SHADE_LIGHT: [Segment; 1] = [shade(0.22)];
const SHADE_MEDIUM: [Segment; 1] = [shade(0.45)];
const SHADE_DARK: [Segment; 1] = [shade(0.7)];
const QUADRANT_TL: [Segment; 1] = [rect(0.0, 0.0, 0.5, 0.5)];
const QUADRANT_TR: [Segment; 1] = [rect(0.5, 0.0, 0.5, 0.5)];
const QUADRANT_BL: [Segment; 1] = [rect(0.0, 0.5, 0.5, 0.5)];
const QUADRANT_BR: [Segment; 1] = [rect(0.5, 0.5, 0.5, 0.5)];

/// Lower `n`/8ths of the cell, for `▁`..`▇`.
const fn lower_eighths(n: u8) -> [Segment; 1] {
    let h = n as f32 / 8.0;
    [rect(0.0, 1.0 - h, 1.0, h)]
}

/// Left `n`/8ths of the cell, for `▏`..`▉`.
const fn left_eighths(n: u8) -> [Segment; 1] {
    let w = n as f32 / 8.0;
    [rect(0.0, 0.0, w, 1.0)]
}

/// Geometry for a character this module draws itself, or `None` to let the
/// font draw it.
pub(super) fn segments(c: char) -> Option<&'static [Segment]> {
    let segments: &'static [Segment] = match c {
        // Light single-line box drawing.
        '\u{2500}' => &HL,
        '\u{2502}' => &VL,
        '\u{250C}' => &TOP_LEFT,
        '\u{2510}' => &TOP_RIGHT,
        '\u{2514}' => &BOTTOM_LEFT,
        '\u{2518}' => &BOTTOM_RIGHT,
        '\u{251C}' => &TEE_RIGHT,
        '\u{2524}' => &TEE_LEFT,
        '\u{252C}' => &TEE_DOWN,
        '\u{2534}' => &TEE_UP,
        '\u{253C}' => &CROSS,

        // Block elements.
        '\u{2580}' => &UPPER_HALF,
        '\u{2581}' => &LOWER_EIGHTHS_1,
        '\u{2582}' => &LOWER_EIGHTHS_2,
        '\u{2583}' => &LOWER_EIGHTHS_3,
        '\u{2584}' => &LOWER_HALF,
        '\u{2585}' => &LOWER_EIGHTHS_5,
        '\u{2586}' => &LOWER_EIGHTHS_6,
        '\u{2587}' => &LOWER_EIGHTHS_7,
        '\u{2588}' => &FULL,
        '\u{2589}' => &LEFT_EIGHTHS_7,
        '\u{258A}' => &LEFT_EIGHTHS_6,
        '\u{258B}' => &LEFT_EIGHTHS_5,
        '\u{258C}' => &LEFT_HALF,
        '\u{258D}' => &LEFT_EIGHTHS_3,
        '\u{258E}' => &LEFT_EIGHTHS_2,
        '\u{258F}' => &LEFT_EIGHTHS_1,
        '\u{2590}' => &RIGHT_HALF,
        '\u{2591}' => &SHADE_LIGHT,
        '\u{2592}' => &SHADE_MEDIUM,
        '\u{2593}' => &SHADE_DARK,
        '\u{2594}' => &UPPER_EIGHTH,
        '\u{2595}' => &RIGHT_EIGHTH,
        '\u{2596}' => &QUADRANT_BL,
        '\u{2597}' => &QUADRANT_BR,
        '\u{2598}' => &QUADRANT_TL,
        '\u{2599}' => &QUADRANTS_TL_BL_BR,
        '\u{259A}' => &QUADRANTS_TL_BR,
        '\u{259B}' => &QUADRANTS_TL_TR_BL,
        '\u{259C}' => &QUADRANTS_TL_TR_BR,
        '\u{259D}' => &QUADRANT_TR,
        '\u{259E}' => &QUADRANTS_TR_BL,
        '\u{259F}' => &QUADRANTS_TR_BL_BR,
        _ => return None,
    };
    Some(segments)
}

const LOWER_EIGHTHS_1: [Segment; 1] = lower_eighths(1);
const LOWER_EIGHTHS_2: [Segment; 1] = lower_eighths(2);
const LOWER_EIGHTHS_3: [Segment; 1] = lower_eighths(3);
const LOWER_EIGHTHS_5: [Segment; 1] = lower_eighths(5);
const LOWER_EIGHTHS_6: [Segment; 1] = lower_eighths(6);
const LOWER_EIGHTHS_7: [Segment; 1] = lower_eighths(7);
const LEFT_EIGHTHS_1: [Segment; 1] = left_eighths(1);
const LEFT_EIGHTHS_2: [Segment; 1] = left_eighths(2);
const LEFT_EIGHTHS_3: [Segment; 1] = left_eighths(3);
const LEFT_EIGHTHS_5: [Segment; 1] = left_eighths(5);
const LEFT_EIGHTHS_6: [Segment; 1] = left_eighths(6);
const LEFT_EIGHTHS_7: [Segment; 1] = left_eighths(7);
const QUADRANTS_TL_BL_BR: [Segment; 3] = [
    rect(0.0, 0.0, 0.5, 0.5),
    rect(0.0, 0.5, 0.5, 0.5),
    rect(0.5, 0.5, 0.5, 0.5),
];
const QUADRANTS_TL_BR: [Segment; 2] = [rect(0.0, 0.0, 0.5, 0.5), rect(0.5, 0.5, 0.5, 0.5)];
const QUADRANTS_TL_TR_BL: [Segment; 3] = [
    rect(0.0, 0.0, 0.5, 0.5),
    rect(0.5, 0.0, 0.5, 0.5),
    rect(0.0, 0.5, 0.5, 0.5),
];
const QUADRANTS_TL_TR_BR: [Segment; 3] = [
    rect(0.0, 0.0, 0.5, 0.5),
    rect(0.5, 0.0, 0.5, 0.5),
    rect(0.5, 0.5, 0.5, 0.5),
];
const QUADRANTS_TR_BL: [Segment; 2] = [rect(0.5, 0.0, 0.5, 0.5), rect(0.0, 0.5, 0.5, 0.5)];
const QUADRANTS_TR_BL_BR: [Segment; 3] = [
    rect(0.5, 0.0, 0.5, 0.5),
    rect(0.0, 0.5, 0.5, 0.5),
    rect(0.5, 0.5, 0.5, 0.5),
];

#[cfg(test)]
#[path = "terminal_boxdraw/tests/terminal_boxdraw_test.rs"]
mod tests;
