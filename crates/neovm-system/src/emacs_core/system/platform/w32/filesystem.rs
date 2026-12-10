//! Safe-facing Windows filesystem operations with GNU Emacs semantics.
//!
//! Rust's standard library deliberately gives `remove_file` POSIX-like
//! behavior on modern Windows: after `DeleteFileW` rejects a read-only file,
//! it retries with `FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE`. GNU's
//! `sys_unlink` instead clears the read-only attribute with `_wchmod` before
//! unlinking (and removes directory symlinks via `_wrmdir`). Besides affecting
//! failure behavior, that preparation is observable through
//! `ReadDirectoryChangesW` and is part of GNU's file-notification contract.
//!
//! Similarly, GNU's `symlink` (`src/w32.c:1197-1244, 6106-6225`) calls
//! `CreateSymbolicLinkW` with `SYMBOLIC_LINK_FLAG_ALLOW_UNPRIVILEGED_CREATE`,
//! selects `SYMBOLIC_LINK_FLAG_DIRECTORY` when the target is an existing
//! directory (resolved relative to the link's parent when relative) or ends
//! in a directory separator, retries after enabling
//! `SeCreateSymbolicLinkPrivilege` when denied, and maps Win32 errors to
//! POSIX `errno` values.

#[cfg(windows)]
use std::fs;
#[cfg(windows)]
use std::path::{Path, PathBuf};

/// Map a Win32 `GetLastError()` code from `CreateSymbolicLinkW` to the exact
/// POSIX `errno` used by GNU Emacs 31.1 `symlink` (`src/w32.c:6190-6220`).
pub(crate) const fn map_symlink_win32_error(w32err: u32) -> i32 {
    match w32err {
        // ERROR_SUCCESS (0): GNU notes CreateSymbolicLink can return FALSE with
        // ERROR_SUCCESS when link and target name the same file (`w32.c:6192-6196`).
        // ERROR_FILE_EXISTS (80) / ERROR_ALREADY_EXISTS (183).
        0 | 80 | 183 => libc::EEXIST,
        // ERROR_ACCESS_DENIED (5).
        5 => libc::EACCES,
        // ERROR_FILE_NOT_FOUND (2), ERROR_PATH_NOT_FOUND (3),
        // ERROR_BAD_NETPATH (53), ERROR_INVALID_REPARSE_DATA (4392).
        2 | 3 | 53 | 4392 => libc::ENOENT,
        // ERROR_DIRECTORY (267).
        267 => libc::EISDIR,
        // ERROR_PRIVILEGE_NOT_HELD (1314), ERROR_NOT_ALL_ASSIGNED (1300).
        1314 | 1300 => libc::EPERM,
        // ERROR_DISK_FULL (112).
        112 => libc::ENOSPC,
        _ => libc::EINVAL,
    }
}

/// Whether `target` is absolute in GNU `w32.c:6146` (`IS_DIRECTORY_SEP(s[0])
/// || IS_DEVICE_SEP(s[1])`), so relative directory probing should NOT prepend
/// `linkname`'s parent directory.
pub(crate) fn windows_symlink_target_is_absolute(target: &str) -> bool {
    let bytes = target.as_bytes();
    matches!(bytes.first(), Some(b'/' | b'\\'))
        || (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
}

/// Normalize a Lisp symlink target for `CreateSymbolicLinkW` (`w32.c:6126-6130,
/// 6173-6179`):
/// - Empty targets return `None` (caller reports `ENOENT`).
/// - `/` is converted to `\` because Windows reparse points require native
///   backslashes for path resolution.
/// - A trailing separator hints `SYMBOLIC_LINK_FLAG_DIRECTORY` even for
///   dangling targets and is stripped from the stored target string (except for
///   bare root `\` or drive roots like `C:\`).
pub(crate) fn prepare_windows_symlink_target(target: &str) -> Option<(String, bool)> {
    if target.is_empty() {
        return None;
    }
    let ends_in_sep = target.ends_with('/') || target.ends_with('\\');
    let mut native = target.replace('/', "\\");
    if ends_in_sep {
        let is_drive_root = native.len() == 3
            && native.as_bytes()[0].is_ascii_alphabetic()
            && native.as_bytes()[1] == b':'
            && native.as_bytes()[2] == b'\\';
        if native.len() > 1 && !is_drive_root {
            native.pop();
        }
    }
    Some((native, ends_in_sep))
}

/// Delete one non-directory filesystem entry like GNU's `sys_unlink`
/// (`src/w32.c:5028-5069`), including directory symlinks via `remove_dir`.
///
/// Keep the Windows policy here so portable file-I/O callers cannot silently
/// bypass it by choosing `std::fs::remove_file` directly. The operation uses
/// safe standard-library APIs; `Permissions` preserves all other Windows file
/// attributes while changing only the read-only bit.
#[cfg(windows)]
pub(crate) fn unlink(path: &Path) -> std::io::Result<()> {
    use std::os::windows::fs::FileTypeExt;

    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink_dir() {
        return fs::remove_dir(path);
    }
    if !metadata.file_type().is_symlink() && metadata.permissions().readonly() {
        let mut permissions = metadata.permissions();
        permissions.set_readonly(false);
        fs::set_permissions(path, permissions)?;
    }
    fs::remove_file(path)
}

#[cfg(windows)]
fn to_wide_nul(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// RAII guard that enables `SeCreateSymbolicLinkPrivilege` on the current
/// process token and restores the previous privilege state on drop (GNU
/// `src/w32.c:1233-1244`).
#[cfg(windows)]
struct SymlinkPrivilegeGuard {
    token: windows_sys::Win32::Foundation::HANDLE,
    previous: windows_sys::Win32::Security::TOKEN_PRIVILEGES,
}

#[cfg(windows)]
impl SymlinkPrivilegeGuard {
    fn try_enable() -> Option<Self> {
        use std::mem::size_of;
        use windows_sys::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, GetLastError, LUID};
        use windows_sys::Win32::Security::{
            AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW,
            SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
        };
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

        let mut token = std::ptr::null_mut();
        // SAFETY: `GetCurrentProcess()` returns a pseudo-handle valid for the
        // calling process; `token` receives the opened handle on success.
        let opened = unsafe {
            OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
                &mut token,
            )
        };
        if opened == 0 || token.is_null() {
            return None;
        }
        let priv_name = to_wide_nul("SeCreateSymbolicLinkPrivilege");
        let mut luid = LUID {
            LowPart: 0,
            HighPart: 0,
        };
        // SAFETY: `priv_name` is nul-terminated UTF-16 and `luid` is writable.
        if unsafe { LookupPrivilegeValueW(std::ptr::null(), priv_name.as_ptr(), &mut luid) } == 0 {
            unsafe { CloseHandle(token) };
            return None;
        }
        let new_state = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: luid,
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };
        let mut previous = TOKEN_PRIVILEGES {
            PrivilegeCount: 0,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: LUID {
                    LowPart: 0,
                    HighPart: 0,
                },
                Attributes: 0,
            }],
        };
        let mut return_len: u32 = 0;
        // SAFETY: `token` is a valid token handle with `TOKEN_ADJUST_PRIVILEGES |
        // TOKEN_QUERY`, and `new_state`/`previous` are valid single-entry
        // `TOKEN_PRIVILEGES` structs.
        let ok = unsafe {
            AdjustTokenPrivileges(
                token,
                0,
                &new_state,
                size_of::<TOKEN_PRIVILEGES>() as u32,
                &mut previous,
                &mut return_len,
            )
        };
        if ok == 0 || unsafe { GetLastError() } != ERROR_SUCCESS {
            unsafe { CloseHandle(token) };
            return None;
        }
        Some(Self { token, previous })
    }
}

#[cfg(windows)]
impl Drop for SymlinkPrivilegeGuard {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::Security::AdjustTokenPrivileges;
        // SAFETY: `self.token` is an open handle owned by this guard and
        // `self.previous` was populated by `AdjustTokenPrivileges`.
        unsafe {
            let _ = AdjustTokenPrivileges(
                self.token,
                0,
                &self.previous,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            CloseHandle(self.token);
        }
    }
}

/// Create a Windows symbolic link at `link_path` pointing to `target`,
/// matching GNU Emacs 31.1 `symlink` (`src/w32.c:1197-1244, 6106-6225`).
///
/// Returns `Err(posix_errno)` mapped per `w32.c:6190-6220`.
#[cfg(windows)]
pub(crate) fn symlink(target: &str, link_path: &Path) -> Result<(), i32> {
    use windows_sys::Win32::Foundation::{ERROR_INVALID_PARAMETER, GetLastError};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateSymbolicLinkW, SYMBOLIC_LINK_FLAG_ALLOW_UNPRIVILEGED_CREATE,
        SYMBOLIC_LINK_FLAG_DIRECTORY,
    };

    let Some((native_target, ends_in_sep)) = prepare_windows_symlink_target(target) else {
        return Err(libc::ENOENT);
    };

    let is_dir = if ends_in_sep {
        true
    } else {
        let probe_path = if windows_symlink_target_is_absolute(target) {
            PathBuf::from(&native_target)
        } else {
            link_path
                .parent()
                .map(|parent| parent.join(&native_target))
                .unwrap_or_else(|| PathBuf::from(&native_target))
        };
        fs::metadata(&probe_path).is_ok_and(|meta| meta.is_dir())
    };

    let link_native = link_path.to_string_lossy().replace('/', "\\");
    let link_w = to_wide_nul(&link_native);
    let target_w = to_wide_nul(&native_target);

    let base_flags = if is_dir {
        SYMBOLIC_LINK_FLAG_DIRECTORY
    } else {
        0
    };
    let flags_with_unpriv = base_flags | SYMBOLIC_LINK_FLAG_ALLOW_UNPRIVILEGED_CREATE;

    // SAFETY: `link_w` and `target_w` are nul-terminated UTF-16 buffers.
    if unsafe { CreateSymbolicLinkW(link_w.as_ptr(), target_w.as_ptr(), flags_with_unpriv) } {
        return Ok(());
    }
    let mut w32err = unsafe { GetLastError() };

    // Pre-14972 Windows rejects `SYMBOLIC_LINK_FLAG_ALLOW_UNPRIVILEGED_CREATE`
    // with `ERROR_INVALID_PARAMETER`; retry with `base_flags` alone.
    let effective_flags = if w32err == ERROR_INVALID_PARAMETER {
        if unsafe { CreateSymbolicLinkW(link_w.as_ptr(), target_w.as_ptr(), base_flags) } {
            return Ok(());
        }
        w32err = unsafe { GetLastError() };
        base_flags
    } else {
        flags_with_unpriv
    };

    // Match GNU `w32.c:1233-1244`: if denied, try enabling
    // `SeCreateSymbolicLinkPrivilege` and retry once.
    if let Some(_priv_guard) = SymlinkPrivilegeGuard::try_enable() {
        if unsafe { CreateSymbolicLinkW(link_w.as_ptr(), target_w.as_ptr(), effective_flags) } {
            return Ok(());
        }
        w32err = unsafe { GetLastError() };
    }

    Err(map_symlink_win32_error(w32err))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gnu_w32_symlink_error_mapping_matches_source_contract() {
        // GNU src/w32.c:6190-6220
        assert_eq!(map_symlink_win32_error(0), libc::EEXIST);
        assert_eq!(map_symlink_win32_error(80), libc::EEXIST);
        assert_eq!(map_symlink_win32_error(183), libc::EEXIST);
        assert_eq!(map_symlink_win32_error(5), libc::EACCES);
        assert_eq!(map_symlink_win32_error(2), libc::ENOENT);
        assert_eq!(map_symlink_win32_error(3), libc::ENOENT);
        assert_eq!(map_symlink_win32_error(53), libc::ENOENT);
        assert_eq!(map_symlink_win32_error(4392), libc::ENOENT);
        assert_eq!(map_symlink_win32_error(267), libc::EISDIR);
        assert_eq!(map_symlink_win32_error(1314), libc::EPERM);
        assert_eq!(map_symlink_win32_error(1300), libc::EPERM);
        assert_eq!(map_symlink_win32_error(112), libc::ENOSPC);
        assert_eq!(map_symlink_win32_error(9999), libc::EINVAL);
    }

    #[test]
    fn windows_symlink_target_preparation_matches_gnu_w32() {
        assert_eq!(prepare_windows_symlink_target(""), None);
        assert_eq!(
            prepare_windows_symlink_target("sub/file.txt"),
            Some((r"sub\file.txt".to_string(), false))
        );
        assert_eq!(
            prepare_windows_symlink_target("sub/dir/"),
            Some((r"sub\dir".to_string(), true))
        );
        assert_eq!(
            prepare_windows_symlink_target("C:/"),
            Some((r"C:\".to_string(), true))
        );
        assert!(windows_symlink_target_is_absolute("C:/foo"));
        assert!(windows_symlink_target_is_absolute("/foo"));
        assert!(windows_symlink_target_is_absolute(r"\foo"));
        assert!(!windows_symlink_target_is_absolute("rel/path"));
        assert!(!windows_symlink_target_is_absolute("a"));
    }
}
