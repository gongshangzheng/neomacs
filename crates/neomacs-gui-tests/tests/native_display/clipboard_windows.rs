//! GH #967: Windows clipboard (`gui-get-selection` / `gui-set-selection`) must
//! normalize foreign CRLF to LF while preserving lone CR and honoring
//! `selection-coding-system` / `next-selection-coding-system`, matching GNU
//! Emacs 31.1 `src/w32select.c` (`a360712c9d272d950d8d8255ef74570f7e90b7d9`).
//!
//! All Windows clipboard cases run sequentially inside one test function so
//! they never race each other on the single desktop-global Win32 clipboard
//! when `native_display` runs under `--test-threads num-cpus`.

use neomacs_gui_tests::{
    GuiBackend, GuiRunOptions, GuiScenario, GuiTestPlan, ProcessGuiCommandRunner,
};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    ptr, thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{GetLastError, GlobalFree, HANDLE, HGLOBAL},
    System::{
        DataExchange::{
            CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
        },
        Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
    },
};

const CF_TEXT: u32 = 1;
const CF_UNICODETEXT: u32 = 13;

struct OpenClipboardGuard;

impl OpenClipboardGuard {
    fn open() -> Self {
        for attempt in 0..20 {
            if unsafe { OpenClipboard(ptr::null_mut()) } != 0 {
                return Self;
            }
            if attempt + 1 < 20 {
                thread::sleep(Duration::from_millis(10));
            }
        }
        panic!(
            "OpenClipboard failed after retries (Win32 error {})",
            unsafe { GetLastError() }
        );
    }
}

impl Drop for OpenClipboardGuard {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
        }
    }
}

fn set_win32_clipboard_bytes(format: u32, bytes: &[u8]) {
    let _guard = OpenClipboardGuard::open();
    assert_ne!(
        unsafe { EmptyClipboard() },
        0,
        "EmptyClipboard failed (Win32 error {})",
        unsafe { GetLastError() }
    );
    let hmem = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) };
    assert!(!hmem.is_null(), "GlobalAlloc failed");
    let locked = unsafe { GlobalLock(hmem) };
    assert!(!locked.is_null(), "GlobalLock failed");
    unsafe {
        ptr::copy_nonoverlapping(bytes.as_ptr(), locked as *mut u8, bytes.len());
        GlobalUnlock(hmem);
    }
    let placed = unsafe { SetClipboardData(format, hmem as HANDLE) };
    if placed.is_null() {
        let err = unsafe { GetLastError() };
        unsafe {
            GlobalFree(hmem);
        }
        panic!("SetClipboardData({format}) failed (Win32 error {err})");
    }
}

fn set_win32_unicodetext(text: &str) {
    let mut units: Vec<u16> = text.encode_utf16().collect();
    units.push(0);
    let mut bytes = Vec::with_capacity(units.len() * 2);
    for unit in units {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    set_win32_clipboard_bytes(CF_UNICODETEXT, &bytes);
}

fn set_win32_cf_text(ascii: &[u8]) {
    let mut bytes = ascii.to_vec();
    bytes.push(0);
    set_win32_clipboard_bytes(CF_TEXT, &bytes);
}

fn read_win32_unicodetext() -> String {
    let _guard = OpenClipboardGuard::open();
    let handle = unsafe { GetClipboardData(CF_UNICODETEXT) };
    assert!(!handle.is_null(), "CF_UNICODETEXT not present on clipboard");
    let hglobal = handle as HGLOBAL;
    let size = unsafe { GlobalSize(hglobal) };
    let locked = unsafe { GlobalLock(hglobal) };
    assert!(!locked.is_null(), "GlobalLock failed");
    let raw = unsafe { std::slice::from_raw_parts(locked as *const u8, size) };
    let mut units = Vec::new();
    for pair in raw.chunks_exact(2) {
        let unit = u16::from_le_bytes([pair[0], pair[1]]);
        if unit == 0 {
            break;
        }
        units.push(unit);
    }
    unsafe {
        GlobalUnlock(hglobal);
    }
    String::from_utf16(&units).expect("valid UTF-16LE clipboard text")
}

fn wait_for_json(path: &Path, timeout: Duration) -> Value {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Ok(bytes) = fs::read(path)
            && let Ok(val) = serde_json::from_slice(&bytes)
        {
            return val;
        }
        thread::sleep(Duration::from_millis(20));
    }
    panic!("timed out waiting for {}", path.display());
}

fn eval_step(artifacts: &Path, label: &str, elisp: &str) -> Result<Value, String> {
    let result_path = artifacts.join("result.json");
    let _ = fs::remove_file(&result_path);
    let staging_path = artifacts.join("step.el.staging");
    let step_path = artifacts.join("step.el");
    fs::write(&staging_path, elisp).map_err(|err| format!("write {label}: {err}"))?;
    fs::rename(&staging_path, &step_path).map_err(|err| format!("publish {label}: {err}"))?;
    let result = wait_for_json(&result_path, Duration::from_secs(15));
    let _ = fs::remove_file(&result_path);
    if result["ok"] != true {
        return Err(format!("{label} failed: {result}"));
    }
    Ok(result["value"].clone())
}

fn exercise_windows_clipboard(artifacts: &Path) -> Result<(), String> {
    let ready = wait_for_json(&artifacts.join("ready.txt"), Duration::from_secs(30));
    if ready["window-system"] != "neo"
        || ready["system-type"] != "windows-nt"
        || ready["selection-coding-system"] != "utf-16le-dos"
    {
        return Err(format!("unexpected startup state: {ready}"));
    }

    // 1. Foreign CF_UNICODETEXT with CRLF + Unicode.
    set_win32_unicodetext("line1\r\nline2\r\ncaf\u{e9}\r\n\u{4e16}\u{754c}");
    let step1 = eval_step(
        artifacts,
        "cf-unicodetext-crlf",
        r#"(let* ((s (gui-get-selection 'CLIPBOARD 'STRING))
                  (cs (format "%s" last-coding-system-used))
                  (u (gui-get-selection 'CLIPBOARD 'UTF8_STRING)))
             `((str . ,s) (cs . ,cs) (utf8 . ,u)))"#,
    )?;
    assert_eq!(step1["str"], "line1\nline2\ncaf\u{e9}\n\u{4e16}\u{754c}");
    assert_eq!(step1["cs"], "utf-16le-dos");
    assert_eq!(step1["utf8"], "line1\nline2\ncaf\u{e9}\n\u{4e16}\u{754c}");

    // 2. Foreign CF_UNICODETEXT with lone CR and mixed CR/CRLF.
    set_win32_unicodetext("lone\rcr");
    let step2 = eval_step(
        artifacts,
        "cf-unicodetext-lone-cr",
        r#"(gui-get-selection 'CLIPBOARD 'STRING)"#,
    )?;
    assert_eq!(step2, "lone\rcr");

    set_win32_unicodetext("a\r\nb\rc\nd");
    let step3 = eval_step(
        artifacts,
        "cf-unicodetext-mixed",
        r#"(gui-get-selection 'CLIPBOARD 'STRING)"#,
    )?;
    assert_eq!(step3, "a\nb\rc\nd");

    // 3. Foreign CF_TEXT only (pure ASCII CRLF + lone CR).
    set_win32_cf_text(b"ascii\r\nline2\rlone\r\n");
    let step4 = eval_step(
        artifacts,
        "cf-text-only",
        r#"(let* ((s (gui-get-selection 'CLIPBOARD 'STRING))
                  (cs (format "%s" last-coding-system-used)))
             `((str . ,s) (cs . ,cs)))"#,
    )?;
    assert_eq!(step4["str"], "ascii\nline2\rlone\n");
    assert_eq!(step4["cs"], "raw-text");

    // 4. next-selection-coding-system / selection-coding-system overrides
    //    and inhibit-eol-conversion.
    set_win32_unicodetext("x\r\ny\rz\n");
    let step5 = eval_step(
        artifacts,
        "coding-overrides",
        r#"(let* ((next-res (progn
                              (setq next-selection-coding-system 'utf-16le-unix)
                              (list (gui-get-selection 'CLIPBOARD 'STRING)
                                    (null next-selection-coding-system)
                                    (format "%s" last-coding-system-used))))
                  (u8-res (let ((selection-coding-system 'utf-8-unix))
                            (list (gui-get-selection 'CLIPBOARD 'STRING)
                                  (format "%s" last-coding-system-used))))
                  (inh-res (let ((inhibit-eol-conversion t))
                             (gui-get-selection 'CLIPBOARD 'STRING)))
                  (err-res (condition-case err
                               (let ((next-selection-coding-system 'no-conversion))
                                 (gui-get-selection 'CLIPBOARD 'STRING)
                                 "no-error")
                             (error (format "%s" (car err))))))
             `((next-str . ,(nth 0 next-res))
               (next-cleared . ,(if (nth 1 next-res) t :json-false))
               (next-cs . ,(nth 2 next-res))
               (u8-str . ,(nth 0 u8-res))
               (u8-cs . ,(nth 1 u8-res))
               (inhibited . ,inh-res)
               (err-noconv . ,err-res)))"#,
    )?;
    assert_eq!(step5["next-str"], "x\ny\rz\n");
    assert_eq!(step5["next-cleared"], true);
    assert_eq!(step5["next-cs"], "utf-16le-dos");
    assert_eq!(step5["u8-str"], "x\ny\rz\n");
    assert_eq!(step5["u8-cs"], "utf-8-dos");
    assert_eq!(step5["inhibited"], "x\r\ny\rz\n");
    assert_eq!(step5["err-noconv"], "error");

    // 5. Encode side (LF -> CRLF on Win32 clipboard) + self-owned readback.
    let step6 = eval_step(
        artifacts,
        "encode-and-self-read",
        r#"(progn
             (gui-set-selection 'CLIPBOARD "from\nneomacs\rlone")
             (gui-get-selection 'CLIPBOARD 'STRING))"#,
    )?;
    assert_eq!(step6, "from\nneomacs\rlone");
    assert_eq!(read_win32_unicodetext(), "from\r\nneomacs\rlone");
    Ok(())
}

#[test]
fn native_windows_clipboard_normalizes_crlf_and_preserves_lone_cr() {
    let root = neomacs_infra::workspace_root();
    let artifacts = neomacs_test_env::TestScratchDir::new("gui-clipboard-windows")
        .expect("create owned GUI scratch");
    let binary = std::env::var_os("NEOMACS_GUI_TEST_BINARY")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target/release-fast/neomacs.exe"));

    // Batch mode (`window-system' nil) must return nil silently without
    // emitting `w32-get-clipboard-data:(void-function w32-get-clipboard-data)'.
    let batch = std::process::Command::new(&binary)
        .args([
            "-Q",
            "--batch",
            "--eval",
            "(princ (prin1-to-string (gui-get-selection 'CLIPBOARD 'STRING)))",
        ])
        .output()
        .expect("run neomacs --batch gui-get-selection check");
    assert!(
        batch.status.success(),
        "batch gui-get-selection failed: status={:?} stdout={:?} stderr={:?}",
        batch.status,
        String::from_utf8_lossy(&batch.stdout),
        String::from_utf8_lossy(&batch.stderr),
    );
    assert_eq!(String::from_utf8_lossy(&batch.stdout).trim(), "nil");
    let batch_stderr = String::from_utf8_lossy(&batch.stderr);
    assert!(
        !batch_stderr.contains("w32-get-clipboard-data"),
        "batch gui-get-selection emitted w32-get-clipboard-data error: {batch_stderr:?}"
    );

    let plan = GuiTestPlan::new(
        GuiBackend::Windows,
        &root,
        &artifacts,
        GuiScenario::new(
            "native-display-windows-clipboard",
            root.join("crates/neomacs-gui-tests/fixtures/native-windows-clipboard.el"),
        ),
    )
    .with_program(binary)
    .with_env(
        "NEOMACS_WINDOWS_CLIPBOARD_CONTROL",
        artifacts.to_string_lossy(),
    );

    let (run, observation) = thread::scope(|scope| {
        let run = scope.spawn(|| {
            plan.run_with(
                &mut ProcessGuiCommandRunner,
                GuiRunOptions::with_timeout(Duration::from_secs(60)),
            )
        });
        let observation = exercise_windows_clipboard(&artifacts);
        let _ = fs::write(artifacts.join("done.txt"), "done");
        (run.join().expect("runner thread"), observation)
    });

    assert!(observation.is_ok(), "{observation:?}");
    let result = run.expect("run windows clipboard contract");
    assert_eq!(result.exit_code, Some(0), "{result:#?}");
    assert!(!result.timed_out, "{result:#?}");
}
