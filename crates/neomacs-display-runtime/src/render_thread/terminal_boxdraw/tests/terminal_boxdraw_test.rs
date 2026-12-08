use super::*;

fn total_area(segments: &[Segment]) -> f32 {
    segments.iter().map(|segment| segment.w * segment.h).sum()
}

#[test]
fn only_tiling_characters_are_synthesized() {
    for c in [
        '─', '│', '┌', '┐', '└', '┘', '├', '┤', '┬', '┴', '┼', '█', '▁', '░',
    ] {
        assert!(
            segments(c).is_some(),
            "expected synthesized geometry for U+{:04X}",
            c as u32
        );
    }
    for c in ['a', '中', '🚀', '\u{2028}'] {
        assert!(
            segments(c).is_none(),
            "U+{:04X} must stay with the font",
            c as u32
        );
    }
}

#[test]
fn every_segment_stays_inside_the_cell() {
    for cp in 0x2500..=0x259F_u32 {
        let Some(c) = char::from_u32(cp) else {
            continue;
        };
        let Some(segments) = segments(c) else {
            continue;
        };
        assert!(!segments.is_empty(), "U+{cp:04X} has no segments");
        for segment in segments {
            assert!(segment.w > 0.0 && segment.h > 0.0, "U+{cp:04X} empty rect");
            assert!(
                segment.x >= 0.0
                    && segment.y >= 0.0
                    && segment.x + segment.w <= 1.0 + f32::EPSILON
                    && segment.y + segment.h <= 1.0 + f32::EPSILON,
                "U+{cp:04X} escapes the cell: {segment:?}"
            );
            assert!(
                segment.alpha > 0.0 && segment.alpha <= 1.0,
                "U+{cp:04X} alpha out of range: {segment:?}"
            );
        }
    }
}

#[test]
fn line_weight_is_shared_by_every_light_shape() {
    // `─` and `│` must use the same thickness, or joints do not meet.
    let horizontal = segments('─').expect("─");
    let vertical = segments('│').expect("│");
    assert_eq!(horizontal[0].h, vertical[0].w);
    // The stroke is centred in the cell on both axes.
    assert!((horizontal[0].y + horizontal[0].h / 2.0 - 0.5).abs() < 1e-6);
    assert!((vertical[0].x + vertical[0].w / 2.0 - 0.5).abs() < 1e-6);
}

#[test]
fn cross_covers_both_full_axes() {
    let segments = segments('┼').expect("┼");
    assert_eq!(segments.len(), 2);
    let area = total_area(segments);
    // Two full-length strokes overlap once at the centre.
    assert!(area > 0.2, "cross looks empty: area={area}");
}

#[test]
fn full_block_fills_the_cell_and_halves_fill_half() {
    assert_eq!(segments('█').expect("█")[0].w, 1.0);
    assert_eq!(segments('█').expect("█")[0].h, 1.0);
    let lower = segments('▄').expect("▄")[0];
    assert_eq!((lower.y, lower.h), (0.5, 0.5));
    let upper = segments('▀').expect("▀")[0];
    assert_eq!((upper.y, upper.h), (0.0, 0.5));
    let left = segments('▌').expect("▌")[0];
    assert_eq!((left.x, left.w), (0.0, 0.5));
}

#[test]
fn eighths_are_monotonic() {
    // ▁..▇ grow from the bottom of the cell; ▏..▉ grow from the left.
    let mut previous = 0.0;
    for c in ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'] {
        let segment = segments(c).expect("eighth block")[0];
        assert!(
            segment.h >= previous,
            "U+{:04X} shorter than its predecessor",
            c as u32
        );
        assert!(
            (segment.y + segment.h - 1.0).abs() < 1e-6,
            "not bottom-anchored"
        );
        previous = segment.h;
    }
    let mut previous = 0.0;
    for c in ['▏', '▎', '▍', '▌', '▋', '▊', '▉', '█'] {
        let segment = segments(c).expect("eighth block")[0];
        assert!(segment.w >= previous, "U+{:04X} narrower", c as u32);
        assert!((segment.x).abs() < 1e-6, "not left-anchored");
        previous = segment.w;
    }
}

#[test]
fn shades_are_full_cell_and_increasingly_opaque() {
    let light = segments('░').expect("░")[0];
    let medium = segments('▒').expect("▒")[0];
    let dark = segments('▓').expect("▓")[0];
    for segment in [light, medium, dark] {
        assert_eq!(
            (segment.x, segment.y, segment.w, segment.h),
            (0.0, 0.0, 1.0, 1.0)
        );
    }
    assert!(light.alpha < medium.alpha && medium.alpha < dark.alpha);
    assert!(dark.alpha < 1.0, "▓ must stay a shade, not a solid block");
}

#[test]
fn quadrants_tile_without_overlap() {
    for c in ['▖', '▗', '▘', '▙', '▚', '▛', '▜', '▝', '▞', '▟'] {
        let segments = segments(c).expect("quadrant");
        let area = total_area(segments);
        assert!(
            (area - segments.len() as f32 * 0.25).abs() < 1e-6,
            "U+{:04X} quadrants overlap: area={area}",
            c as u32
        );
    }
}
