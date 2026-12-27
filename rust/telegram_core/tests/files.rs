#![allow(clippy::unwrap_used)]

use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use telegram_core::files::{read_private, write_private, FileError, SessionLock};

mod common;
use common::TempDir;

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o7777
}

fn chmod(path: &Path, mode: u32) {
    fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
}

#[test]
fn a_written_file_is_owner_only_and_reads_back() {
    let dir = TempDir::new();
    let path = dir.join("session.json");
    assert_eq!(read_private(&path), Ok(None));
    write_private(&path, b"one").unwrap();
    write_private(&path, b"two").unwrap();
    assert_eq!(mode(&path), 0o600);
    assert_eq!(read_private(&path), Ok(Some(b"two".to_vec())));
}

#[test]
fn readable_by_others_is_refused() {
    let dir = TempDir::new();
    let path = dir.join("session.json");
    write_private(&path, b"secret").unwrap();
    chmod(&path, 0o644);
    assert_eq!(read_private(&path), Err(FileError::Insecure));
    chmod(&path, 0o600);
    chmod(dir.path(), 0o755);
    assert_eq!(read_private(&path), Err(FileError::Insecure));
    assert_eq!(write_private(&path, b"new"), Err(FileError::Insecure));
    assert!(matches!(
        SessionLock::acquire(&path),
        Err(FileError::Insecure)
    ));
    chmod(dir.path(), 0o700);
}

#[test]
fn a_failed_write_keeps_the_old_file() {
    let dir = TempDir::new();
    let path = dir.join("session.json");
    write_private(&path, b"old").unwrap();
    // A folder where the temporary file goes makes the write fail half way.
    fs::create_dir(dir.join("session.json.tmp")).unwrap();
    assert!(write_private(&path, b"new").is_err());
    assert_eq!(read_private(&path), Ok(Some(b"old".to_vec())));
}

/// Run by `files_are_600_even_with_an_open_umask` in a new process.
#[test]
fn child_writes_a_file() {
    let Some(path) = std::env::var_os("WRITE_CHILD_PATH") else {
        return;
    };
    write_private(&PathBuf::from(path), b"secret").unwrap();
}

#[test]
fn files_are_600_even_with_an_open_umask() {
    let dir = TempDir::new();
    let path = dir.join("session.json");
    let status = Command::new("sh")
        .args(["-c", "umask 000; exec \"$0\" --exact child_writes_a_file"])
        .arg(std::env::current_exe().unwrap())
        .env("WRITE_CHILD_PATH", &path)
        .status()
        .unwrap();
    assert!(status.success());
    assert_eq!(mode(&path), 0o600);
}

/// Run by `a_second_process_is_refused` in a new process; does nothing alone.
#[test]
fn child_tries_the_lock() {
    let Some(path) = std::env::var_os("LOCK_CHILD_PATH") else {
        return;
    };
    let outcome = SessionLock::acquire(&PathBuf::from(path));
    assert!(matches!(outcome, Err(FileError::Locked)));
}

#[test]
fn a_second_process_is_refused() {
    let dir = TempDir::new();
    let path = dir.join("session.json");
    let held = SessionLock::acquire(&path).unwrap();
    let child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child_tries_the_lock"])
        .env("LOCK_CHILD_PATH", &path)
        .output()
        .unwrap();
    assert!(
        child.status.success(),
        "{}",
        String::from_utf8_lossy(&child.stdout)
    );
    assert!(String::from_utf8_lossy(&child.stdout).contains("1 passed"));
    drop(held);
    assert!(SessionLock::acquire(&path).is_ok());
}
