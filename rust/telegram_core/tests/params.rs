//! Apart from the connection tests: a test that starts processes would hand
//! them copies of those tests' sockets.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

use telegram_core::connection::connection_params;

mod common;
use common::TempDir;

/// Run by `building_a_pool_starts_no_process` in a new process.
#[test]
fn child_builds_the_params() {
    if std::env::var_os("PARAMS_CHILD").is_some() {
        assert_eq!(connection_params().device_model, "Hilody");
    }
}

#[test]
fn building_a_pool_starts_no_process() {
    let dir = TempDir::new();
    let marker = dir.join("ran");
    for name in ["getconf", "lsb_release"] {
        let fake = dir.join(name);
        fs::write(&fake, format!("#!/bin/sh\n: > {}\n", marker.display())).unwrap();
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child_builds_the_params"])
        .env("PARAMS_CHILD", "1")
        .env("PATH", dir.path())
        .status()
        .unwrap();
    assert!(status.success());
    assert!(!marker.exists());
}
