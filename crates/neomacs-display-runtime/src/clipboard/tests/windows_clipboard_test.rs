use super::{
    CF_TEXT, CF_UNICODETEXT, WindowsTextFormat, choose_windows_text_format, encode_utf16le_nul,
    encode_windows_crlf, extract_cstr_bytes_before_nul, extract_utf16le_bytes_before_nul,
};

#[test]
fn encode_windows_crlf_converts_lf_and_preserves_lone_cr() {
    assert_eq!(encode_windows_crlf("plain"), "plain");
    assert_eq!(encode_windows_crlf("a\nb\nc"), "a\r\nb\r\nc");
    assert_eq!(encode_windows_crlf("lone\rcr"), "lone\rcr");
    // Mirrors GNU `utf-16le-dos` / `convert_to_handle_as_ascii`: every LF gets
    // a preceding CR so a subsequent DOS-EOL decode round-trips losslessly.
    assert_eq!(encode_windows_crlf("a\nb\r\nc\rd"), "a\r\nb\r\r\nc\rd");
    assert_eq!(
        encode_windows_crlf("caf\u{e9}\n\u{4e16}\u{754c}"),
        "caf\u{e9}\r\n\u{4e16}\u{754c}"
    );
}

#[test]
fn encode_utf16le_nul_terminates_and_round_trips_before_nul() {
    let units = encode_utf16le_nul("a\nb\rc");
    assert_eq!(*units.last().unwrap(), 0u16);
    let mut bytes = Vec::with_capacity(units.len() * 2 + 4);
    for unit in &units {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    // Trailing garbage after NUL must be ignored.
    bytes.extend_from_slice(&[b'x', 0, b'y', 0]);

    let extracted = extract_utf16le_bytes_before_nul(&bytes);
    let decoded_units: Vec<u16> = extracted
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    assert_eq!(String::from_utf16(&decoded_units).unwrap(), "a\r\nb\rc");
}

#[test]
fn extract_utf16le_and_cstr_handle_missing_nul_and_odd_tail() {
    let no_nul = [b'A', 0, b'B', 0, 0xFF];
    assert_eq!(
        extract_utf16le_bytes_before_nul(&no_nul),
        &[b'A', 0, b'B', 0]
    );

    let cstr = b"ascii\r\nline2\rlone\0trailing";
    assert_eq!(extract_cstr_bytes_before_nul(cstr), b"ascii\r\nline2\rlone");
    assert_eq!(
        extract_cstr_bytes_before_nul(b"unterminated"),
        b"unterminated"
    );
}

#[test]
fn choose_windows_text_format_prefers_explicit_owner_order() {
    // Unicode owner places CF_UNICODETEXT before synthesized CF_TEXT.
    assert_eq!(
        choose_windows_text_format(&[CF_UNICODETEXT, CF_TEXT]),
        Some(WindowsTextFormat::UnicodeText)
    );
    // CF_TEXT-only owner places CF_TEXT before synthesized CF_UNICODETEXT.
    assert_eq!(
        choose_windows_text_format(&[CF_TEXT, CF_UNICODETEXT]),
        Some(WindowsTextFormat::AnsiText)
    );
    // Non-text formats skipped; empty or image-only returns None.
    assert_eq!(
        choose_windows_text_format(&[2, 8, CF_UNICODETEXT]),
        Some(WindowsTextFormat::UnicodeText)
    );
    assert_eq!(choose_windows_text_format(&[2, 8]), None);
    assert_eq!(choose_windows_text_format(&[]), None);
}
