//! Every command, offline, with made-up secrets: none of them may be printed.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use grammers_session::Session;
use telegram_core::session::TgSession;
use telegram_core::{Env, Kind};

const HASH: &str = "feedfacefeedfacefeedfacefeedface";
const TOKEN: &str = "777000111:AAFakeTokenFakeTokenFakeTokenXY";
const SECRETS: [&str; 8] = [
    "31415926",
    HASH,
    TOKEN,
    "AAFakeToken",
    "secretchannel",
    "1357924680",
    "8642097531",
    "SecretInvite",
];
/// A closed port: every connection is refused at once.
const NOWHERE: &str = "127.0.0.1:1";

struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("tg-probe-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(root.join(".config/hilody-telegram"))
            .unwrap();
        Self(root)
    }

    fn write(&self, name: &str, content: &[u8]) {
        let path = self.0.join(".config/hilody-telegram").join(name);
        fs::write(&path, content).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    }

    fn run(&self, args: &[&str]) -> (bool, String) {
        let output = Command::new(env!("CARGO_BIN_EXE_tg_probe"))
            .args(args)
            .current_dir(&self.0)
            .env("HOME", &self.0)
            .env("HILODY_TG_PING_ADDR", NOWHERE)
            .output()
            .unwrap();
        let text = [output.stdout, output.stderr].concat();
        (output.status.success(), String::from_utf8(text).unwrap())
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A bot session whose datacenters all point at the closed port.
async fn session(kind: Kind) -> Vec<u8> {
    let saved = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&saved);
    let save = Box::new(move |bytes: &[u8]| {
        *sink.lock().unwrap() = bytes.to_vec();
        Ok(())
    });
    let session = TgSession::new_as(kind, Env::Prod, None, save).unwrap();
    for id in 1..=5 {
        let mut dc = session.dc_option(id).unwrap().unwrap();
        dc.ipv4 = NOWHERE.parse().unwrap();
        dc.auth_key = Some([9; 256]);
        session.set_dc_option(&dc).await.unwrap();
    }
    let bytes = saved.lock().unwrap().clone();
    bytes
}

const COMMANDS: [&[&str]; 20] = [
    &["ping"],
    &["bot-login"],
    &["whoami"],
    &["bot-watch", "1"],
    &["logout"],
    &["bot-add"],
    &["bot-start"],
    &["bot-walk", "0"],
    &["bot-walk", "1"],
    &["bot-log", "1"],
    &["bot-topics", "1"],
    &["bot-log", "1", "--no-force"],
    &["range", "1", "5", "0", "10"],
    &["verify", "1", "5"],
    &["bench", "1"],
    &["bench-first", "1", "5"],
    &["heads", "1"],
    &["stale", "1", "5"],
    &["net", "1", "5", "cut"],
    &["nonsense"],
];

const ACCOUNT_COMMANDS: [&[&str]; 11] = [
    &["chats"],
    &["songs", "1"],
    &["marks"],
    &["sponsored", "1"],
    &["range", "1", "5", "0", "10", "--as", "account"],
    &["verify", "1", "5", "--as", "account"],
    &["bench", "1", "--as", "account"],
    &["heads", "1", "--as", "account"],
    &["stale", "1", "5", "--as", "account"],
    &["net", "1", "5", "cut", "--as", "account"],
    &["watch", "1", "--as", "account"],
];

fn assert_clean(args: &[&str], text: &str) {
    for secret in SECRETS {
        assert!(!text.contains(secret), "{args:?} printed {secret}: {text}");
    }
}

#[tokio::test]
async fn no_command_prints_a_secret() {
    let home = Home::new("secrets");
    let env = format!("TG_API_ID=31415926\nTG_API_HASH={HASH}\nexport TG_BOT_TOKEN=\"{TOKEN}\"\n");
    home.write("dev.env", env.as_bytes());
    home.write(
        "links.txt",
        b"https://t.me/secretchannel/5\nhttps://t.me/c/1357924680/5\n\
          https://t.me/+SecretInvite\nsecretchannel\n",
    );
    home.write("session-bot.json", &session(Kind::Bot).await);
    home.write(
        "channels.json",
        br#"{"1":{"id":1357924680,"access_hash":8642097531,"message":5}}"#,
    );
    home.write("owner.json", br#"{"user":8642097531,"message":5}"#);
    for args in COMMANDS {
        let (_, text) = home.run(args);
        assert!(!text.is_empty(), "{args:?}");
        assert_clean(args, &text);
    }
    // The commands got as far as the network, not just a setup error.
    assert!(home.run(&["whoami"]).1.contains("network error"));
    let (_, added) = home.run(&["bot-add"]);
    assert!(added.contains("3: refused, an invite link"), "{added}");
    assert_clean(&["bot-add"], &added);
    // No bot session left: an account command that opened it would say so.
    fs::remove_file(home.0.join(".config/hilody-telegram/session-bot.json")).unwrap();
    home.write("session.json", &session(Kind::Account).await);
    home.write(
        "account-chats.json",
        br#"{"1":{"kind":"Channel","id":1357924680,"access_hash":8642097531,"migrated":false,"top_message":5}}"#,
    );
    fs::DirBuilder::new()
        .mode(0o700)
        .create(home.0.join("out"))
        .unwrap();
    fs::write(
        home.0.join("out/songs-1.json"),
        br#"{"chat":1357924680,"ids":[5]}"#,
    )
    .unwrap();
    for args in ACCOUNT_COMMANDS {
        let (ok, text) = home.run(args);
        // As far as the network, or the watch it cut.
        assert!(!ok && !text.contains("usage"), "{args:?}: {text}");
        assert!(!text.contains("not signed in"), "{args:?}: {text}");
        assert_clean(args, &text);
    }
    assert!(home.run(&["chats"]).1.contains("network error"));
    assert!(home.run(&["marks"]).1.contains("network error"));
}

#[test]
fn damaged_and_open_files_are_refused_without_quoting_them() {
    let home = Home::new("damaged");
    home.write("dev.env", format!("TG_API_ID={HASH}\n").as_bytes());
    let (ok, text) = home.run(&["ping"]);
    assert!(!ok && text.contains("TG_API_ID is not a number"), "{text}");
    assert_clean(&["ping"], &text);

    home.write("dev.env", b"TG_API_ID=31415926\n");
    home.write("session-bot.json", TOKEN.as_bytes());
    home.write("channels.json", TOKEN.as_bytes());
    for args in [["whoami"].as_slice(), &["bot-walk", "1"]] {
        let (ok, text) = home.run(args);
        assert!(!ok, "{text}");
        assert_clean(args, &text);
    }

    let path = home.0.join(".config/hilody-telegram/dev.env");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    let (ok, text) = home.run(&["ping"]);
    assert!(!ok && text.contains("refusing"), "{text}");
    assert!(Path::new(&path).exists());
}

#[tokio::test]
async fn a_link_that_could_not_be_checked_keeps_the_stored_channel() {
    let home = Home::new("keep");
    home.write("dev.env", b"TG_API_ID=31415926\n");
    home.write("links.txt", b"https://t.me/c/1357924680/5\n");
    home.write("session-bot.json", &session(Kind::Bot).await);
    home.write(
        "channels.json",
        br#"{"1":{"id":1357924680,"access_hash":8642097531,"message":5}}"#,
    );
    let (_, text) = home.run(&["bot-add"]);
    assert!(text.contains("failed: network error"), "{text}");
    let stored = fs::read_to_string(home.0.join(".config/hilody-telegram/channels.json")).unwrap();
    assert!(stored.contains("1357924680"), "{stored}");
}
