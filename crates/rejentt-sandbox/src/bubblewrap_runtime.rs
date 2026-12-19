//! Trusted system Bubblewrap selection for the Linux backend.
//!
//! The executable lookup and replacement checks are adapted from OpenAI Codex
//! `codex-rs/sandboxing/src/bwrap.rs` at commit
//! `68d847b07bcc38a7ca8cbf623f74bb0abefcf962` (Apache-2.0). This Rejentt port
//! keeps the fixed profile and rejects candidates the current user can replace.
//! Modified for Rejentt by separating helper selection from Codex permission
//! types and failing closed when no trusted system helper is available.

use std::ffi::CString;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

const BWRAP_PROGRAM: &str = "bwrap";
const SYSTEM_PATHS: &[&str] = &["/usr/bin", "/bin"];
const GENERAL_EXEC_BWRAP_FLAGS: &[&str] = &[
    "--as-pid-1",
    "--unshare-user",
    "--unshare-pid",
    "--unshare-ipc",
    "--unshare-net",
    "--cap-drop",
    "--ro-bind-fd",
    "--bind-fd",
    "--seccomp",
    "--json-status-fd",
];

pub(super) fn resolve_system_bubblewrap() -> io::Result<PathBuf> {
    let cwd = std::env::current_dir()?;
    find_trusted_executable(BWRAP_PROGRAM, system_search_paths(), &cwd).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "no trusted Bubblewrap executable was found on PATH or in system paths",
        )
    })
}

/// Select a trusted system helper only when it implements the command semantics required by
/// Codex's pinned Linux launcher. The legacy fixed profiles retain their existing resolver.
pub(super) fn resolve_general_exec_bubblewrap() -> io::Result<PathBuf> {
    let cwd = std::env::current_dir()?;
    for search_path in system_search_paths() {
        let Some(candidate) = find_trusted_executable(BWRAP_PROGRAM, [search_path], &cwd) else {
            continue;
        };
        if system_bubblewrap_supports_general_exec(&candidate) {
            return Ok(candidate);
        }
    }
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "no trusted system Bubblewrap with PID 1 and descriptor-mount support was found",
    ))
}

fn system_search_paths() -> Vec<PathBuf> {
    let mut search_paths = std::env::var_os("PATH")
        .as_deref()
        .map(std::env::split_paths)
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    for path in SYSTEM_PATHS {
        let path = PathBuf::from(path);
        if !search_paths.contains(&path) {
            search_paths.push(path);
        }
    }
    search_paths
}

fn system_bubblewrap_supports_general_exec(path: &Path) -> bool {
    let Ok(output) = std::process::Command::new(path)
        .arg("--help")
        .env_clear()
        .output()
    else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    let help = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    GENERAL_EXEC_BWRAP_FLAGS
        .iter()
        .all(|flag| help.contains(flag))
}

fn find_trusted_executable(
    program: &str,
    search_paths: impl IntoIterator<Item = PathBuf>,
    cwd: &Path,
) -> Option<PathBuf> {
    let cwd = std::fs::canonicalize(cwd).ok()?;
    let cwd_is_root = cwd.parent().is_none();

    search_paths.into_iter().find_map(|search_path| {
        let search_path = if search_path.is_absolute() {
            search_path
        } else {
            cwd.join(search_path)
        };
        let candidate = search_path.join(program);
        let resolved = std::fs::canonicalize(candidate).ok()?;
        let metadata = std::fs::metadata(&resolved).ok()?;
        if !metadata.is_file()
            || metadata.permissions().mode() & 0o111 == 0
            || (!cwd_is_root && resolved.starts_with(&cwd))
            || current_user_can_modify(&resolved).unwrap_or(true)
            || path_is_replaceable(&resolved)
        {
            return None;
        }
        Some(resolved)
    })
}

fn path_is_replaceable(path: &Path) -> bool {
    path.ancestors().any(|child| {
        let Some(file_name) = child.file_name() else {
            return false;
        };
        let Some(parent) = child.parent() else {
            return false;
        };
        let Ok(parent) = std::fs::canonicalize(parent) else {
            return true;
        };
        let child = parent.join(file_name);
        current_user_can_modify(&parent).unwrap_or(true)
            && sticky_directory_allows_replacement(&parent, &child).unwrap_or(true)
    })
}

fn current_user_can_modify(path: &Path) -> io::Result<bool> {
    let metadata = std::fs::metadata(path)?;
    // The owner can change mode bits before replacing an otherwise read-only path.
    // SAFETY: geteuid has no preconditions.
    if metadata.uid() == unsafe { libc::geteuid() } {
        return Ok(true);
    }
    access_with_effective_ids(path, libc::W_OK)
}

fn sticky_directory_allows_replacement(parent: &Path, child: &Path) -> io::Result<bool> {
    // SAFETY: geteuid has no preconditions.
    let effective_uid = unsafe { libc::geteuid() };
    if effective_uid == 0 {
        return Ok(true);
    }
    let parent_metadata = std::fs::metadata(parent)?;
    if parent_metadata.mode() & libc::S_ISVTX == 0 || parent_metadata.uid() == effective_uid {
        return Ok(true);
    }
    Ok(std::fs::symlink_metadata(child)?.uid() == effective_uid)
}

fn access_with_effective_ids(path: &Path, mode: libc::c_int) -> io::Result<bool> {
    let path = CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: `path` is NUL-terminated and remains alive for the syscall; the
    // call does not retain the pointer. AT_EACCESS checks the current effective IDs.
    let result = unsafe {
        libc::syscall(
            libc::SYS_faccessat2,
            libc::AT_FDCWD,
            path.as_ptr(),
            mode,
            libc::AT_EACCESS,
        )
    };
    if result == 0 {
        return Ok(true);
    }
    let error = io::Error::last_os_error();
    if error.kind() == io::ErrorKind::PermissionDenied {
        Ok(false)
    } else {
        Err(error)
    }
}

#[cfg(test)]
mod tests {
    use super::{find_trusted_executable, system_bubblewrap_supports_general_exec};
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use uuid::Uuid;

    #[test]
    fn skips_user_replaceable_path_candidates_and_selects_trusted_system_executable() {
        let root = std::env::temp_dir().join(format!("rejentt-bwrap-path-{}", Uuid::new_v4()));
        let untrusted = root.join("untrusted");
        fs::create_dir_all(&untrusted).unwrap();
        let payload = untrusted.join("true");
        fs::write(&payload, b"untrusted executable candidate").unwrap();
        fs::set_permissions(&payload, fs::Permissions::from_mode(0o755)).unwrap();

        let selected = find_trusted_executable(
            "true",
            [untrusted, PathBuf::from("/usr/bin")],
            Path::new("/"),
        )
        .expect("the trusted system candidate should be selected");

        assert_eq!(selected, fs::canonicalize("/usr/bin/true").unwrap());
        assert_ne!(selected, payload);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_candidates_from_the_current_workspace_even_when_resolved() {
        let root = std::env::temp_dir().join(format!("rejentt-bwrap-cwd-{}", Uuid::new_v4()));
        let bin = root.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let executable = bin.join("probe");
        fs::write(&executable, b"workspace executable candidate").unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();

        let selected = find_trusted_executable("probe", [bin], &root);

        assert!(selected.is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn canonicalizes_system_aliases_before_launch_selection() {
        let alias = [PathBuf::from("/bin"), PathBuf::from("/usr/bin")]
            .into_iter()
            .find(|path| path.join("true").is_file())
            .expect("a standard Linux path should provide true for this path-resolution test");

        let selected = find_trusted_executable("true", [alias], Path::new("/")).unwrap();

        assert_eq!(selected, fs::canonicalize("/usr/bin/true").unwrap());
    }

    #[test]
    fn system_helper_selection_requires_the_full_general_exec_contract() {
        let root =
            std::env::temp_dir().join(format!("rejentt-bwrap-features-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let executable = root.join("bwrap");
        fs::write(
            &executable,
            format!(
                "#!/bin/sh\nprintf '%s\\n' '{}'\n",
                super::GENERAL_EXEC_BWRAP_FLAGS.join("' '")
            ),
        )
        .unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(system_bubblewrap_supports_general_exec(&executable));

        fs::write(
            &executable,
            "#!/bin/sh\nprintf '%s\\n' '--bind-fd --seccomp'\n",
        )
        .unwrap();
        assert!(!system_bubblewrap_supports_general_exec(&executable));
        fs::remove_dir_all(root).unwrap();
    }
}
