#![allow(clippy::unwrap_used)]

use std::time::Duration;

use grammers_session::Session;
use grammers_tl_types::{self as tl, functions as f, Identifiable, Serializable};
use telegram_core::connection::{Connection, Limits};
use telegram_core::error::TgError;
use telegram_core::login::{
    code_step, password_check, CodeKind, Login, LoginError, Outcome, Step, Via,
};
use telegram_core::session::TgSession;
use telegram_core::{Env, Kind};

mod common;
use common::TempDir;

/// A safe prime, as the servers send.
const PRIME: [u8; 256] = [
    0xc7, 0x1c, 0xae, 0xb9, 0xc6, 0xb1, 0xc9, 0x4, 0x8e, 0x6c, 0x52, 0x2f, 0x70, 0xf1, 0x3f, 0x73,
    0x98, 0xd, 0x40, 0x23, 0x8e, 0x3e, 0x21, 0xc1, 0x49, 0x34, 0xd0, 0x37, 0x56, 0x3d, 0x93, 0xf,
    0x48, 0x19, 0x8a, 0xa, 0xa7, 0xc1, 0x40, 0x58, 0x22, 0x94, 0x93, 0xd2, 0x25, 0x30, 0xf4, 0xdb,
    0xfa, 0x33, 0x6f, 0x6e, 0xa, 0xc9, 0x25, 0x13, 0x95, 0x43, 0xae, 0xd4, 0x4c, 0xce, 0x7c, 0x37,
    0x20, 0xfd, 0x51, 0xf6, 0x94, 0x58, 0x70, 0x5a, 0xc6, 0x8c, 0xd4, 0xfe, 0x6b, 0x6b, 0x13, 0xab,
    0xdc, 0x97, 0x46, 0x51, 0x29, 0x69, 0x32, 0x84, 0x54, 0xf1, 0x8f, 0xaf, 0x8c, 0x59, 0x5f, 0x64,
    0x24, 0x77, 0xfe, 0x96, 0xbb, 0x2a, 0x94, 0x1d, 0x5b, 0xcd, 0x1d, 0x4a, 0xc8, 0xcc, 0x49, 0x88,
    0x7, 0x8, 0xfa, 0x9b, 0x37, 0x8e, 0x3c, 0x4f, 0x3a, 0x90, 0x60, 0xbe, 0xe6, 0x7c, 0xf9, 0xa4,
    0xa4, 0xa6, 0x95, 0x81, 0x10, 0x51, 0x90, 0x7e, 0x16, 0x27, 0x53, 0xb5, 0x6b, 0xf, 0x6b, 0x41,
    0xd, 0xba, 0x74, 0xd8, 0xa8, 0x4b, 0x2a, 0x14, 0xb3, 0x14, 0x4e, 0xe, 0xf1, 0x28, 0x47, 0x54,
    0xfd, 0x17, 0xed, 0x95, 0xd, 0x59, 0x65, 0xb4, 0xb9, 0xdd, 0x46, 0x58, 0x2d, 0xb1, 0x17, 0x8d,
    0x16, 0x9c, 0x6b, 0xc4, 0x65, 0xb0, 0xd6, 0xff, 0x9c, 0xa3, 0x92, 0x8f, 0xef, 0x5b, 0x9a, 0xe4,
    0xe4, 0x18, 0xfc, 0x15, 0xe8, 0x3e, 0xbe, 0xa0, 0xf8, 0x7f, 0xa9, 0xff, 0x5e, 0xed, 0x70, 0x5,
    0xd, 0xed, 0x28, 0x49, 0xf4, 0x7b, 0xf9, 0x59, 0xd9, 0x56, 0x85, 0xc, 0xe9, 0x29, 0x85, 0x1f,
    0xd, 0x81, 0x15, 0xf6, 0x35, 0xb1, 0x5, 0xee, 0x2e, 0x4e, 0x15, 0xd0, 0x4b, 0x24, 0x54, 0xbf,
    0x6f, 0x4f, 0xad, 0xf0, 0x34, 0xb1, 0x4, 0x3, 0x11, 0x9c, 0xd8, 0xe3, 0xb9, 0x2f, 0xcc, 0x5b,
];
const PHONE: &str = "84901234567";

use common::stand::{code_sent_after, rpc_error, signed_in, Server, HASH};

fn sent(kind: tl::enums::auth::SentCodeType, next: bool) -> tl::types::auth::SentCode {
    tl::types::auth::SentCode {
        r#type: kind,
        phone_code_hash: "codehash".into(),
        next_type: next.then_some(tl::enums::auth::CodeType::Sms),
        timeout: Some(60),
    }
}

fn code_sent() -> Option<Vec<u8>> {
    code_sent_after(60)
}

fn password(p: &[u8], g: i32) -> tl::types::account::Password {
    tl::types::account::Password {
        has_recovery: false,
        has_secure_values: false,
        has_password: true,
        current_algo: Some(
            tl::types::PasswordKdfAlgoSha256Sha256Pbkdf2Hmacsha512iter100000Sha256ModPow {
                salt1: vec![1; 40],
                salt2: vec![2; 16],
                g,
                p: p.to_vec(),
            }
            .into(),
        ),
        srp_b: Some(vec![3; 256]),
        srp_id: Some(9),
        hint: Some("a hint".into()),
        email_unconfirmed_pattern: None,
        new_algo: tl::enums::PasswordKdfAlgo::Unknown,
        new_secure_algo: tl::enums::SecurePasswordKdfAlgo::Unknown,
        secure_random: vec![4; 256],
        pending_reset_date: None,
        login_email_pattern: None,
    }
}

const CONFIG: u32 = f::help::GetConfig::CONSTRUCTOR_ID;
const SEND: u32 = f::auth::SendCode::CONSTRUCTOR_ID;
const SIGN: u32 = f::auth::SignIn::CONSTRUCTOR_ID;
const CHECK: u32 = f::auth::CheckPassword::CONSTRUCTOR_ID;
const ASK: u32 = f::account::GetPassword::CONSTRUCTOR_ID;
const CANCEL: u32 = f::auth::CancelCode::CONSTRUCTOR_ID;
const OUT: u32 = f::auth::LogOut::CONSTRUCTOR_ID;

#[test]
fn every_kind_of_sent_code_is_read() {
    use tl::enums::auth::SentCodeType as T;
    use tl::types::auth as t;
    let email = t::SentCodeTypeEmailCode {
        apple_signin_allowed: false,
        google_signin_allowed: false,
        email_pattern: "a***@b.c".into(),
        length: 6,
        reset_available_period: None,
        reset_pending_date: None,
    };
    let firebase = t::SentCodeTypeFirebaseSms {
        nonce: None,
        play_integrity_project_id: None,
        play_integrity_nonce: None,
        receipt: None,
        push_timeout: None,
        length: 6,
    };
    let cases: Vec<(T, Via, CodeKind)> = vec![
        (
            t::SentCodeTypeApp { length: 5 }.into(),
            Via::App,
            CodeKind::Digits(5),
        ),
        (
            t::SentCodeTypeSms { length: 5 }.into(),
            Via::Sms,
            CodeKind::Digits(5),
        ),
        (
            t::SentCodeTypeCall { length: 4 }.into(),
            Via::Call,
            CodeKind::Digits(4),
        ),
        (
            email.into(),
            Via::Email("a***@b.c".into()),
            CodeKind::Digits(6),
        ),
        (
            t::SentCodeTypeFragmentSms {
                url: "u".into(),
                length: 5,
            }
            .into(),
            Via::Fragment("u".into()),
            CodeKind::Digits(5),
        ),
        (firebase.into(), Via::Sms, CodeKind::Digits(6)),
        (
            t::SentCodeTypeSmsWord { beginning: None }.into(),
            Via::Sms,
            CodeKind::Word,
        ),
        (
            t::SentCodeTypeSmsPhrase { beginning: None }.into(),
            Via::Sms,
            CodeKind::Phrase,
        ),
        (
            t::SentCodeTypeFlashCall {
                pattern: "*".into(),
            }
            .into(),
            Via::Call,
            CodeKind::Unknown,
        ),
        (
            t::SentCodeTypeMissedCall {
                prefix: "1".into(),
                length: 4,
            }
            .into(),
            Via::Call,
            CodeKind::Unknown,
        ),
    ];
    for (given, via, kind) in cases {
        let step = code_step(&sent(given, false)).unwrap();
        let wanted = Step::Code {
            via,
            kind,
            wait: Some(60),
            resend: false,
        };
        assert!(step == wanted, "{step:?} {wanted:?}");
    }
    let email_first = t::SentCodeTypeSetUpEmailRequired {
        apple_signin_allowed: false,
        google_signin_allowed: false,
    };
    assert_eq!(
        code_step(&sent(email_first.into(), true)),
        Err(LoginError::EmailRequired)
    );
}

#[test]
fn every_error_name_has_its_kind() {
    let rpc = |name: &str| {
        LoginError::from(TgError::Rpc {
            code: 400,
            name: name.into(),
        })
    };
    for (name, wanted) in [
        ("PHONE_NUMBER_INVALID", LoginError::PhoneInvalid),
        ("PHONE_NUMBER_BANNED", LoginError::PhoneBanned),
        ("PHONE_NUMBER_UNOCCUPIED", LoginError::NoAccount),
        ("PHONE_CODE_INVALID", LoginError::CodeInvalid),
        ("PHONE_CODE_EXPIRED", LoginError::CodeExpired),
        ("PASSWORD_HASH_INVALID", LoginError::PasswordInvalid),
        ("PHONE_PASSWORD_FLOOD", LoginError::TooManyAttempts),
        ("UPDATE_APP_TO_LOGIN", LoginError::AppOutdated),
    ] {
        assert_eq!(rpc(name), wanted, "{name}");
    }
    assert!(matches!(rpc("SOMETHING_NEW"), LoginError::Other(_)));
    assert_eq!(
        LoginError::from(TgError::RateLimited { seconds: 7 }),
        LoginError::RateLimited { seconds: 7 }
    );
    assert_eq!(LoginError::from(TgError::Frozen), LoginError::Frozen);
    assert_eq!(LoginError::from(TgError::Network), LoginError::Unreachable);
    assert!(LoginError::from(TgError::Unanswered).lost());
}

#[tokio::test]
async fn the_file_appears_only_when_signed_in_and_nothing_shows_a_secret() {
    let (server, dir) = (Server::new(), TempDir::new());
    server.on(SEND, code_sent());
    server.on(SIGN, rpc_error("PHONE_CODE_INVALID"));
    server.on(SIGN, signed_in());
    let mut login = server.login(&dir).await;
    let step = login.phone(PHONE.into()).await.unwrap();
    let wrong = login.code("24680".into()).await.unwrap_err();
    assert_eq!(wrong, LoginError::CodeInvalid);
    assert!(!dir.join("session.json").exists());
    let shown = format!("{login:?} {step:?} {wrong:?} {wrong}");
    for secret in [PHONE, "24680", HASH, "codehash"] {
        assert!(!shown.contains(secret), "{shown}");
    }
    let done = login.code("13579".into()).await.unwrap();
    assert!(matches!(done, Step::Done { user: 77, .. }));
    assert!(dir.join("session.json").exists());
    assert_eq!(login.code("1".into()).await, Err(LoginError::WrongStep));
    // Signed in: giving up now must not sign out.
    login.cancel().await;
    assert_eq!(server.count(OUT), 0);
    let link = Step::Qr {
        link: "tg://login?token=c2VjcmV0".into(),
        expires: 1,
    };
    assert_eq!(format!("{link:?}"), "Qr");
}

#[tokio::test]
async fn another_datacenter_is_followed_once() {
    let (server, dir) = (Server::new(), TempDir::new());
    server.on(SEND, rpc_error("PHONE_MIGRATE_3"));
    server.on(SEND, code_sent());
    let mut login = server.login(&dir).await;
    login.phone(PHONE.into()).await.unwrap();
    assert_eq!((server.count(SEND), login.home_dc().unwrap()), (2, 3));
    // Each datacenter is reached before the code is asked of it.
    assert_eq!(
        server.calls(),
        [(2, CONFIG), (2, SEND), (3, CONFIG), (3, SEND)]
    );
    login.cancel().await;

    let server = Server::new();
    server.on(SEND, rpc_error("PHONE_MIGRATE_3"));
    server.on(SEND, rpc_error("PHONE_MIGRATE_1"));
    server.on(SEND, code_sent());
    let mut login = server.login(&dir).await;
    assert!(login.phone(PHONE.into()).await.is_err());
    assert_eq!(server.count(SEND), 2);
}

#[tokio::test]
async fn a_restart_asks_for_the_code_once_more() {
    let (server, dir) = (Server::new(), TempDir::new());
    server.on(SEND, rpc_error("AUTH_RESTART"));
    let mut login = server.login(&dir).await;
    assert!(login.phone(PHONE.into()).await.is_err());
    assert_eq!(server.count(SEND), 2);
}

#[tokio::test]
async fn an_unanswered_request_to_sign_in_is_not_sent_again() {
    let (server, dir) = (Server::new(), TempDir::new());
    server.on(SEND, None);
    let mut login = server.login(&dir).await;
    assert_eq!(
        login.phone(PHONE.into()).await,
        Err(LoginError::Other(TgError::Timeout))
    );
    assert_eq!(server.count(SEND), 1);
    drop(login);

    let server = Server::new();
    server.on(SEND, code_sent());
    server.on(SIGN, None);
    let mut login = server.login(&dir).await;
    login.phone(PHONE.into()).await.unwrap();
    assert!(login.code("13579".into()).await.is_err());
    assert_eq!(server.count(SIGN), 1);
}

#[tokio::test]
async fn cancel_takes_back_the_code_and_any_sign_in_and_leaves_no_file() {
    let (server, dir) = (Server::new(), TempDir::new());
    server.on(SEND, code_sent());
    server.on(CANCEL, Some(0x9972_75b5u32.to_le_bytes().to_vec()));
    server.on(OUT, rpc_error("AUTH_KEY_UNREGISTERED"));
    let mut login = server.login(&dir).await;
    login.phone(PHONE.into()).await.unwrap();
    login.cancel().await;
    assert_eq!((server.count(CANCEL), server.count(OUT)), (1, 0));

    // The answer to the code was lost: the key may be signed in.
    server.on(SIGN, None);
    let mut login = server.login(&dir).await;
    login.phone(PHONE.into()).await.unwrap();
    assert!(login.code("13579".into()).await.is_err());
    login.cancel().await;
    assert_eq!(server.count(OUT), 1);
    assert!(!dir.join("session.json").exists());
}

#[tokio::test]
async fn a_password_is_checked_against_fresh_parameters_and_once() {
    let (server, dir) = (Server::new(), TempDir::new());
    let info: tl::enums::account::Password = password(&PRIME, 3).into();
    server.on(SEND, code_sent());
    server.on(SIGN, rpc_error("SESSION_PASSWORD_NEEDED"));
    server.on(ASK, Some(info.to_bytes()));
    server.on(CHECK, rpc_error("PASSWORD_HASH_INVALID"));
    server.on(CHECK, None);
    let mut login = server.login(&dir).await;
    login.phone(PHONE.into()).await.unwrap();
    let step = login.code("13579".into()).await.unwrap();
    assert!(matches!(step, Step::Password { hint: Some(h) } if h == "a hint"));
    let wrong = login.password("first".into()).await;
    assert_eq!(wrong, Err(LoginError::PasswordInvalid));
    let lost = login.password("second".into()).await;
    assert_eq!(lost, Err(LoginError::Other(TgError::Timeout)));
    assert_eq!((server.count(ASK), server.count(CHECK)), (3, 2));
}

#[tokio::test]
async fn parameters_nobody_expects_are_an_error_not_a_crash() {
    let mut unknown = password(&PRIME, 3);
    unknown.current_algo = Some(tl::enums::PasswordKdfAlgo::Unknown);
    // The arithmetic panics on this generator.
    let odd_generator = password(&PRIME, 8);
    let short_prime = password(&[47], 3);
    let with_g_b = |g_b: Vec<u8>| {
        let mut info = password(&PRIME, 3);
        info.srp_b = Some(g_b);
        info
    };
    let zero = with_g_b(vec![0; 256]);
    let the_prime = with_g_b(PRIME.to_vec());
    let too_long = with_g_b(vec![1; 257]);
    for info in [
        unknown,
        odd_generator,
        short_prime,
        zero,
        the_prime,
        too_long,
    ] {
        assert_eq!(
            password_check(info, "secret".into()).await.map(drop),
            Err(LoginError::UnknownPasswordAlgorithm)
        );
    }
}

#[tokio::test]
async fn a_session_that_exists_is_left_alone() {
    let dir = TempDir::new();
    let path = dir.join("session.json");
    telegram_core::files::write_private(&path, b"kept").unwrap();
    let login = Login::new(
        &path,
        Env::Test,
        1,
        HASH.into(),
        Limits::default(),
        Vec::new(),
    )
    .await;
    assert_eq!(login.map(drop), Err(LoginError::AlreadySignedIn));
    assert_eq!(std::fs::read(&path).unwrap(), b"kept");
}

#[tokio::test]
async fn a_qr_code_leads_to_done_the_password_or_another_datacenter() {
    let export = f::auth::ExportLoginToken::CONSTRUCTOR_ID;
    let import = f::auth::ImportLoginToken::CONSTRUCTOR_ID;
    // Expired at once, so each wait is the shortest one.
    let token: tl::enums::auth::LoginToken = tl::types::auth::LoginToken {
        expires: 0,
        token: vec![0xfb, 0xff],
    }
    .into();
    let success = || {
        let mut bytes = 0x390d_5c5eu32.to_le_bytes().to_vec();
        bytes.extend(signed_in().unwrap());
        Some(bytes)
    };

    let (server, dir) = (Server::new(), TempDir::new());
    server.on(export, Some(token.to_bytes()));
    server.on(export, success());
    let mut login = server.login(&dir).await;
    let Ok(Step::Qr { link, .. }) = login.qr().await else {
        panic!("no code to show")
    };
    assert_eq!(link, "tg://login?token=-_8");
    assert!(!dir.join("session.json").exists());
    let shown = std::time::Instant::now();
    assert!(matches!(login.wait_qr().await, Ok(Step::Done { .. })));
    // Five seconds of a clock that counts whole ones: the first may be short.
    assert!(
        shown.elapsed() >= Duration::from_secs(4),
        "asked again too soon"
    );
    assert!(dir.join("session.json").exists());

    let (server, dir) = (Server::new(), TempDir::new());
    let moved: tl::enums::auth::LoginToken = tl::types::auth::LoginTokenMigrateTo {
        dc_id: 3,
        token: vec![1],
    }
    .into();
    server.on(export, Some(moved.to_bytes()));
    server.on(import, success());
    let mut login = server.login(&dir).await;
    assert!(matches!(login.qr().await, Ok(Step::Done { .. })));
    assert_eq!((login.home_dc().unwrap(), server.count(import)), (3, 1));
    // With the new datacenter's key, not the old one's, and reached first.
    assert_eq!(
        server.calls(),
        [(2, CONFIG), (2, export), (3, CONFIG), (3, import)]
    );

    let (server, dir) = (Server::new(), TempDir::new());
    let info: tl::enums::account::Password = password(&PRIME, 3).into();
    server.on(export, rpc_error("SESSION_PASSWORD_NEEDED"));
    server.on(ASK, Some(info.to_bytes()));
    server.on(OUT, rpc_error("AUTH_KEY_UNREGISTERED"));
    let mut login = server.login(&dir).await;
    assert!(matches!(login.qr().await, Ok(Step::Password { .. })));
    login.cancel().await;
    assert_eq!((server.count(CANCEL), server.count(OUT)), (0, 1));
    assert!(!dir.join("session.json").exists());
}

#[tokio::test]
async fn a_datacenter_that_does_not_answer_costs_no_code() {
    let (server, dir) = (Server::new(), TempDir::new());
    server.on(CONFIG, None);
    server.on(SEND, code_sent());
    let mut login = server.login(&dir).await;
    assert_eq!(
        login.phone(PHONE.into()).await,
        Err(LoginError::Other(TgError::Timeout))
    );
    // Asked again, as it only reads.
    assert_eq!((server.count(CONFIG), server.count(SEND)), (2, 0));
}

#[tokio::test]
async fn a_sign_out_that_is_not_confirmed_is_tried_twice_and_told() {
    for (answers, closed, tries) in [
        (vec![None], Outcome::MaybeOpen, 2),
        (
            vec![None, rpc_error("AUTH_KEY_UNREGISTERED")],
            Outcome::Closed,
            2,
        ),
        (vec![rpc_error("SOMETHING_ELSE")], Outcome::MaybeOpen, 2),
    ] {
        let (server, dir) = (Server::new(), TempDir::new());
        server.on(SEND, code_sent());
        server.on(SIGN, None);
        for answer in answers {
            server.on(OUT, answer);
        }
        let mut login = server.login(&dir).await;
        login.phone(PHONE.into()).await.unwrap();
        assert!(!login.may_be_open());
        assert!(login.code("13579".into()).await.is_err());
        assert!(login.may_be_open());
        assert_eq!(login.cancel().await, closed);
        assert_eq!(server.count(OUT), tries);
    }
}

#[tokio::test]
async fn a_session_that_cannot_be_stored_is_left_to_cancel() {
    let (server, dir) = (Server::new(), TempDir::new());
    server.on(SEND, code_sent());
    server.on(SIGN, signed_in());
    server.on(OUT, None);
    let mut login = server.login(&dir).await;
    login.phone(PHONE.into()).await.unwrap();
    // In the way of the temporary file.
    std::fs::create_dir(dir.join("session.json.tmp")).unwrap();
    assert_eq!(
        login.code("13579".into()).await,
        Err(LoginError::Other(TgError::SessionStore))
    );
    assert!(login.may_be_open());
    assert_eq!(login.code("13579".into()).await, Err(LoginError::WrongStep));
    // A sign-out nobody answered.
    assert_eq!(login.cancel().await, Outcome::MaybeOpen);
    assert_eq!((server.count(OUT), server.count(CANCEL)), (2, 0));
    assert!(!dir.join("session.json").exists());
}

#[tokio::test]
async fn a_passing_failure_of_the_password_step_keeps_the_login() {
    let (server, dir) = (Server::new(), TempDir::new());
    let info: tl::enums::account::Password = password(&PRIME, 3).into();
    server.on(SEND, code_sent());
    server.on(SIGN, rpc_error("SESSION_PASSWORD_NEEDED"));
    // Both attempts of the hint, then both of the first try.
    for _ in 0..4 {
        server.on(ASK, None);
    }
    server.on(ASK, Some(info.to_bytes()));
    server.on(CHECK, rpc_error("SRP_ID_INVALID"));
    server.on(CHECK, signed_in());
    let mut login = server.login(&dir).await;
    login.phone(PHONE.into()).await.unwrap();
    let step = login.code("13579".into()).await.unwrap();
    assert!(step == Step::Password { hint: None }, "{step:?}");
    assert_eq!(login.password("pw".into()).await, Err(LoginError::TryAgain));
    assert_eq!(server.count(CHECK), 0);
    assert_eq!(login.password("pw".into()).await, Err(LoginError::TryAgain));
    let done = login.password("pw".into()).await.unwrap();
    assert!(matches!(done, Step::Done { .. }));
}

#[tokio::test]
async fn a_qr_code_is_asked_for_again_after_a_restart_or_a_cut() {
    let export = f::auth::ExportLoginToken::CONSTRUCTOR_ID;
    let token: tl::enums::auth::LoginToken = tl::types::auth::LoginToken {
        expires: i32::MAX,
        token: vec![1],
    }
    .into();
    let (server, dir) = (Server::new(), TempDir::new());
    server.on(export, rpc_error("AUTH_RESTART"));
    server.hang_up(export);
    server.on(export, Some(token.to_bytes()));
    let mut login = server.login(&dir).await;
    assert_eq!(login.qr().await, Err(LoginError::Unreachable));
    assert_eq!(server.count(export), 2);
    // At once: not the thirty seconds of a code on screen.
    let next = tokio::time::timeout(Duration::from_secs(4), login.wait_qr()).await;
    assert!(matches!(next, Ok(Ok(Step::Qr { .. }))));
}

#[tokio::test]
async fn the_stored_file_opens_again_and_is_signed_in_where_the_account_lives() {
    let (server, dir) = (Server::new(), TempDir::new());
    server.on(SEND, rpc_error("PHONE_MIGRATE_3"));
    server.on(SEND, code_sent());
    server.on(SIGN, signed_in());
    // An empty vector of users.
    let none = [0x1cb5_c415u32.to_le_bytes(), 0u32.to_le_bytes()].concat();
    let users = f::users::GetUsers::CONSTRUCTOR_ID;
    server.on(users, Some(none));
    let mut login = server.login(&dir).await;
    login.phone(PHONE.into()).await.unwrap();
    login.code("13579".into()).await.unwrap();
    drop(login);

    let path = dir.join("session.json");
    let session = TgSession::open_as(Kind::Account, &path, Env::Test).unwrap();
    assert_eq!(session.home_dc_id().unwrap(), 3);
    let key = session.dc_option(3).unwrap().unwrap().auth_key;
    assert!(key == Some([9; 256]), "not the key of datacenter 3");
    let connection = Connection::new(session, 1, Limits::default());
    let request = f::users::GetUsers { id: Vec::new() };
    assert!(connection.invoke(None, &request).await.unwrap().is_empty());
    assert_eq!(server.calls().last(), Some(&(3, users)));
    connection.close().await;
}

#[tokio::test]
async fn a_code_from_an_email_is_sent_as_an_email_code() {
    let (server, dir) = (Server::new(), TempDir::new());
    let email = tl::types::auth::SentCodeTypeEmailCode {
        apple_signin_allowed: false,
        google_signin_allowed: false,
        email_pattern: "a***@b.c".into(),
        length: 6,
        reset_available_period: None,
        reset_pending_date: None,
    };
    let code = tl::enums::auth::SentCode::Code(sent(email.into(), false));
    server.on(SEND, Some(code.to_bytes()));
    server.on(SIGN, signed_in());
    let mut login = server.login(&dir).await;
    login.phone(PHONE.into()).await.unwrap();
    login.code("246810".into()).await.unwrap();
    let wanted = f::auth::SignIn {
        phone_number: PHONE.into(),
        phone_code_hash: "codehash".into(),
        phone_code: None,
        email_verification: Some(
            tl::types::EmailVerificationCode {
                code: "246810".into(),
            }
            .into(),
        ),
    };
    assert!(server.sent(SIGN) == wanted.to_bytes());
}

#[tokio::test]
async fn a_pushed_scan_wakes_the_wait_at_once() {
    let export = f::auth::ExportLoginToken::CONSTRUCTOR_ID;
    // Good for long: without the push the wait takes thirty seconds.
    let token: tl::enums::auth::LoginToken = tl::types::auth::LoginToken {
        expires: i32::MAX,
        token: vec![1],
    }
    .into();
    let scanned: tl::enums::Updates = tl::types::UpdateShort {
        update: tl::enums::Update::LoginToken,
        date: 0,
    }
    .into();
    let mut success = 0x390d_5c5eu32.to_le_bytes().to_vec();
    success.extend(signed_in().unwrap());

    let (server, dir) = (Server::new(), TempDir::new());
    server.on_then_push(export, token.to_bytes(), scanned.to_bytes());
    server.on(export, Some(success));
    let mut login = server.login(&dir).await;
    login.qr().await.unwrap();
    let done = tokio::time::timeout(Duration::from_secs(8), login.wait_qr()).await;
    assert!(matches!(done, Ok(Ok(Step::Done { .. }))), "{done:?}");
}
