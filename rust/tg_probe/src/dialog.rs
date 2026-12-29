//! The questions of a sign-in, apart from the terminal so that they can be
//! tested.

use std::future::Future;
use std::time::{Duration, Instant};

use telegram_core::bot::wipe;
use telegram_core::error::TgError;
use telegram_core::login::{CodeKind, Login, LoginError, Outcome, Step, Via};
use telegram_core::Env;

use crate::Failure;

/// Wrong codes, wrong passwords or unchecked ones before giving up, each.
const TRIES: u32 = 3;
/// Failures in a row while waiting for a scan, and the pause after each.
const BLIPS: u32 = 5;
const PAUSE: Duration = Duration::from_secs(2);
/// How long Ctrl+C gives the sign-out.
const STOP: Duration = Duration::from_secs(5);
pub const LEFT_OPEN: &str = "Phiên có thể còn mở. Mở Telegram › Cài đặt › Thiết bị, \
                             tắt phiên tên Hilody.";
const CLOSED: &str = "Không còn phiên nào mở.";
const CLEAR: &str = "\x1b[2J\x1b[H";

pub trait Terminal {
    /// Drops the keys pressed before a question was asked.
    fn discard(&mut self) -> Result<(), Failure>;
    /// One line, typed without showing it.
    async fn line(&mut self, prompt: &str) -> Result<String, Failure>;
    fn say(&mut self, text: &str);
    /// Whether the screen takes colour codes.
    fn colour(&self) -> bool;
}

pub struct Ask<'a> {
    pub env: Env,
    pub qr: bool,
    /// Made-up values of the test servers, instead of typing.
    pub phone: Option<&'a str>,
    pub code: Option<&'a str>,
}

/// The whole dialogue. Anything but success, `stop` included, gives the login up
/// and says whether a session may be left. A login stored before the stop counts
/// as success.
pub async fn sign_in(
    mut login: Login,
    term: &mut impl Terminal,
    ask: &Ask<'_>,
    stop: impl Future<Output = ()>,
) -> Result<(i64, String), Failure> {
    let mut drawn = false;
    let error = tokio::select! {
        biased;
        () = stop => Failure::from("đã dừng"),
        done = dialog(&mut login, term, ask, &mut drawn) => match done {
            Ok(done) => return Ok(done),
            Err(error) => error,
        },
    };
    // A code left on screen could still be scanned.
    if drawn {
        term.say(CLEAR);
    }
    let before = login.outcome();
    if !matches!(before, Outcome::Saved { .. }) {
        term.say("Đang đóng phiên…");
    }
    let left = tokio::time::timeout(STOP, login.cancel()).await;
    match left.unwrap_or(before) {
        Outcome::Saved { user, name } => return Ok((user, name)),
        Outcome::Closed => term.say(CLOSED),
        Outcome::MaybeOpen => term.say(LEFT_OPEN),
    }
    Err(error)
}

/// Turns the echo back on when dropped: after a read, an error, a panic or
/// Ctrl+C alike.
struct Restore<F: FnMut(bool) -> Result<(), Failure>>(F);

impl<F: FnMut(bool) -> Result<(), Failure>> Drop for Restore<F> {
    fn drop(&mut self) {
        // Nothing left to do if it fails.
        let _ = (self.0)(true);
    }
}

/// Runs `read` with the echo off.
pub async fn unseen<T>(
    mut echo: impl FnMut(bool) -> Result<(), Failure>,
    read: impl Future<Output = Result<T, Failure>>,
) -> Result<T, Failure> {
    echo(false)?;
    let _restore = Restore(echo);
    read.await
}

/// The line without its ending: a password keeps its spaces.
pub fn without_newline(line: &str) -> &str {
    line.trim_end_matches(['\r', '\n'])
}

fn digits(typed: &str) -> usize {
    typed.chars().filter(char::is_ascii_digit).count()
}

/// Asks until something is typed: an empty line does nothing.
async fn answer(term: &mut impl Terminal, prompt: &str) -> Result<String, Failure> {
    loop {
        term.discard()?;
        let line = term.line(prompt).await?;
        if !line.trim().is_empty() {
            return Ok(line);
        }
    }
}

/// The account's id and name.
async fn dialog(
    login: &mut Login,
    term: &mut impl Terminal,
    ask: &Ask<'_>,
    drawn: &mut bool,
) -> Result<(i64, String), Failure> {
    // Until the first code is on screen.
    let mut step = Step::Qr {
        link: String::new(),
        expires: 0,
    };
    let mut next = if ask.qr {
        login.qr().await
    } else {
        let phone = match ask.phone {
            Some(phone) => phone.to_owned(),
            None => {
                let prompt = "Gõ số điện thoại kèm mã nước, ví dụ +84 912 345 678 \
                              (chữ gõ sẽ không hiện), rồi Enter";
                let mut typed = answer(term, prompt).await?;
                let phone: String = typed.chars().filter(char::is_ascii_digit).collect();
                wipe(&mut typed);
                term.say(&format!("Đã nhận {} chữ số, đang gửi.", phone.len()));
                phone
            }
        };
        Ok(login.phone(phone).await.map_err(|e| vietnamese(&e))?)
    };
    let mut shown = String::new();
    let (mut codes, mut passwords, mut unchecked, mut blips) = (0, 0, 0, 0);
    let mut resending = false;
    // When the newest code was sent.
    let mut since = Instant::now();
    loop {
        match next {
            Ok(new) => {
                blips = 0;
                match &new {
                    Step::Done { user, name } => return Ok((*user, name.clone())),
                    Step::Qr { link, .. } => {
                        if *link != shown {
                            term.say(&draw(link, term.colour())?);
                            *drawn = term.colour();
                            shown.clone_from(link);
                        }
                    }
                    Step::Code {
                        via,
                        kind,
                        wait,
                        resend,
                    } => {
                        since = Instant::now();
                        term.say(&sent_to(via, *kind, *wait, *resend));
                    }
                    Step::Password { hint } => {
                        if let Some(hint) = hint.as_deref().filter(|_| ask.env == Env::Prod) {
                            term.say(&format!("Gợi ý mật khẩu: {hint}"));
                        }
                    }
                }
                step = new;
            }
            Err(error) => {
                let typed = ask.code.is_none();
                match (&error, &step) {
                    (LoginError::CodeInvalid, Step::Code { .. }) if typed && codes + 1 < TRIES => {
                        codes += 1;
                        term.say("Sai mã, gõ lại.");
                    }
                    (LoginError::PasswordInvalid, Step::Password { .. })
                        if passwords + 1 < TRIES =>
                    {
                        passwords += 1;
                        term.say("Sai mật khẩu, gõ lại.");
                    }
                    (LoginError::TryAgain, Step::Password { .. }) if unchecked + 1 < TRIES => {
                        unchecked += 1;
                        term.say("Chưa kiểm được mật khẩu, gõ lại.");
                    }
                    (error, Step::Qr { .. }) if error.lost() && blips < BLIPS => {
                        blips += 1;
                        let keep = match shown.is_empty() {
                            true => "",
                            false => " Cứ giữ mã trên màn hình.",
                        };
                        term.say(&format!("Mất kết nối, đang thử lại.{keep}"));
                        tokio::time::sleep(PAUSE).await;
                    }
                    // The code already sent is still good.
                    (
                        LoginError::Unreachable
                        | LoginError::Other(
                            TgError::Rpc { .. } | TgError::Timeout | TgError::Unanswered,
                        ),
                        Step::Code { .. },
                    ) if resending => {
                        term.say("Chưa gửi lại được: gõ mã bạn đang có.");
                    }
                    _ => return Err(vietnamese(&error).into()),
                }
            }
        }
        resending = false;
        next = match &step {
            Step::Done { user, name } => return Ok((*user, name.clone())),
            Step::Qr { .. } => login.wait_qr().await,
            Step::Code {
                kind, wait, resend, ..
            } => match ask.code {
                Some(code) => login.code(code.to_owned()).await,
                None => loop {
                    let typed = answer(term, "Gõ mã (chữ gõ sẽ không hiện), rồi Enter").await?;
                    let code = typed.trim();
                    if !code.eq_ignore_ascii_case("r") {
                        if let CodeKind::Digits(length) = *kind {
                            let got = digits(code);
                            if usize::try_from(length).is_ok_and(|n| n > 0 && n != got) {
                                term.say(&format!(
                                    "Mã có {length} chữ số, bạn gõ {got}: chưa gửi, gõ lại."
                                ));
                                continue;
                            }
                            term.say(&format!("Đã nhận {got} chữ số."));
                        }
                        break login.code(code.to_owned()).await;
                    }
                    let passed = since.elapsed().as_secs();
                    let left = u64::from(wait.unwrap_or(0)).saturating_sub(passed);
                    if !*resend {
                        term.say("Không gửi lại mã được.");
                    } else if left > 0 {
                        term.say(&format!("Còn {left} giây nữa mới gửi lại được."));
                    } else {
                        resending = true;
                        break login.resend().await;
                    }
                },
            },
            Step::Password { .. } => {
                let password = answer(
                    term,
                    "Gõ mật khẩu xác minh hai bước (chữ gõ sẽ không hiện), rồi Enter",
                )
                .await?;
                term.say("Đang kiểm mật khẩu, chờ vài giây…");
                login.password(password).await
            }
        };
    }
}

fn sent_to(via: &Via, kind: CodeKind, wait: Option<u32>, resend: bool) -> String {
    let place = match via {
        Via::App => "vào Telegram trên máy đang đăng nhập".into(),
        Via::Sms => "bằng SMS".into(),
        Via::Call => "bằng cuộc gọi".into(),
        Via::Email(address) => format!("tới {address}"),
        Via::Fragment(url) => format!("tới Fragment, {url}"),
    };
    let shape = match kind {
        CodeKind::Digits(length) => format!("{length} chữ số"),
        CodeKind::Word => "một từ".into(),
        CodeKind::Phrase => "một cụm từ".into(),
        CodeKind::Unknown => "một mã".into(),
    };
    let again = match (resend, wait) {
        (false, _) => String::new(),
        (true, Some(seconds)) => format!(" Chưa thấy mã: sau {seconds} giây gõ r để gửi lại."),
        (true, None) => " Chưa thấy mã: gõ r để gửi lại.".into(),
    };
    format!("Đã gửi mã {place} ({shape}).{again}")
}

/// What the person reads when the sign-in ends on an error.
pub fn vietnamese(error: &LoginError) -> String {
    use LoginError as E;
    let text = match error {
        E::PhoneInvalid => "số điện thoại không đúng: chạy lại, gõ kèm mã nước",
        E::PhoneBanned => "số này đã bị khoá: chạy lại bằng số khác",
        E::NoAccount => {
            "số này chưa có tài khoản Telegram: tạo trong app Telegram rồi chạy lại, \
             hoặc chạy lại bằng số khác"
        }
        E::CodeInvalid => "sai mã quá nhiều lần: chạy lại login để nhận mã mới",
        E::CodeExpired => "mã đã hết hạn: chạy lại login",
        E::PasswordInvalid => {
            "sai mật khẩu quá nhiều lần: xem lại mật khẩu trong app Telegram rồi chạy lại"
        }
        E::RateLimited { seconds } => {
            return format!("Telegram giới hạn: đợi {seconds} giây rồi chạy lại")
        }
        E::TooManyAttempts => "thử quá nhiều lần: đợi vài giờ rồi chạy lại",
        E::AppOutdated => "ứng dụng quá cũ để đăng nhập: cập nhật mã nguồn rồi chạy lại",
        E::Frozen => "tài khoản đang bị đóng băng: mở app Telegram để xem rồi chạy lại",
        E::PaymentRequired => "Telegram đòi trả phí: đăng nhập bằng app Telegram rồi chạy lại",
        E::EmailRequired => "Telegram đòi email: đặt email trong app Telegram rồi chạy lại",
        E::Unreachable | E::Other(TgError::Timeout | TgError::Unanswered) => {
            "không kết nối được Telegram: kiểm tra mạng rồi chạy lại"
        }
        E::TryAgain => "không kiểm được mật khẩu: kiểm tra mạng rồi chạy lại",
        E::UnknownPasswordAlgorithm => {
            "không hiểu kiểu mật khẩu máy chủ đưa ra: cập nhật mã nguồn rồi chạy lại"
        }
        E::WrongStep => "sai thứ tự bước: chạy lại",
        E::AlreadySignedIn => "đã đăng nhập rồi: chạy logout --as account trước",
        E::Other(TgError::SessionStore) => {
            "không đọc hoặc ghi được file phiên: kiểm tra quyền và chỗ trống của \
             ~/.config/hilody-telegram rồi chạy lại"
        }
        E::Other(other) => return format!("Telegram báo lỗi: {other}. Đợi một lát rồi chạy lại"),
    };
    text.into()
}

/// Black on white in fixed colours, so that a light and a dark theme show the
/// same code, over a cleared screen: there is only ever one to scan.
fn draw(link: &str, colour: bool) -> Result<String, Failure> {
    use qrcode::render::unicode::Dense1x2;
    if !colour {
        return Ok(format!(
            "Terminal không hiện màu. Mở link này trên điện thoại đang đăng nhập:\n{link}"
        ));
    }
    let code = qrcode::QrCode::new(link).map_err(|_| "could not draw the QR code")?;
    // Rendered with its quiet zone of four modules.
    let picture = code.render::<Dense1x2>().build();
    let lines: String = picture
        .lines()
        .map(|line| format!("\x1b[38;5;16;48;5;231m{line}\x1b[0m\n"))
        .collect();
    Ok(format!(
        "{CLEAR}{lines}Trên điện thoại đang đăng nhập: Telegram › Cài đặt › Thiết bị › \
         Liên kết thiết bị, rồi quét mã.\nMã tự đổi khi hết hạn. Ctrl+C để dừng."
    ))
}

#[cfg(test)]
#[path = "../../telegram_core/tests/common/mod.rs"]
mod common;

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    use tokio::sync::Notify;

    use grammers_tl_types::{self as tl, functions as f, Identifiable, Serializable};

    use super::common::stand::{code_sent_after, rpc_error, signed_in, Server};
    use super::common::TempDir;
    use super::*;
    use telegram_core::connection::Limits;

    const SEND: u32 = f::auth::SendCode::CONSTRUCTOR_ID;
    const SIGN: u32 = f::auth::SignIn::CONSTRUCTOR_ID;
    const ASK: u32 = f::account::GetPassword::CONSTRUCTOR_ID;
    const CHECK: u32 = f::auth::CheckPassword::CONSTRUCTOR_ID;

    /// A safe prime with its top bit set is needed for a password.
    const PRIME: &str = "c71caeb9c6b1c9048e6c522f70f13f73980d40238e3e21c14934d037563d930f48198a0aa7c14058229493d22530f4dbfa336f6e0ac925139543aed44cce7c3720fd51f69458705ac68cd4fe6b6b13abdc9746512969328454f18faf8c595f642477fe96bb2a941d5bcd1d4ac8cc49880708fa9b378e3c4f3a9060bee67cf9a4a4a695811051907e162753b56b0f6b410dba74d8a84b2a14b3144e0ef1284754fd17ed950d5965b4b9dd46582db1178d169c6bc465b0d6ff9ca3928fef5b9ae4e418fc15e83ebea0f87fa9ff5eed70050ded2849f47bf959d956850ce929851f0d8115f635b105ee2e4e15d04b2454bf6f4fadf034b10403119cd8e3b92fcc5b";

    fn password_info() -> Vec<u8> {
        let p = (0..PRIME.len() / 2)
            .map(|i| u8::from_str_radix(&PRIME[2 * i..2 * i + 2], 16).unwrap())
            .collect();
        let info: tl::enums::account::Password = tl::types::account::Password {
            has_recovery: false,
            has_secure_values: false,
            has_password: true,
            current_algo: Some(
                tl::types::PasswordKdfAlgoSha256Sha256Pbkdf2Hmacsha512iter100000Sha256ModPow {
                    salt1: vec![1; 40],
                    salt2: vec![2; 16],
                    g: 3,
                    p,
                }
                .into(),
            ),
            srp_b: Some(vec![3; 256]),
            srp_id: Some(9),
            hint: None,
            email_unconfirmed_pattern: None,
            new_algo: tl::enums::PasswordKdfAlgo::Unknown,
            new_secure_algo: tl::enums::SecurePasswordKdfAlgo::Unknown,
            secure_random: vec![4; 256],
            pending_reset_date: None,
            login_email_pattern: None,
        }
        .into();
        info.to_bytes()
    }

    /// What the person types, and everything the screen showed.
    #[derive(Default)]
    pub struct Fake {
        typed: VecDeque<String>,
        /// Keys pressed before the next question is on screen.
        ahead: VecDeque<String>,
        screen: String,
        plain: bool,
        /// Told when the person is asked and types nothing.
        waiting: Arc<Notify>,
    }

    impl Fake {
        fn typing(lines: &[&str]) -> Self {
            Self {
                typed: lines.iter().map(|&line| line.to_owned()).collect(),
                ..Self::default()
            }
        }
    }

    impl Terminal for Fake {
        fn discard(&mut self) -> Result<(), Failure> {
            self.ahead.clear();
            Ok(())
        }

        async fn line(&mut self, prompt: &str) -> Result<String, Failure> {
            self.screen.push_str(prompt);
            self.screen.push('\n');
            match self.ahead.pop_front().or_else(|| self.typed.pop_front()) {
                Some(line) => Ok(line),
                // The person is still thinking.
                None => {
                    self.waiting.notify_one();
                    std::future::pending().await
                }
            }
        }

        fn colour(&self) -> bool {
            !self.plain
        }

        fn say(&mut self, text: &str) {
            self.screen.push_str(text);
            self.screen.push('\n');
        }
    }

    const BY_NUMBER: Ask<'static> = Ask {
        env: Env::Prod,
        qr: false,
        phone: None,
        code: None,
    };

    #[tokio::test]
    async fn two_wrong_codes_leave_every_password_try() {
        let (server, dir) = (Server::new(), TempDir::new());
        server.on(SEND, code_sent_after(60));
        server.on(SIGN, rpc_error("PHONE_CODE_INVALID"));
        server.on(SIGN, rpc_error("PHONE_CODE_INVALID"));
        server.on(SIGN, rpc_error("SESSION_PASSWORD_NEEDED"));
        server.on(ASK, Some(password_info()));
        server.on(CHECK, rpc_error("PASSWORD_HASH_INVALID"));
        server.on(CHECK, rpc_error("PASSWORD_HASH_INVALID"));
        server.on(CHECK, signed_in());
        let mut login = server.login(&dir).await;
        let mut term = Fake::typing(&["+84 901 234 567", "11111", "22222", "33333", "a", "b", "c"]);
        let done = dialog(&mut login, &mut term, &BY_NUMBER, &mut false).await;
        assert!(matches!(done, Ok((77, _))), "{}", term.screen);
        assert!(term.screen.contains("Đang kiểm mật khẩu"));
    }

    const RESEND: u32 = f::auth::ResendCode::CONSTRUCTOR_ID;

    #[tokio::test]
    async fn only_a_typed_r_after_the_wait_asks_for_another_code() {
        for (wait, resent) in [(60, 0), (0, 1)] {
            let (server, dir) = (Server::new(), TempDir::new());
            server.on(SEND, code_sent_after(wait));
            server.on(RESEND, code_sent_after(wait));
            server.on(SIGN, signed_in());
            let mut login = server.login(&dir).await;
            let mut term = Fake::typing(&["84901234567", "", "r", "13579"]);
            // An extra Enter and an r pressed while the number was on its way.
            term.ahead = ["".into(), "r".into()].into();
            let done = dialog(&mut login, &mut term, &BY_NUMBER, &mut false).await;
            assert!(done.is_ok(), "{}", term.screen);
            assert_eq!(server.count(RESEND), resent, "wait {wait}");
            assert_eq!(server.count(SIGN), 1);
            assert_eq!(
                term.screen.contains("giây nữa mới gửi lại được"),
                resent == 0
            );
        }
    }

    #[tokio::test]
    async fn a_capital_r_resends_and_a_code_of_the_wrong_length_is_not_sent() {
        let (server, dir) = (Server::new(), TempDir::new());
        server.on(SEND, code_sent_after(0));
        server.on(RESEND, code_sent_after(0));
        server.on(SIGN, signed_in());
        let mut login = server.login(&dir).await;
        let mut term = Fake::typing(&["84901234567", "R", "1357", "135790", "13579"]);
        let done = dialog(&mut login, &mut term, &BY_NUMBER, &mut false).await;
        assert!(done.is_ok(), "{}", term.screen);
        assert_eq!((server.count(RESEND), server.count(SIGN)), (1, 1));
        assert!(
            term.screen.contains("bạn gõ 4: chưa gửi"),
            "{}",
            term.screen
        );
    }

    #[test]
    fn every_error_says_what_to_do_next() {
        use LoginError as E;
        for error in [
            E::PhoneInvalid,
            E::PhoneBanned,
            E::NoAccount,
            E::CodeInvalid,
            E::CodeExpired,
            E::PasswordInvalid,
            E::RateLimited { seconds: 1 },
            E::TooManyAttempts,
            E::AppOutdated,
            E::Frozen,
            E::PaymentRequired,
            E::EmailRequired,
            E::Unreachable,
            E::TryAgain,
            E::UnknownPasswordAlgorithm,
            E::WrongStep,
            E::AlreadySignedIn,
            E::Other(TgError::SessionStore),
            E::Other(TgError::Protocol),
        ] {
            let told = vietnamese(&error);
            assert!(
                told.contains("chạy lại") || told.contains("chạy logout"),
                "{told}"
            );
        }
    }

    #[test]
    fn a_code_is_black_on_white_with_a_quiet_zone_alone_on_screen() {
        let link = "tg://login?token=c2VjcmV0";
        let drawn = draw(link, true).unwrap();
        assert!(drawn.starts_with("\x1b[2J\x1b[H"));
        assert!(!drawn.contains("c2VjcmV0"));
        // Under the code: a short terminal scrolls the top away.
        assert!(drawn.find("Liên kết") > drawn.rfind("\x1b[0m"), "{drawn}");
        let rows: Vec<&str> = drawn
            .trim_start_matches("\x1b[2J\x1b[H")
            .lines()
            .filter_map(|line| {
                line.strip_prefix("\x1b[38;5;16;48;5;231m")?
                    .strip_suffix("\x1b[0m")
            })
            .collect();
        // Four modules all round: two rows of half blocks, four columns.
        for row in [rows[0], rows[1], rows[rows.len() - 1]] {
            assert!(row.chars().all(|c| c == ' '), "{row:?}");
        }
        for row in &rows {
            assert!(row.starts_with("    ") && row.ends_with("    "), "{row:?}");
        }
        // The corner square is dark: drawn in the foreground, black.
        assert!(rows[2].starts_with("    █"), "{:?}", rows[2]);
        let plain = draw(link, false).unwrap();
        assert!(plain.contains(link) && !plain.contains('\x1b'));
    }

    const EXPORT: u32 = f::auth::ExportLoginToken::CONSTRUCTOR_ID;
    const CANCEL: u32 = f::auth::CancelCode::CONSTRUCTOR_ID;

    const BY_QR: Ask<'static> = Ask {
        env: Env::Prod,
        qr: true,
        phone: None,
        code: None,
    };

    #[tokio::test]
    async fn a_refused_resend_keeps_the_first_code() {
        let (server, dir) = (Server::new(), TempDir::new());
        server.on(SEND, code_sent_after(0));
        server.on(RESEND, rpc_error("SEND_CODE_UNAVAILABLE"));
        server.on(SIGN, signed_in());
        let mut login = server.login(&dir).await;
        let mut term = Fake::typing(&["84901234567", "r", "13579"]);
        let done = dialog(&mut login, &mut term, &BY_NUMBER, &mut false).await;
        assert!(done.is_ok(), "{}", term.screen);
        assert_eq!(server.count(CANCEL), 0);
    }

    #[tokio::test]
    async fn five_cuts_in_a_row_are_waited_out_and_a_sixth_is_not() {
        let success = || {
            let mut bytes = 0x390d_5c5eu32.to_le_bytes().to_vec();
            bytes.extend(signed_in().unwrap());
            Some(bytes)
        };
        for (cuts, fine) in [(5, true), (6, false)] {
            let (server, dir) = (Server::new(), TempDir::new());
            for _ in 0..cuts {
                server.hang_up(EXPORT);
            }
            server.on(EXPORT, success());
            let mut login = server.login(&dir).await;
            let mut term = Fake::default();
            let started = Instant::now();
            let done = dialog(&mut login, &mut term, &BY_QR, &mut false).await;
            assert_eq!(done.is_ok(), fine, "{}", term.screen);
            assert!(started.elapsed() >= PAUSE * 5);
            assert_eq!(server.count(EXPORT), 6);
        }
    }

    const OUT: u32 = f::auth::LogOut::CONSTRUCTOR_ID;

    #[tokio::test]
    async fn no_connection_from_the_start_has_no_code_to_keep_and_no_session() {
        let (server, dir) = (Server::new(), TempDir::new());
        server.hang_up(f::help::GetConfig::CONSTRUCTOR_ID);
        let mut login = server.login(&dir).await;
        let mut term = Fake::default();
        assert!(dialog(&mut login, &mut term, &BY_QR, &mut false)
            .await
            .is_err());
        assert!(term.screen.contains("đang thử lại"), "{}", term.screen);
        assert!(!term.screen.contains("giữ mã"), "{}", term.screen);
        assert_eq!(login.outcome(), Outcome::Closed);
    }

    #[tokio::test]
    async fn a_code_is_cleared_off_the_screen_when_given_up() {
        let (server, dir) = (Server::new(), TempDir::new());
        let token: tl::enums::auth::LoginToken = tl::types::auth::LoginToken {
            expires: i32::MAX,
            token: vec![1],
        }
        .into();
        server.on(EXPORT, Some(token.to_bytes()));
        server.on(OUT, rpc_error("AUTH_KEY_UNREGISTERED"));
        let login = server.login(&dir).await;
        let mut term = Fake::default();
        let stop = async {
            while server.count(EXPORT) == 0 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            // For the answer to be drawn.
            tokio::time::sleep(Duration::from_millis(300)).await;
        };
        assert!(sign_in(login, &mut term, &BY_QR, stop).await.is_err());
        let code = term.screen.find("quét mã").unwrap();
        let cleared = term.screen.rfind(CLEAR).unwrap();
        let told = term.screen.find("Đang đóng phiên").unwrap();
        assert!(code < cleared && cleared < told, "{:?}", term.screen);
    }

    #[tokio::test]
    async fn ctrl_c_at_a_question_gives_the_code_back() {
        let (server, dir) = (Server::new(), TempDir::new());
        server.on(SEND, code_sent_after(60));
        server.on(CANCEL, Some(0x9972_75b5u32.to_le_bytes().to_vec()));
        let login = server.login(&dir).await;
        let mut term = Fake::typing(&["84901234567"]);
        let asked = term.waiting.clone();
        let stop = async move { asked.notified().await };
        let done = sign_in(login, &mut term, &BY_NUMBER, stop).await;
        assert!(done.is_err());
        assert_eq!(server.count(CANCEL), 1);
        assert!(term.screen.contains(CLOSED), "{}", term.screen);
    }

    #[tokio::test]
    async fn a_stop_after_the_session_is_stored_is_a_sign_in() {
        let (server, dir) = (Server::new(), TempDir::new());
        server.on(SEND, code_sent_after(60));
        server.on(SIGN, signed_in());
        let mut login = server.login(&dir).await;
        login.phone("84901234567".into()).await.unwrap();
        login.code("13579".into()).await.unwrap();
        let mut term = Fake::default();
        let done = sign_in(login, &mut term, &BY_NUMBER, std::future::ready(())).await;
        assert!(matches!(done, Ok((77, _))), "{}", term.screen);
        assert!(!term.screen.contains(CLOSED), "{}", term.screen);
        assert_eq!(server.count(OUT), 0);
    }

    #[tokio::test]
    async fn ctrl_c_during_a_sign_in_signs_out_within_five_seconds() {
        let (server, dir) = (Server::new(), TempDir::new());
        server.on(SEND, code_sent_after(60));
        server.on(SIGN, None);
        server.on(OUT, None);
        // As long as the real ones: two sign-outs would take twenty seconds.
        let login = server.login_with(&dir, Limits::default()).await;
        let mut term = Fake::typing(&["84901234567", "13579"]);
        let stopped = Mutex::new(Instant::now());
        let stop = async {
            while server.count(SIGN) == 0 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            *stopped.lock().unwrap() = Instant::now();
        };
        let done = sign_in(login, &mut term, &BY_NUMBER, stop).await;
        let took = stopped.lock().unwrap().elapsed();
        assert!(done.is_err());
        assert_eq!(server.count(OUT), 1);
        assert!(took < STOP + Duration::from_secs(4), "{took:?}");
        assert!(term.screen.contains(LEFT_OPEN), "{}", term.screen);
    }

    #[tokio::test]
    async fn an_error_also_gives_the_sign_out_five_seconds() {
        let (server, dir) = (Server::new(), TempDir::new());
        server.on(SEND, code_sent_after(60));
        server.on(SIGN, rpc_error("SOMETHING_NEW"));
        server.on(OUT, None);
        let login = server.login_with(&dir, Limits::default()).await;
        let mut term = Fake::typing(&["84901234567", "13579"]);
        let started = Instant::now();
        let done = sign_in(login, &mut term, &BY_NUMBER, std::future::pending()).await;
        assert!(done.is_err());
        let took = started.elapsed();
        assert!(took < STOP + Duration::from_secs(4), "{took:?}");
        let told = term.screen.find("Đang đóng phiên").unwrap();
        assert!(
            told < term.screen.find(LEFT_OPEN).unwrap(),
            "{}",
            term.screen
        );
    }

    #[tokio::test]
    async fn the_echo_comes_back_after_an_error_a_panic_or_a_dropped_read() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let echo = || {
            let calls = Arc::clone(&calls);
            move |on| {
                calls.lock().unwrap().push(on);
                Ok(())
            }
        };
        let failed: Result<(), _> = unseen(echo(), async { Err("no".into()) }).await;
        assert!(failed.is_err());
        let echoed = echo();
        let panicked = tokio::spawn(async move {
            let _ = unseen::<()>(echoed, async { panic!("on purpose") }).await;
        });
        assert!(panicked.await.is_err());
        let read = unseen::<()>(echo(), std::future::pending());
        assert!(tokio::time::timeout(Duration::from_millis(10), read)
            .await
            .is_err());
        assert_eq!(
            *calls.lock().unwrap(),
            [false, true, false, true, false, true]
        );
    }

    #[tokio::test]
    async fn input_is_counted_not_shown_and_a_password_keeps_its_spaces() {
        assert_eq!(without_newline("  two words \r\n"), "  two words ");
        let (server, dir) = (Server::new(), TempDir::new());
        server.on(SEND, code_sent_after(60));
        server.on(SIGN, signed_in());
        let mut login = server.login(&dir).await;
        let mut term = Fake::typing(&["   ", "+84 901-234-567", " 13579 "]);
        let done = dialog(&mut login, &mut term, &BY_NUMBER, &mut false).await;
        assert!(done.is_ok(), "{}", term.screen);
        for told in [
            "+84 912 345 678",
            "sẽ không hiện",
            "11 chữ số",
            "nhận 5 chữ số",
        ] {
            assert!(term.screen.contains(told), "{told}: {}", term.screen);
        }
        for secret in ["84901234567", "901-234", "13579"] {
            assert!(!term.screen.contains(secret), "{}", term.screen);
        }
    }

    #[tokio::test]
    async fn a_rate_limit_says_how_long_and_is_not_retried() {
        let (server, dir) = (Server::new(), TempDir::new());
        server.on(SEND, rpc_error("FLOOD_WAIT_321"));
        let mut login = server.login(&dir).await;
        let mut term = Fake::typing(&["84901234567"]);
        let done = dialog(&mut login, &mut term, &BY_NUMBER, &mut false).await;
        assert!(done.is_err_and(|Failure(text)| text.contains("đợi 321 giây")));
        assert_eq!(server.count(SEND), 1);
    }
}
