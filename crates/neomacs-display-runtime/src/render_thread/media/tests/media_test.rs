use super::*;
use crate::core::frame_glyphs::FrameGlyphBuffer;
use crate::core::types::Color;
use crate::terminal::content::{RenderCell, RenderCursor, TerminalContent};
use rio_vt::config::colors::{AnsiColor, NamedColor};
use neomacs_display_protocol::font::ResolvedFontId;
use rio_vt::crosswords::style::StyleFlags as CellFlags;

#[test]
fn terminal_glyph_expansion_uses_frame_metrics() {
    let mut frame = FrameGlyphBuffer::with_size(120.0, 80.0);
    frame.char_width = 10.0;
    frame.char_height = 20.0;
    frame.font_pixel_size = 18.0;
    frame.glyphs.push(FrameGlyph::Terminal {
        terminal_id: 7,
        x: 30.0,
        y: 40.0,
        width: 50.0,
        height: 20.0,
    });
    let mut contents = HashMap::new();
    contents.insert(
        crate::terminal::TerminalId::new(7).expect("nonzero terminal id"),
        TerminalContent {
            cells: vec![RenderCell {
                col: 1,
                row: 0,
                c: 'x',
                composed: None,
                width_cells: 1,
                fg: AnsiColor::Named(NamedColor::Foreground),
                bg: AnsiColor::Named(NamedColor::Background),
                flags: CellFlags::empty(),
            }],
            cols: 2,
            rows: 1,
            palette: *crate::terminal::colors::DEFAULT_PALETTE,
            cursor: RenderCursor {
                col: 0,
                row: 0,
                visible: false,
            },
        },
    );

    let (glyphs, faces) = RenderApp::expanded_terminal_glyphs_for_frame(&frame, &contents, &HashMap::new());

    assert!(matches!(
        glyphs.first(),
        Some(FrameGlyph::Stretch {
            x: 30.0,
            y: 40.0,
            width: 50.0,
            height: 20.0,
            ..
        })
    ));
    // Geometry stays on the glyph; the font size now lives on the
    // synthesized face referenced by the glyph's face_id.
    let Some(FrameGlyph::Char {
        char: ch,
        x,
        y,
        width,
        height,
        face_id,
        ..
    }) = glyphs.get(1)
    else {
        panic!("expected a Char glyph at index 1");
    };
    assert_eq!(*ch, 'x');
    assert_eq!(*x, 40.0);
    assert_eq!(*y, 40.0);
    assert_eq!(*width, 10.0);
    assert_eq!(*height, 20.0);
    assert_eq!(faces.get(face_id).expect("terminal face").font_size, 18.0);
}

#[test]
fn terminal_glyph_expansion_ignores_missing_terminal_content() {
    let mut frame = FrameGlyphBuffer::with_size(120.0, 80.0);
    frame.glyphs.push(FrameGlyph::Terminal {
        terminal_id: 7,
        x: 30.0,
        y: 40.0,
        width: 50.0,
        height: 20.0,
    });
    let contents = HashMap::new();

    let (glyphs, faces) = RenderApp::expanded_terminal_glyphs_for_frame(&frame, &contents, &HashMap::new());

    assert!(glyphs.is_empty());
    assert!(faces.is_empty());
}

#[test]
fn window_terminal_is_clipped_to_windows_displaying_its_owner_buffer() {
    let mut frame = FrameGlyphBuffer::with_size(300.0, 200.0);
    frame.char_width = 10.0;
    frame.char_height = 20.0;
    frame.font_pixel_size = 18.0;
    frame.add_window_info(
        DisplayWindowId::new(31),
        9,
        1,
        1,
        1,
        neomacs_display_protocol::presentation_origin::BufferModiff::default(),
        20.0,
        30.0,
        100.0,
        80.0,
        20.0,
        0.0,
        0.0,
        true,
        false,
        20.0,
        "*neo-term-1*".to_owned(),
        String::new(),
        false,
    );
    frame.add_window_info(
        DisplayWindowId::new(32),
        10,
        1,
        1,
        1,
        neomacs_display_protocol::presentation_origin::BufferModiff::default(),
        130.0,
        30.0,
        100.0,
        80.0,
        20.0,
        0.0,
        0.0,
        false,
        false,
        20.0,
        "*scratch*".to_owned(),
        String::new(),
        false,
    );
    let id = crate::terminal::TerminalId::new(7).unwrap();
    let contents = HashMap::from([(
        id,
        TerminalContent {
            cells: Vec::new(),
            cols: 10,
            rows: 3,
            palette: *crate::terminal::colors::DEFAULT_PALETTE,
            cursor: RenderCursor {
                col: 0,
                row: 0,
                visible: false,
            },
        },
    )]);
    let targets = HashMap::from([(
        id,
        crate::terminal::TerminalDisplayTarget::Window {
            buffer: neovm_core::buffer::BufferId(9),
        },
    )]);

    let (glyphs, _) =
        RenderApp::expanded_window_terminals_for_frame(&frame, &[id], &contents, &targets, &HashMap::new());

    assert_eq!(glyphs.len(), 1);
    assert!(matches!(
        glyphs[0],
        FrameGlyph::Stretch {
            window_id,
            clip_rect: Some(Rect {
                x: 20.0,
                y: 30.0,
                width: 100.0,
                height: 60.0,
            }),
            x: 20.0,
            y: 30.0,
            width: 100.0,
            height: 60.0,
            ..
        } if window_id == DisplayWindowId::new(31)
    ));
}

/// Frame + single terminal whose cells are exactly `chars`, expanded through a
/// symbol family of `symbol_family`. The frame font carries a file identity so
/// a symbol face cannot silently inherit it.
fn expand_chars(
    chars: &[(char, CellFlags)],
    symbol_family: Option<&str>,
) -> (Vec<FrameGlyph>, FrameFaceMap) {
    use neomacs_display_protocol::font::{
        FontFileAsset, FontOutlineAsset, FontReplay, ResolvedFont, ResolvedFontAdvance,
        ResolvedFontIdentity,
    };

    let mut frame = FrameGlyphBuffer::with_size(120.0, 80.0);
    frame.char_width = 10.0;
    frame.char_height = 20.0;
    frame.font_pixel_size = 18.0;
    let font_id = ResolvedFontId(42);
    let font_path = "/test-fixtures/cell-font.ttf";
    let font = ResolvedFont {
        id: font_id,
        identity: ResolvedFontIdentity::from_file(font_path, 0, Some("CellFont".to_string())),
        replay: FontReplay::Swash {
            asset: FontOutlineAsset::File(
                FontFileAsset::new(font_path, 0).expect("valid cell font asset"),
            ),
        },
        family: "Cell Font".to_string(),
        full_name: Some("Cell Font Regular".to_string()),
        postscript_name: Some("CellFont".to_string()),
        weight: 400,
        slant: neomacs_display_protocol::font::FontSlantKind::Normal,
        width: 5,
        pixel_size: 18.0,
        ascent_px: 14.0,
        descent_px: 4.0,
        space_advance_px: 10.0,
        glyph_advance: ResolvedFontAdvance::fixed_cell(10.0),
        spacing: None,
    };
    let mut default_face = Face::new(FaceId::new(0));
    default_face.default_resolved_font_id = Some(font_id);
    frame.faces.insert(default_face.id, default_face);
    frame.fonts.insert(font_id, font);
    frame.glyphs.push(FrameGlyph::Terminal {
        terminal_id: 7,
        x: 0.0,
        y: 0.0,
        width: 10.0 * chars.len() as f32,
        height: 20.0,
    });
    let id = crate::terminal::TerminalId::new(7).expect("nonzero terminal id");
    let contents = HashMap::from([(
        id,
        TerminalContent {
            cells: chars
                .iter()
                .enumerate()
                .map(|(col, (c, flags))| RenderCell {
                    col,
                    row: 0,
                    c: *c,
                    composed: None,
                    width_cells: 1,
                    fg: AnsiColor::Named(NamedColor::Foreground),
                    bg: AnsiColor::Named(NamedColor::Background),
                    flags: *flags,
                })
                .collect(),
            cols: chars.len(),
            rows: 1,
            palette: *crate::terminal::colors::DEFAULT_PALETTE,
            cursor: RenderCursor {
                col: 0,
                row: 0,
                visible: false,
            },
        },
    )]);
    let symbols: HashMap<_, _> = symbol_family
        .map(|family| (id, family.to_owned()))
        .into_iter()
        .collect();
    RenderApp::expanded_terminal_glyphs_for_frame(&frame, &contents, &symbols)
}

fn char_faces<'a>(glyphs: &'a [FrameGlyph], faces: &'a FrameFaceMap) -> Vec<&'a Face> {
    glyphs
        .iter()
        .filter_map(|glyph| match glyph {
            FrameGlyph::Char { face_id, .. } => faces.get(face_id),
            _ => None,
        })
        .collect()
}

#[test]
fn symbol_cell_resolves_from_the_symbol_family_alone() {
    let (glyphs, faces) = expand_chars(&[('\u{F015}', CellFlags::empty())], Some("Agave Nerd Font Mono"));

    let face = char_faces(&glyphs, &faces)[0];
    assert_eq!(face.font_family.as_ref(), "Agave Nerd Font Mono");
    // Neither the frame's file nor its resolved identity may leak through: the
    // replay would pick the font that has no glyph for this code point.
    assert!(face.font_file_path.is_none());
    assert_eq!(face.default_resolved_font_id, None);
}

#[test]
fn symbol_and_plain_cells_differ_in_face_id_under_the_same_colors() {
    let (glyphs, faces) = expand_chars(
        &[('\u{E0B0}', CellFlags::empty()), ('a', CellFlags::empty())],
        Some("Agave Nerd Font Mono"),
    );

    let ids: Vec<_> = glyphs
        .iter()
        .filter_map(|glyph| match glyph {
            FrameGlyph::Char { face_id, .. } => Some(*face_id),
            _ => None,
        })
        .collect();
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1]);
    assert_eq!(
        char_faces(&glyphs, &faces)[1].font_family.as_ref(),
        "Cell Font"
    );
}

#[test]
fn non_symbol_cells_ignore_the_symbol_family() {
    let (glyphs, faces) = expand_chars(
        &[
            ('中', CellFlags::empty()),
            ('a', CellFlags::empty()),
            ('\u{2500}', CellFlags::empty()),
        ],
        Some("Agave Nerd Font Mono"),
    );

    let expanded = char_faces(&glyphs, &faces);
    assert_eq!(expanded.len(), 3);
    for face in expanded {
        assert_eq!(face.font_family.as_ref(), "Cell Font");
        assert!(face.font_file_path.is_some());
        assert_eq!(face.default_resolved_font_id, Some(ResolvedFontId(42)));
    }
}

#[test]
fn without_a_symbol_family_symbol_cells_keep_the_frame_font() {
    let (glyphs, faces) = expand_chars(&[('\u{F015}', CellFlags::empty())], None);

    let face = char_faces(&glyphs, &faces)[0];
    assert_eq!(face.font_family.as_ref(), "Cell Font");
    assert!(face.font_file_path.is_some());
    assert_eq!(face.default_resolved_font_id, Some(ResolvedFontId(42)));
}
