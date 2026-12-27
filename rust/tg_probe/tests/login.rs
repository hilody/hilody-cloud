//! The account commands, offline: what they refuse before reaching the network.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::process::Command;

#[test]
fn real_numbers_and_codes_are_never_taken_from_the_command_line() {
    let home = std::env::temp_dir().join(format!("tg-probe-login-{}", std::process::id()));
    let folder = home.join(".config/hilody-telegram");
    let _ = fs::remove_dir_all(&home);
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&folder)
        .unwrap();
    let env = folder.join("dev.env");
    fs::write(&env, "TG_API_ID=1\nTG_API_HASH=feedfacefeedface\n").unwrap();
    fs::set_permissions(&env, fs::Permissions::from_mode(0o600)).unwrap();

    let cases: [(&[&str], &str); 7] = [
        (&["login", "--phone", "84901234567"], "gõ tay"),
        (&["login", "--code", "13579"], "gõ tay"),
        // Without a terminal nobody is typing.
        (&["login"], "trong terminal"),
        (&["login", "--qr"], "trong terminal"),
        (
            &[
                "login",
                "--env",
                "test",
                "--phone",
                "84901234567",
                "--code",
                "1",
            ],
            "chỉ nhận số thử",
        ),
        (&["login", "--env", "test"], "thêm --phone"),
        (&["whoami", "--as", "account"], "not signed in"),
    ];
    for (args, wanted) in cases {
        let output = Command::new(env!("CARGO_BIN_EXE_tg_probe"))
            .args(args)
            .env("HOME", &home)
            .output()
            .unwrap();
        let text = String::from_utf8([output.stdout, output.stderr].concat()).unwrap();
        assert!(!output.status.success(), "{args:?}");
        assert!(text.contains(wanted), "{args:?}: {text}");
        for secret in ["84901234567", "13579", "feedface"] {
            assert!(!text.contains(secret), "{args:?}: {text}");
        }
    }
    // No session and no lock was left behind by any of them.
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
    fs::remove_dir_all(&home).unwrap();
}
