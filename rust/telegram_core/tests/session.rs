#![allow(clippy::unwrap_used)]

use std::fs;
use std::sync::{Arc, Mutex};

use grammers_session::types::DcOption;
use grammers_session::Session;
use telegram_core::files::FileError;
use telegram_core::session::{SessionError, TgSession};
use telegram_core::{Env, Kind};

mod common;
use common::TempDir;

/// Every saved form, in order.
type Saves = Arc<Mutex<Vec<Vec<u8>>>>;

fn recorded(env: Env, stored: Option<&[u8]>) -> (TgSession, Saves) {
    let saves = Saves::default();
    let sink = Arc::clone(&saves);
    let save = Box::new(move |bytes: &[u8]| {
        sink.lock().unwrap().push(bytes.to_vec());
        Ok(())
    });
    (TgSession::new(env, stored, save).unwrap(), saves)
}

fn open_error(env: Env, stored: &[u8]) -> SessionError {
    TgSession::new(env, Some(stored), Box::new(|_| Ok(()))).unwrap_err()
}

fn keyed(session: &TgSession, id: i32, byte: u8) -> DcOption {
    let mut dc = session.dc_option(id).unwrap().unwrap();
    dc.auth_key = Some([byte; 256]);
    dc
}

#[tokio::test]
async fn what_is_saved_comes_back() {
    let (session, saves) = recorded(Env::Prod, None);
    let dc = keyed(&session, 4, 7);
    session.set_dc_option(&dc).await.unwrap();
    session.set_home_dc_id(4).await.unwrap();

    let last = saves.lock().unwrap().last().unwrap().clone();
    let (again, _) = recorded(Env::Prod, Some(&last));
    assert_eq!(again.home_dc_id(), Ok(4));
    assert_eq!(again.dc_option(4), Ok(Some(dc)));
}

#[tokio::test]
async fn only_a_new_key_or_home_datacenter_is_saved() {
    let (session, saves) = recorded(Env::Prod, None);
    let mut dc = session.dc_option(1).unwrap().unwrap();
    dc.ipv4 = "127.0.0.1:1".parse().unwrap();
    session.set_dc_option(&dc).await.unwrap();
    session.set_home_dc_id(2).await.unwrap();
    assert_eq!(saves.lock().unwrap().len(), 0);

    dc.auth_key = Some([1; 256]);
    session.set_dc_option(&dc).await.unwrap();
    session.set_dc_option(&dc).await.unwrap();
    assert_eq!(saves.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_failed_save_is_reported_and_retried() {
    let fail = Arc::new(Mutex::new(true));
    let switch = Arc::clone(&fail);
    let save = Box::new(move |_: &[u8]| {
        if *switch.lock().unwrap() {
            Err(FileError::Insecure)
        } else {
            Ok(())
        }
    });
    let session = TgSession::new(Env::Prod, None, save).unwrap();
    let dc = keyed(&session, 2, 3);
    let failed = session.set_dc_option(&dc).await;
    assert_eq!(failed, Err(SessionError::Files(FileError::Insecure)));
    *fail.lock().unwrap() = false;
    session.set_dc_option(&dc).await.unwrap();
}

#[test]
fn bad_files_are_refused_with_a_reason() {
    let good = r#"{"version":1,"env":"prod","kind":"account","home_dc":2,"dcs":[]}"#;
    assert!(TgSession::new(Env::Prod, Some(good.as_bytes()), Box::new(|_| Ok(()))).is_ok());
    assert_eq!(open_error(Env::Prod, b"\0garbage"), SessionError::Corrupt);
    let missing = br#"{"version":1,"env":"prod","kind":"account","dcs":[]}"#;
    assert_eq!(open_error(Env::Prod, missing), SessionError::Corrupt);
    let newer = br#"{"version":2,"something":"else"}"#;
    assert_eq!(open_error(Env::Prod, newer), SessionError::Version(2));
    assert_eq!(
        open_error(Env::Test, good.as_bytes()),
        SessionError::WrongEnv(Env::Prod)
    );
}

#[test]
fn test_servers_have_their_own_three_addresses() {
    let (test, _) = recorded(Env::Test, None);
    let (prod, _) = recorded(Env::Prod, None);
    assert_eq!(test.home_dc_id(), Ok(2));
    for (id, ip) in [
        (1, "149.154.175.10"),
        (2, "149.154.167.40"),
        (3, "149.154.175.117"),
    ] {
        let dc = test.dc_option(id).unwrap().unwrap();
        assert_eq!(dc.ipv4.to_string(), format!("{ip}:443"));
        assert_eq!(dc.ipv6.ip().to_ipv4_mapped(), Some(*dc.ipv4.ip()));
        assert_ne!(prod.dc_option(id).unwrap().unwrap().ipv4, dc.ipv4);
    }
    assert_eq!(test.dc_option(4), Ok(None));
    assert!(prod.dc_option(5).unwrap().is_some());
}

#[tokio::test]
async fn nothing_prints_a_key() {
    let (session, _) = recorded(Env::Prod, None);
    let dc = keyed(&session, 2, 211);
    session.set_dc_option(&dc).await.unwrap();
    assert!(!format!("{session:?}").contains("211"));
    // A parser that quoted the file would leak what a damaged file holds.
    let damaged = br#"{"version":1,"env":"prod","kind":"account","home_dc":"SECRET","dcs":[]}"#;
    let error = open_error(Env::Prod, damaged);
    assert!(!format!("{error} {error:?}").contains("SECRET"));
}

#[tokio::test]
async fn the_file_session_is_private_and_single() {
    let dir = TempDir::new();
    let path = dir.join("session.json");
    let session = TgSession::open(&path, Env::Test).unwrap();
    let dc = keyed(&session, 2, 5);
    session.set_dc_option(&dc).await.unwrap();
    let locked = TgSession::open(&path, Env::Test).unwrap_err();
    assert_eq!(locked, SessionError::Files(FileError::Locked));
    drop(session);
    let again = TgSession::open(&path, Env::Test).unwrap();
    assert_eq!(again.dc_option(2), Ok(Some(dc)));
    assert!(fs::metadata(&path).is_ok());
}

#[tokio::test]
async fn a_session_remembers_who_signed_in() {
    let saves = Saves::default();
    let sink = Arc::clone(&saves);
    let save = Box::new(move |bytes: &[u8]| {
        sink.lock().unwrap().push(bytes.to_vec());
        Ok(())
    });
    let bot = TgSession::new_as(Kind::Bot, Env::Prod, None, save).unwrap();
    bot.set_dc_option(&keyed(&bot, 2, 1)).await.unwrap();
    let stored = saves.lock().unwrap().last().unwrap().clone();
    let again = TgSession::new_as(Kind::Bot, Env::Prod, Some(&stored), Box::new(|_| Ok(())));
    assert_eq!(again.unwrap().kind(), Kind::Bot);
    assert_eq!(
        open_error(Env::Prod, &stored),
        SessionError::WrongKind(Kind::Bot)
    );
}

#[tokio::test]
async fn an_option_without_a_key_keeps_the_stored_one() {
    let session = TgSession::new(Env::Test, None, Box::new(|_| Ok(()))).unwrap();
    let mut dc = session.dc_option(2).unwrap().unwrap();
    dc.auth_key = Some([7; 256]);
    session.set_dc_option(&dc).await.unwrap();
    dc.auth_key = None;
    session.set_dc_option(&dc).await.unwrap();
    assert_eq!(
        session.dc_option(2).unwrap().unwrap().auth_key,
        Some([7; 256])
    );
}
