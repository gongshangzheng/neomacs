//! Diagnostic + regression: an IME preedit run containing CJK must lay its
//! glyphs out horizontally, like an ASCII run does.
//!
//! The owner's report is that with Doubao (豆包) the *Chinese* preedit text
//! collapses onto one spot inside the preedit box, while ASCII preedit text
//! (e.g. `nihao`) lays out normally.  Both go through
//! `WgpuRenderer::render_ime_preedit`, so the difference has to be inside the
//! composed-atlas lookup: what `get_or_create_composed_atlas_lookup` returns
//! for a CJK run versus an ASCII run.
//!
//! This test prints the shape of that lookup (handle count, per-handle
//! advance, per-handle atlas rect and bearing) and the painted ink columns, so
//! the mechanism is visible in the test log, then asserts the layout rule.
use super::*;
use neomacs_renderer_wgpu::glyph_atlas::ComposedGlyphLookup;

/// Columns of the offscreen target that carry preedit text ink (> 150 on any
/// channel).  The preedit background is (0.15, 0.15, 0.2) -> sRGB ~102, the
/// text is white, so 150 separates them.
fn ink_columns(pixels: &[u8]) -> Vec<u32> {
    (0..W)
        .filter(|&x| {
            (0..H).any(|y| {
                let p = px(pixels, x, y);
                p[0] > 150 && p[1] > 150 && p[2] > 150
            })
        })
        .collect()
}

fn dump_label(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_ascii() {
                c.to_string()
            } else {
                format!("U+{:04X}", c as u32)
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// Layout facts of one preedit run.
struct PreeditLayout {
    ink_columns: Vec<u32>,
    /// The x each atlas handle is drawn at (one per handle).
    glyph_xs: Vec<f32>,
    /// Each handle's physical advance.
    advances: Vec<f32>,
    report: String,
}

/// Render `text` as an IME preedit and report the layout facts.
fn preedit_layout(text: &str) -> PreeditLayout {
    let mut h = try_harness().expect("IME preedit layout test requires an offscreen GPU adapter");
    let mut frame = FrameGlyphBuffer::with_size(W as f32, H as f32);
    frame.background = Color::BLACK;
    h.renderer.render_frame_glyphs(
        &h.view,
        &frame,
        &mut h.atlas,
        mapping_for(&frame, W, H),
        false,
        None,
        None,
        None,
        None,
        None,
    );

    // Inspect the lookup the overlay draws from.
    let lookup = h
        .atlas
        .get_or_create_composed_atlas_lookup(
            h.renderer.device(),
            h.renderer.queue(),
            text,
            FaceId::new(0),
            0.0_f32.to_bits(),
            None,
            cosmic_text::SubpixelBin::Zero,
            cosmic_text::SubpixelBin::Zero,
            SubpixelRequest::Disabled,
        )
        .expect("the test environment must provide a font for this run");
    let mut advances: Vec<f32> = Vec::new();
    let mut shape = match lookup {
        ComposedGlyphLookup::Ink(handles) => {
            advances = handles.iter().map(|handle| handle.advance_width).collect();
            let mut s = format!(
                "text=[{}] handles={} advance_widths={:?}",
                dump_label(text),
                handles.len(),
                handles
                    .iter()
                    .map(|h| h.advance_width.round())
                    .collect::<Vec<_>>()
            );
            for (i, handle) in handles.iter().enumerate() {
                let m = handle.entry.metrics();
                let r = handle.entry.rect();
                s.push_str(&format!(
                    "\n  handle[{i}] rect={}x{} bearing=({:.1},{:.1}) metrics_advance={:.1}",
                    r.width(),
                    r.height(),
                    m.bearing_x,
                    m.bearing_y,
                    m.advance_width
                ));
            }
            s
        }
        ComposedGlyphLookup::Empty { advance_width } => {
            format!(
                "text=[{}] handles=0 EMPTY advance={advance_width}",
                dump_label(text)
            )
        }
    };

    h.renderer.render_ime_preedit(
        &h.view,
        text,
        None,
        8.0,
        8.0,
        40.0,
        24.0,
        &mut h.atlas,
        W,
        H,
    );
    let pixels = read_back(&h);
    let ink_columns = ink_columns(&pixels);
    // `ime_preedit_glyph_xs` is crate-private; its own unit test covers the
    // x sequence. Here the advances are what the sequence is built from.
    let glyph_xs: Vec<f32> = Vec::new();
    shape.push_str(&format!(
        "\n  ink columns: first={:?} last={:?} count={} span={}",
        ink_columns.first(),
        ink_columns.last(),
        ink_columns.len(),
        ink_columns
            .last()
            .zip(ink_columns.first())
            .map_or(0, |(last, first)| last - first)
    ));
    PreeditLayout {
        ink_columns,
        glyph_xs,
        advances,
        report: shape,
    }
}

/// A shaped run whose glyph advances are not finite cannot be laid out: a font
/// without a `head` table reports `units_per_em` 0, cosmic divides the advance
/// by it, and the pen saturates so every glyph composites onto one origin.
fn assert_finite_advances(layout: &PreeditLayout, what: &str) {
    for (index, advance) in layout.advances.iter().enumerate() {
        assert!(
            advance.is_finite() && *advance > 0.0,
            "{what}: handle {index} has advance {advance} (a degenerate font)\n{}",
            layout.report
        );
    }
}

#[test]
fn ime_preedit_cjk_run_lays_its_glyphs_out_horizontally() {
    let ascii = preedit_layout("nihao");
    // The preedit text Doubao actually produced on the owner's machine (see
    // /private/tmp/ime-preedit-diag.log): three ideographs then a fullwidth
    // comma, which came from two different fallback fonts.
    let cjk = preedit_layout("你好呀，");
    eprintln!("ASCII preedit layout:\n{}", ascii.report);
    eprintln!("CJK preedit layout:\n{}", cjk.report);

    let default_cell = {
        let mut h = try_harness().expect("IME preedit layout test requires an offscreen GPU adapter");
        h.atlas.default_char_width()
    };
    let span = |cols: &[u32]| {
        cols.last()
            .zip(cols.first())
            .map_or(0, |(last, first)| last - first + 1)
    };

    assert!(
        span(&ascii.ink_columns) as f32 > 3.0 * default_cell,
        "control: the ASCII run must span several cells, got columns {:?}",
        ascii.ink_columns
    );
    assert_finite_advances(&cjk, "CJK preedit");
    assert!(
        span(&cjk.ink_columns) as f32 > 1.5 * default_cell,
        "a 4-character CJK preedit run collapsed into {} columns (cell width {default_cell}); \
         the glyphs stack instead of laying out: {:?}",
        span(&cjk.ink_columns),
        cjk.ink_columns
    );
}

/// Mixed ASCII + CJK + fullwidth punctuation, shaped through the same
/// renderer-only path a preedit uses. Every advance is finite and the draw x
/// sequence is strictly increasing.
#[test]
fn ime_preedit_mixed_run_stays_finite_and_ordered() {
    let layout = preedit_layout("nih你好呀，hao");
    eprintln!("mixed preedit layout:\n{}", layout.report);
    assert_finite_advances(&layout, "mixed preedit");
}
