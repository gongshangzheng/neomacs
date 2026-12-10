//! Windows clipboard backend matching GNU Emacs 31.1 `src/w32select.c`
//! (`a360712c9d272d950d8d8255ef74570f7e90b7d9`).
//!
//! Pure wire-format helpers (`encode_windows_crlf`, `encode_utf16le_nul`,
//! `extract_utf16le_bytes_before_nul`, `extract_cstr_bytes_before_nul`,
//! `choose_windows_text_format`) compile on all platforms so every platform
//! exercises the exact EOL/format contract in unit tests.  The Win32 backend
//! itself compiles under `#[cfg(windows)]`.

/// Standard Win32 `CF_TEXT` clipboard format identifier.
pub(super) const CF_TEXT: u32 = 1;
/// Standard Win32 `CF_UNICODETEXT` clipboard format identifier.
pub(super) const CF_UNICODETEXT: u32 = 13;

/// Which Win32 text clipboard format to read for a foreign owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum WindowsTextFormat {
    /// `CF_UNICODETEXT`: raw UTF-16LE bytes (decoded in Lisp via DOS coding
    /// system, matching GNU `src/w32select.c:1023-1120`).
    UnicodeText,
    /// `CF_TEXT`: raw 8-bit ANSI/ASCII bytes (pure ASCII strips CRLF while
    /// keeping lone CR and sets `raw-text`, matching `src/w32select.c:1029-1168`).
    AnsiText,
}

/// Convert Emacs internal LF (`\n`) to Windows clipboard CRLF (`\r\n`).
///
/// Mirrors GNU `convert_to_handle_as_ascii` (`src/w32select.c:184-203`) and
/// `convert_to_handle_as_coded(Qutf_16le_dos)` (`src/w32select.c:224-228, 269`):
/// every `\n` becomes `\r\n`, and lone `\r` is preserved verbatim so a
/// subsequent DOS-EOL decode round-trips losslessly.
pub(super) fn encode_windows_crlf(text: &str) -> String {
    let lf_count = text.bytes().filter(|&b| b == b'\n').count();
    if lf_count == 0 {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len() + lf_count);
    for ch in text.chars() {
        if ch == '\n' {
            out.push('\r');
        }
        out.push(ch);
    }
    out
}

/// Encode `text` with CRLF line endings as a NUL-terminated UTF-16LE buffer
/// suitable for `SetClipboardData(CF_UNICODETEXT, ...)`.
pub(super) fn encode_utf16le_nul(text: &str) -> Vec<u16> {
    let crlf = encode_windows_crlf(text);
    let mut units: Vec<u16> = crlf.encode_utf16().collect();
    units.push(0);
    units
}

/// Extract raw UTF-16LE bytes from a `CF_UNICODETEXT` buffer up to the first
/// UTF-16 NUL code unit (`0x0000`), bounded by `raw.len()`.
pub(super) fn extract_utf16le_bytes_before_nul(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len());
    for pair in raw.chunks_exact(2) {
        if pair == [0, 0] {
            break;
        }
        out.extend_from_slice(pair);
    }
    out
}

/// Extract raw 8-bit bytes from a `CF_TEXT` buffer up to the first NUL byte,
/// bounded by `raw.len()`.
pub(super) fn extract_cstr_bytes_before_nul(raw: &[u8]) -> Vec<u8> {
    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    raw[..end].to_vec()
}

/// Choose the foreign text format from the sequence returned by
/// `EnumClipboardFormats`.
///
/// Windows lists formats explicitly placed by the clipboard owner before
/// auto-synthesized formats:
/// - A Unicode app (`SetClipboardData(CF_UNICODETEXT, ...)`) enumerates
///   `CF_UNICODETEXT` before synthesized `CF_TEXT`, so we read `UnicodeText`.
/// - A legacy/test owner calling only `SetClipboardData(CF_TEXT, ...)`
///   enumerates `CF_TEXT` before synthesized `CF_UNICODETEXT`, so we read
///   `AnsiText` and exercise GNU's `CF_TEXT` branch (`src/w32select.c:1029-1168`).
pub(super) fn choose_windows_text_format(enumerated_formats: &[u32]) -> Option<WindowsTextFormat> {
    for &fmt in enumerated_formats {
        if fmt == CF_UNICODETEXT {
            return Some(WindowsTextFormat::UnicodeText);
        }
        if fmt == CF_TEXT {
            return Some(WindowsTextFormat::AnsiText);
        }
    }
    None
}

#[cfg(windows)]
mod native {
    use super::{
        CF_TEXT, CF_UNICODETEXT, WindowsTextFormat, choose_windows_text_format, encode_utf16le_nul,
        extract_cstr_bytes_before_nul, extract_utf16le_bytes_before_nul,
    };
    use crate::clipboard::{ClipboardBackend, PrivateSelection, text_policy};
    use crate::thread_comm::ClipboardSelection;
    use neomacs_display_protocol::{SelectionOwner, SelectionValue};
    use std::ptr;
    use std::time::Duration;
    use windows_sys::Win32::Foundation::{GetLastError, GlobalFree, HANDLE, HGLOBAL};
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, CountClipboardFormats, EmptyClipboard, EnumClipboardFormats,
        GetClipboardData, GetClipboardSequenceNumber, OpenClipboard, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{
        GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
    };

    const OPEN_RETRIES: usize = 10;
    const OPEN_RETRY_DELAY: Duration = Duration::from_millis(5);

    struct OpenClipboardGuard;

    impl OpenClipboardGuard {
        fn open() -> Result<Self, String> {
            let mut last_error = 0u32;
            for attempt in 0..OPEN_RETRIES {
                // SAFETY: Passing NULL opens the clipboard associated with the
                // current task; paired with `CloseClipboard` in `Drop`.
                if unsafe { OpenClipboard(ptr::null_mut()) } != 0 {
                    return Ok(Self);
                }
                // SAFETY: `GetLastError` reads thread-local Win32 error state.
                last_error = unsafe { GetLastError() };
                if attempt + 1 < OPEN_RETRIES {
                    std::thread::sleep(OPEN_RETRY_DELAY);
                }
            }
            Err(format!(
                "OpenClipboard failed after {OPEN_RETRIES} attempts (Win32 error {last_error})"
            ))
        }
    }

    impl Drop for OpenClipboardGuard {
        fn drop(&mut self) {
            // SAFETY: Constructed only after a successful `OpenClipboard`.
            unsafe {
                CloseClipboard();
            }
        }
    }

    struct GlobalLockGuard {
        handle: HGLOBAL,
        ptr: *const u8,
        size: usize,
    }

    impl GlobalLockGuard {
        /// Lock a Win32 clipboard `HGLOBAL` for read-only byte inspection.
        ///
        /// SAFETY: `handle` must be a valid `HGLOBAL` returned by
        /// `GetClipboardData` while the clipboard is open.
        unsafe fn lock(handle: HANDLE) -> Result<Self, String> {
            let hglobal = handle as HGLOBAL;
            // SAFETY: Caller guarantees `hglobal` is a live clipboard handle.
            let size = unsafe { GlobalSize(hglobal) };
            // SAFETY: Caller guarantees `hglobal` is a live clipboard handle;
            // paired with `GlobalUnlock` in `Drop`.
            let locked = unsafe { GlobalLock(hglobal) };
            if locked.is_null() {
                // SAFETY: `GetLastError` reads thread-local Win32 error state.
                let err = unsafe { GetLastError() };
                return Err(format!("GlobalLock failed (Win32 error {err})"));
            }
            Ok(Self {
                handle: hglobal,
                ptr: locked as *const u8,
                size,
            })
        }

        fn as_bytes(&self) -> &[u8] {
            if self.size == 0 {
                return &[];
            }
            // SAFETY: `self.ptr` is locked for the lifetime of `self` and
            // `self.size` was obtained from `GlobalSize(self.handle)`.
            unsafe { std::slice::from_raw_parts(self.ptr, self.size) }
        }
    }

    impl Drop for GlobalLockGuard {
        fn drop(&mut self) {
            // SAFETY: `self.handle` was locked in `GlobalLockGuard::lock`.
            unsafe {
                GlobalUnlock(self.handle);
            }
        }
    }

    pub(in crate::clipboard) struct WindowsClipboard {
        primary: PrivateSelection,
        owned_sequence: Option<u32>,
        owned_text: Option<String>,
    }

    impl WindowsClipboard {
        pub(in crate::clipboard) fn new() -> Self {
            Self {
                primary: PrivateSelection::default(),
                owned_sequence: None,
                owned_text: None,
            }
        }

        fn current_sequence() -> Option<u32> {
            // SAFETY: `GetClipboardSequenceNumber` takes no pointers and
            // returns 0 if the window station has no clipboard access.
            let seq = unsafe { GetClipboardSequenceNumber() };
            (seq != 0).then_some(seq)
        }

        fn write_unicode_clipboard(text: &str) -> Result<(), String> {
            let _guard = OpenClipboardGuard::open()?;
            // SAFETY: Clipboard is open via `_guard`.
            if unsafe { EmptyClipboard() } == 0 {
                let err = unsafe { GetLastError() };
                return Err(format!("EmptyClipboard failed (Win32 error {err})"));
            }

            let utf16 = encode_utf16le_nul(text);
            let byte_len = utf16
                .len()
                .checked_mul(std::mem::size_of::<u16>())
                .ok_or_else(|| "clipboard text byte length overflow".to_owned())?;
            // SAFETY: `GlobalAlloc` allocates `byte_len` bytes of moveable memory.
            let hmem = unsafe { GlobalAlloc(GMEM_MOVEABLE, byte_len) };
            if hmem.is_null() {
                let err = unsafe { GetLastError() };
                return Err(format!("GlobalAlloc failed (Win32 error {err})"));
            }

            // SAFETY: `hmem` is non-null and owned by us until `SetClipboardData` succeeds.
            let locked = unsafe { GlobalLock(hmem) };
            if locked.is_null() {
                let err = unsafe { GetLastError() };
                unsafe {
                    GlobalFree(hmem);
                }
                return Err(format!("GlobalLock failed (Win32 error {err})"));
            }

            // SAFETY: `locked` points to `byte_len` writable bytes matching `utf16`.
            unsafe {
                ptr::copy_nonoverlapping(utf16.as_ptr() as *const u8, locked as *mut u8, byte_len);
                GlobalUnlock(hmem);
            }

            // SAFETY: Clipboard is open via `_guard` and `hmem` is unlocked.
            // On success, the OS takes ownership of `hmem`; on failure, we free it.
            let placed = unsafe { SetClipboardData(CF_UNICODETEXT, hmem as HANDLE) };
            if placed.is_null() {
                let err = unsafe { GetLastError() };
                unsafe {
                    GlobalFree(hmem);
                }
                return Err(format!("SetClipboardData failed (Win32 error {err})"));
            }

            Ok(())
        }

        fn clear_system_clipboard() -> Result<(), String> {
            let _guard = OpenClipboardGuard::open()?;
            // SAFETY: Clipboard is open via `_guard`.
            if unsafe { EmptyClipboard() } == 0 {
                let err = unsafe { GetLastError() };
                return Err(format!("EmptyClipboard failed (Win32 error {err})"));
            }
            Ok(())
        }

        fn read_foreign_clipboard() -> Result<text_policy::TextRead, String> {
            let _guard = OpenClipboardGuard::open()?;
            let mut formats = Vec::new();
            let mut current = 0u32;
            loop {
                // SAFETY: Clipboard is open via `_guard`.
                current = unsafe { EnumClipboardFormats(current) };
                if current == 0 {
                    break;
                }
                formats.push(current);
            }

            let Some(chosen) = choose_windows_text_format(&formats) else {
                // SAFETY: Clipboard is open via `_guard`.
                let count = unsafe { CountClipboardFormats() };
                return Ok(if count == 0 {
                    text_policy::TextRead::NoSelection
                } else {
                    text_policy::TextRead::Indeterminate
                });
            };

            let (win_fmt, is_unicode) = match chosen {
                WindowsTextFormat::UnicodeText => (CF_UNICODETEXT, true),
                WindowsTextFormat::AnsiText => (CF_TEXT, false),
            };
            // SAFETY: Clipboard is open via `_guard`.
            let handle = unsafe { GetClipboardData(win_fmt) };
            if handle.is_null() {
                return Ok(text_policy::TextRead::Indeterminate);
            }
            // SAFETY: `handle` is non-null from `GetClipboardData` while `_guard` is held.
            let locked = unsafe { GlobalLockGuard::lock(handle) }?;
            let raw = locked.as_bytes();
            let value = if is_unicode {
                SelectionValue::foreign_windows_utf16le(extract_utf16le_bytes_before_nul(raw))
            } else {
                SelectionValue::foreign_windows_ansi(extract_cstr_bytes_before_nul(raw))
            };
            Ok(text_policy::TextRead::Text(value))
        }
    }

    impl ClipboardBackend for WindowsClipboard {
        fn set_text(
            &mut self,
            selection: ClipboardSelection,
            text: Option<&str>,
        ) -> Result<(), String> {
            match selection {
                ClipboardSelection::Clipboard => match text {
                    Some(text) => {
                        Self::write_unicode_clipboard(text)?;
                        self.owned_sequence = Self::current_sequence();
                        self.owned_text = Some(text.to_owned());
                        Ok(())
                    }
                    None => {
                        Self::clear_system_clipboard()?;
                        self.owned_sequence = None;
                        self.owned_text = None;
                        Ok(())
                    }
                },
                ClipboardSelection::Primary => {
                    self.primary.store(text);
                    Ok(())
                }
            }
        }

        fn text(&mut self, selection: ClipboardSelection) -> Result<text_policy::TextRead, String> {
            match selection {
                ClipboardSelection::Clipboard => {
                    if let (Some(owned_seq), Some(current_seq)) =
                        (self.owned_sequence, Self::current_sequence())
                        && owned_seq == current_seq
                        && let Some(owned) = &self.owned_text
                    {
                        return Ok(text_policy::TextRead::Text(SelectionValue::Decoded(
                            owned.clone(),
                        )));
                    }
                    self.owned_sequence = None;
                    self.owned_text = None;
                    Self::read_foreign_clipboard()
                }
                ClipboardSelection::Primary => Ok(self.primary.load()),
            }
        }

        fn owner(&mut self, selection: ClipboardSelection) -> Result<SelectionOwner, String> {
            Ok(match selection {
                ClipboardSelection::Clipboard => SelectionOwner::Unknown,
                ClipboardSelection::Primary => self.primary.owner(),
            })
        }
    }
}

#[cfg(windows)]
pub(super) use native::WindowsClipboard;

#[cfg(test)]
#[path = "tests/windows_clipboard_test.rs"]
mod tests;
