//! Every way of signing in, against the test servers: throwaway numbers, a code
//! known in advance, and a second session that approves the QR codes.
//!
//! Prints one line a case and never a number.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use grammers_tl_types as tl;
use grammers_tl_types::functions as f;
use sha2::{Digest, Sha256, Sha512};
use telegram_core::connection::Connection;
use telegram_core::files::{read_private, write_private};
use telegram_core::login::{password_check, CodeKind, Login, LoginError, Step};
use telegram_core::Env;

use crate::config::Folder;
use crate::login::{me, new_login, open, ping, session_path};
use crate::{random, Failure};

/// Numbers the whole run may use.
const MOST_NUMBERS: usize = 12;
const PASSWORD: &str = "probe password";
const HINT: &str = "probe hint";

#[derive(Clone)]
struct Account {
    dc: i32,
    /// The last four digits.
    tail: String,
    path: PathBuf,
}

impl Account {
    fn phone(&self) -> String {
        format!("99966{}{}", self.dc, self.tail)
    }

    /// The same number, stored in a second file.
    fn second(&self, name: &str) -> Self {
        Self {
            path: self.path.with_extension(format!("{name}.json")),
            ..self.clone()
        }
    }
}

struct Run<'a> {
    folder: &'a Folder,
    used: Vec<String>,
    failed: usize,
}

fn need<T>(value: Option<T>) -> Result<T, Failure> {
    value.ok_or_else(|| "an earlier case left no account".into())
}

fn ensure(true_: bool, what: &str) -> Result<(), Failure> {
    true_.then_some(()).ok_or_else(|| what.into())
}

impl Run<'_> {
    fn case<T>(
        &mut self,
        name: &str,
        started: Instant,
        result: Result<(T, String), Failure>,
    ) -> Option<T> {
        let took = started.elapsed().as_secs_f32();
        match result {
            Ok((value, note)) => {
                println!("{name}: pass, {took:.1} s {note}");
                Some(value)
            }
            Err(Failure(error)) => {
                self.failed += 1;
                println!("{name}: FAIL, {took:.1} s, {error}");
                None
            }
        }
    }

    fn number(&mut self, dc: i32) -> Result<Account, Failure> {
        ensure(self.used.len() < MOST_NUMBERS, "no test number left")?;
        loop {
            let [a, b] = random::<2>()?;
            let tail = format!("{:04}", u16::from_le_bytes([a, b]) % 10_000);
            let path = session_path(self.folder, Env::Test, &tail)?;
            if !self.used.contains(&tail) && !path.exists() {
                self.used.push(tail.clone());
                return Ok(Account { dc, tail, path });
            }
        }
    }

    /// A login that has asked for a code.
    async fn start(&self, account: &Account) -> Result<(Login, String), Failure> {
        let mut login = new_login(self.folder, &account.path, Env::Test).await?;
        match login.phone(account.phone()).await {
            Ok(Step::Code {
                kind: CodeKind::Digits(length),
                ..
            }) => {
                let code = account.dc.to_string().repeat(length.max(0) as usize);
                Ok((login, code))
            }
            Ok(step) => {
                login.cancel().await;
                Err(format!("unexpected step {step:?}").into())
            }
            Err(error) => {
                login.cancel().await;
                Err(error.into())
            }
        }
    }

    /// Signs in, up to the password if there is one.
    async fn sign_in(&self, account: &Account) -> Result<(Login, Step), Failure> {
        let (mut login, code) = self.start(account).await?;
        match login.code(code).await {
            Ok(step) => Ok((login, step)),
            Err(error) => {
                login.cancel().await;
                Err(error.into())
            }
        }
    }

    /// A signed-in account on a new number of `dc`; on a refusal, another one.
    async fn fresh(&mut self, dc: i32) -> Result<(Account, i64, String), Failure> {
        let mut refused = Vec::new();
        for _ in 0..3 {
            let account = self.number(dc)?;
            match self.sign_up(&account).await {
                Ok((user, how)) => {
                    let note = if refused.is_empty() {
                        how
                    } else {
                        format!("{how}, refused before: {}", refused.join("; "))
                    };
                    return Ok((account, user, note));
                }
                Err(Failure(error)) => refused.push(error),
            }
        }
        Err(refused.join("; ").into())
    }

    async fn sign_up(&self, account: &Account) -> Result<(i64, String), Failure> {
        let (mut login, code) = self.start(account).await?;
        let (step, how) = match login.code(code).await {
            Err(LoginError::NoAccount) => (login.sign_up("Probe").await, "signed up"),
            step => (step, "number had an account"),
        };
        match step {
            Ok(Step::Done { user, .. }) => Ok((user, how.into())),
            other => {
                login.cancel().await;
                match other {
                    Ok(step) => Err(format!("unexpected step {step:?}").into()),
                    Err(error) => Err(error.into()),
                }
            }
        }
    }

    async fn log_out(&self, account: &Account) -> Result<(), Failure> {
        let connection = open(self.folder, &account.path, Env::Test)?;
        let result = connection.invoke(None, &f::auth::LogOut {}).await;
        if result.is_ok() {
            std::fs::remove_file(&account.path)?;
        }
        connection.close().await;
        result?;
        Ok(())
    }

    /// Scans `login`'s code with the session of `approver` until the login moves
    /// past the QR step. Says how long after the approval that was.
    async fn scan(&self, login: &mut Login, approver: &Account) -> Result<(Step, f32), Failure> {
        let connection = open(self.folder, &approver.path, Env::Test)?;
        let result = async {
            // Connected and known before the clock of the code runs.
            me(&connection).await?;
            let Step::Qr { link, .. } = login.qr().await? else {
                return Err("no QR code".into());
            };
            let token = token_of(&link).ok_or("no token in the link")?;
            let approve = async {
                tokio::time::sleep(Duration::from_secs(1)).await;
                let request = f::auth::AcceptLoginToken { token };
                connection
                    .invoke(None, &request)
                    .await
                    .map(|_| Instant::now())
            };
            let wait = async {
                for _ in 0..4 {
                    match login.wait_qr().await? {
                        Step::Qr { .. } => {}
                        step => return Ok((step, Instant::now())),
                    }
                }
                Err::<_, Failure>("the approval never arrived".into())
            };
            let (approved, waited) = tokio::join!(approve, wait);
            let approved = approved?;
            let (step, done) = waited?;
            Ok((step, done.saturating_duration_since(approved).as_secs_f32()))
        }
        .await;
        connection.close().await;
        result
    }

    fn child(&self, command: &str, account: &Account) -> Result<(bool, String), Failure> {
        let output = Command::new(std::env::current_exe()?)
            .args([command, "--as", "account", "--env", "test", "--number"])
            .arg(&account.tail)
            .output()?;
        let text = [output.stdout, output.stderr].concat();
        Ok((
            output.status.success(),
            String::from_utf8_lossy(&text).trim().into(),
        ))
    }
}

fn token_of(link: &str) -> Option<Vec<u8>> {
    let text = link.strip_prefix("tg://login?token=")?;
    let mut out = Vec::new();
    let (mut bits, mut held) = (0u32, 0u32);
    for c in text.bytes() {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            _ => return None,
        };
        bits = (bits << 6 | u32::from(value)) & 0xffff;
        held += 6;
        if held >= 8 {
            held -= 8;
            out.push((bits >> held) as u8);
        }
    }
    Some(out)
}

/// `SH(data, salt)` of <https://core.telegram.org/api/srp>.
fn salted(data: &[u8], salt: &[u8]) -> [u8; 32] {
    Sha256::digest([salt, data, salt].concat()).into()
}

/// `PH2` of the same page: the private exponent of a password.
fn password_key(password: &str, salt1: &[u8], salt2: &[u8]) -> Result<[u8; 32], Failure> {
    let first = salted(&salted(password.as_bytes(), salt1), salt2);
    let mut derived = [0; 64];
    pbkdf2::pbkdf2::<hmac::Hmac<Sha512>>(&first, salt1, 100_000, &mut derived)
        .map_err(|_| "pbkdf2 failed")?;
    Ok(salted(&derived, salt2))
}

async fn password_info(connection: &Connection) -> Result<tl::types::account::Password, Failure> {
    let tl::enums::account::Password::Password(info) =
        connection.invoke(None, &f::account::GetPassword {}).await?;
    Ok(info)
}

/// Sets `PASSWORD` on a test account that has none.
async fn set_password(connection: &Connection) -> Result<(), Failure> {
    let info = password_info(connection).await?;
    let tl::enums::PasswordKdfAlgo::Sha256Sha256Pbkdf2Hmacsha512iter100000Sha256ModPow(mut algo) =
        info.new_algo
    else {
        return Err("unknown password algorithm".into());
    };
    algo.salt1.extend(random::<32>()?);
    let key = password_key(PASSWORD, &algo.salt1, &algo.salt2)?;
    // With the key as the exponent, the second value is `g^x mod p`: the hash
    // the server stores. The first is not used.
    let (_, hash) = grammers_crypto::two_factor_auth::calculate_2fa(
        &algo.salt1,
        &algo.salt2,
        &algo.p,
        &algo.g,
        vec![1],
        key.to_vec(),
        "",
    );
    let request = f::account::UpdatePasswordSettings {
        password: tl::enums::InputCheckPasswordSrp::InputCheckPasswordEmpty,
        new_settings: tl::types::account::PasswordInputSettings {
            new_algo: Some(algo.into()),
            new_password_hash: Some(hash.to_vec()),
            hint: Some(HINT.into()),
            email: None,
            new_secure_settings: None,
        }
        .into(),
    };
    ensure(connection.invoke(None, &request).await?, "password refused")
}

async fn remove_password(connection: &Connection) -> Result<(), Failure> {
    let info = password_info(connection).await?;
    let request = f::account::UpdatePasswordSettings {
        password: password_check(info, PASSWORD.into()).await?,
        new_settings: tl::types::account::PasswordInputSettings {
            new_algo: Some(tl::enums::PasswordKdfAlgo::Unknown),
            new_password_hash: Some(Vec::new()),
            hint: Some(String::new()),
            email: None,
            new_secure_settings: None,
        }
        .into(),
    };
    ensure(connection.invoke(None, &request).await?, "not removed")
}

fn done(step: &Step, wanted: i64) -> Result<(), Failure> {
    match step {
        Step::Done { user, .. } => ensure(*user == wanted, "another user"),
        other => Err(format!("unexpected step {other:?}").into()),
    }
}

fn stored(path: &Path) -> bool {
    path.exists()
}

/// The cases that need no account: all that is left while the test servers
/// refuse the fixed code of their reserved numbers.
async fn without_account(run: &mut Run<'_>) {
    let t = Instant::now();
    let result = async {
        let account = run.number(1)?;
        let (mut login, code) = run.start(&account).await?;
        let home = login.home_dc();
        let answer = login.code(code).await;
        login.cancel().await;
        ensure(home? == 1, "did not move")?;
        ensure(!stored(&account.path), "a session file is left")?;
        let note = match answer {
            Ok(step) => format!("sign in: {step:?}"),
            Err(error) => format!("sign in: {error}"),
        };
        Ok((account, format!("(dc 2 -> 1, code step reached; {note})")))
    }
    .await;
    let moved = run.case("4 number of another datacenter, up to the code", t, result);

    let t = Instant::now();
    let result = async {
        let account = need(moved)?;
        let (login, _) = run.start(&account).await?;
        login.cancel().await;
        ensure(!stored(&account.path), "a session file is left")?;
        Ok(((), String::new()))
    }
    .await;
    run.case("10 cancel at the code step", t, result);

    let t = Instant::now();
    let result = expiry(run.folder).await.map(|note| ((), note));
    run.case("9 QR code expires and is replaced", t, result);
}

/// No number is involved: an unsigned session asks for QR codes and gives up.
async fn expiry(folder: &Folder) -> Result<String, Failure> {
    let path = session_path(folder, Env::Test, "0000")?.with_extension("expiry.json");
    let mut login = new_login(folder, &path, Env::Test).await?;
    let result = async {
        let first = login.qr().await?;
        let shown = Instant::now();
        while shown.elapsed() < Duration::from_secs(120) {
            let next = login.wait_qr().await?;
            ensure(matches!(next, Step::Qr { .. }), "not a QR step")?;
            if next != first {
                return Ok(shown.elapsed().as_secs_f32());
            }
        }
        Err::<_, Failure>("the code never changed".into())
    }
    .await;
    login.cancel().await;
    ensure(!stored(&path), "a session file is left")?;
    Ok(format!("(new code after {:.1} s)", result?))
}

pub async fn run(folder: &Folder, account: bool) -> Result<(), Failure> {
    let mut run = Run {
        folder,
        used: Vec::new(),
        failed: 0,
    };
    for dc in 1..=3 {
        let started = Instant::now();
        let result = ping(folder, dc).await.map(|ms| ((), format!("({ms} ms)")));
        run.case(&format!("ping dc {dc}"), started, result);
    }
    ensure(run.failed < 3, "no test datacenter answers")?;
    if !account {
        without_account(&mut run).await;
        return summary(&run);
    }

    let t = Instant::now();
    let result = run
        .fresh(2)
        .await
        .map(|(account, user, how)| ((account, user), format!("(dc 2, {how})")));
    let a = run.case("1 new number, sign up", t, result);

    let t = Instant::now();
    let result = async {
        let (account, user) = need(a.clone())?;
        run.log_out(&account).await?;
        let (_, step) = run.sign_in(&account).await?;
        done(&step, user)?;
        Ok(((), String::new()))
    }
    .await;
    run.case("2 old number signs in again", t, result);

    let t = Instant::now();
    let result = async {
        let (account, user) = need(a.clone())?;
        run.log_out(&account).await?;
        let (mut login, code) = run.start(&account).await?;
        let wrong: String = code
            .chars()
            .map(|c| if c == '9' { '8' } else { '9' })
            .collect();
        let answer = login.code(wrong).await;
        if answer != Err(LoginError::CodeInvalid) {
            login.cancel().await;
            return Err(format!("the wrong code gave {answer:?}").into());
        }
        ensure(!stored(&account.path), "a file before the end")?;
        done(&login.code(code).await?, user)?;
        Ok(((), String::new()))
    }
    .await;
    run.case("3 wrong code, then right", t, result);

    let t = Instant::now();
    let result = async {
        let account = run.number(1)?;
        let (mut login, code) = run.start(&account).await?;
        let home = login.home_dc()?;
        let step = match login.code(code).await {
            Err(LoginError::NoAccount) => login.sign_up("Probe").await,
            step => step,
        };
        match step {
            Ok(Step::Done { .. }) => {}
            other => {
                login.cancel().await;
                return Err(format!("unexpected {other:?}").into());
            }
        }
        run.log_out(&account).await?;
        ensure(home == 1, "did not move")?;
        Ok(((), "(connected to dc 2, number of dc 1)".into()))
    }
    .await;
    run.case("4 number of another datacenter", t, result);

    let t = Instant::now();
    let result = async {
        let account = need(a.clone())?.0.second("cancel");
        let (login, _) = run.start(&account).await?;
        login.cancel().await;
        ensure(!stored(&account.path), "a session file is left")?;
        Ok(((), String::new()))
    }
    .await;
    run.case("10 cancel at the code step", t, result);

    let t = Instant::now();
    let result = async {
        let (account, user) = need(a.clone())?;
        let second = account.second("qr");
        let mut login = new_login(folder, &second.path, Env::Test).await?;
        match run.scan(&mut login, &account).await {
            Ok((step, after)) => {
                done(&step, user)?;
                run.log_out(&second).await?;
                Ok(((), format!("(done {after:.1} s after the approval)")))
            }
            Err(error) => {
                login.cancel().await;
                Err(error)
            }
        }
    }
    .await;
    run.case("7 QR without password", t, result);

    let t = Instant::now();
    let result = expiry(folder).await.map(|note| ((), note));
    run.case("9 QR code expires and is replaced", t, result);

    // Its own number: the password cases sign in several times.
    let t = Instant::now();
    let result = async {
        let (account, user, _) = run.fresh(2).await?;
        let connection = open(folder, &account.path, Env::Test)?;
        let set = set_password(&connection).await;
        connection.close().await;
        set?;
        let second = account.second("password");
        let (mut login, step) = run.sign_in(&second).await?;
        ensure(
            step == Step::Password {
                hint: Some(HINT.into()),
            },
            "no password step with the hint",
        )?;
        done(&login.password(PASSWORD.into()).await?, user)?;
        run.log_out(&second).await?;
        Ok(((account, user), String::new()))
    }
    .await;
    let c = run.case("5 password set, sign in with hint", t, result);

    let t = Instant::now();
    let result = async {
        let (account, user) = need(c.clone())?;
        let second = account.second("retry");
        let (mut login, _) = run.sign_in(&second).await?;
        let answer = login.password("not it".into()).await;
        if answer != Err(LoginError::PasswordInvalid) {
            login.cancel().await;
            return Err(format!("the wrong password gave {answer:?}").into());
        }
        done(&login.password(PASSWORD.into()).await?, user)?;
        run.log_out(&second).await?;
        Ok(((), String::new()))
    }
    .await;
    run.case("6 wrong password, then right", t, result);

    let t = Instant::now();
    let result = async {
        let (account, user) = need(c.clone())?;
        let second = account.second("qr");
        let mut login = new_login(folder, &second.path, Env::Test).await?;
        let result = async {
            let (step, _) = run.scan(&mut login, &account).await?;
            ensure(matches!(step, Step::Password { .. }), "no password step")?;
            done(&login.password(PASSWORD.into()).await?, user)
        }
        .await;
        if let Err(error) = result {
            login.cancel().await;
            return Err(error);
        }
        run.log_out(&second).await?;
        Ok(((), String::new()))
    }
    .await;
    run.case("8 QR with password", t, result);

    let t = Instant::now();
    let result = need(a.clone()).and_then(|(account, _)| {
        for n in 1..=5 {
            let (ok, text) = run.child("whoami", &account)?;
            ensure(ok, &format!("run {n}: {text}"))?;
        }
        Ok(((), "(5 of 5 new processes)".into()))
    });
    run.case("11 reopen", t, result);

    let t = Instant::now();
    let result = need(a.clone()).and_then(|(account, _)| {
        let kept = read_private(&account.path)?.ok_or("no session")?;
        let (ok, text) = run.child("logout", &account)?;
        ensure(ok, &text)?;
        // The old keys again: the server must no longer take them.
        write_private(&account.path, &kept)?;
        let (ok, text) = run.child("whoami", &account)?;
        let answer = ensure(!ok && text.contains("sign in again"), &text);
        std::fs::remove_file(&account.path)?;
        answer?;
        Ok(((), format!("({text})")))
    });
    run.case("12 sign out, then reopen", t, result);

    if let Some((account, _)) = c {
        let t = Instant::now();
        let result = async {
            let connection = open(folder, &account.path, Env::Test)?;
            let removed = remove_password(&connection).await;
            connection.close().await;
            removed?;
            run.log_out(&account).await?;
            Ok(((), String::new()))
        }
        .await;
        run.case("cleanup: password removed, signed out", t, result);
    }
    summary(&run)
}

fn summary(run: &Run<'_>) -> Result<(), Failure> {
    println!(
        "test numbers used: {} of {MOST_NUMBERS}, failed cases: {}",
        run.used.len(),
        run.failed
    );
    ensure(run.failed == 0, "some cases failed")
}
