//! Signing an account in, by phone code or QR.
//!
//! The session lives in memory until the login is complete: an abandoned,
//! cancelled or failed one leaves no file behind. Requests that sign in are never
//! sent twice (see `methods`).

use std::fmt;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use grammers_crypto::two_factor_auth::{calculate_2fa, check_p_and_g};
use grammers_session::types::DcOption;
use grammers_tl_types as tl;
use grammers_tl_types::functions as f;
use grammers_tl_types::{Identifiable, RemoteCall};
use tl::enums::auth::{Authorization, LoginToken, SentCode};
use tokio::sync::Notify;

use crate::bot::wipe;
use crate::connection::{Connection, Limits};
use crate::error::TgError;
use crate::files::{read_private, write_private, SessionLock};
use crate::session::Save;
use crate::session::TgSession;
use crate::Env;

/// Where Telegram sent the code.
#[derive(Clone, PartialEq, Eq)]
pub enum Via {
    App,
    Sms,
    Call,
    /// The masked address.
    Email(String),
    /// Where to read it on Fragment.
    Fragment(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodeKind {
    /// So many digits.
    Digits(i32),
    Word,
    Phrase,
    /// A plain text field will have to do.
    Unknown,
}

pub(crate) fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Seconds a link that ends at `expires` is shown before the next is asked for.
/// Bounded both ways, in case the local clock is off: a fast one must not turn
/// into a request every second.
pub(crate) fn qr_life(expires: i32, now: u64) -> u32 {
    let left = u64::try_from(expires).unwrap_or(0).saturating_sub(now);
    u32::try_from(left.clamp(5, 30)).unwrap_or(30)
}

/// Waits for the scan, `life` seconds at most. A timer stands still while the
/// machine sleeps and the clock does not: on waking the link is over.
async fn until_scan(signal: &Notify, life: u32, now: impl Fn() -> u64) {
    let end = now() + u64::from(life);
    for _ in 0..life {
        let second = tokio::time::timeout(Duration::from_secs(1), signal.notified());
        if second.await.is_ok() || now() >= end {
            return;
        }
    }
}

/// What the login waits for.
#[derive(Clone, PartialEq, Eq)]
pub enum Step {
    Code {
        via: Via,
        kind: CodeKind,
        /// Seconds until another code may be asked for.
        wait: Option<u32>,
        resend: bool,
    },
    Password {
        hint: Option<String>,
    },
    Qr {
        link: String,
        /// Unix time.
        expires: i32,
    },
    Done {
        user: i64,
        name: String,
    },
}

/// The link signs in, and the rest names the user: only the shape is shown.
impl fmt::Debug for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Code {
                via,
                kind,
                wait,
                resend,
            } => {
                let via = match via {
                    Via::App => "app",
                    Via::Sms => "sms",
                    Via::Call => "call",
                    Via::Email(_) => "email",
                    Via::Fragment(_) => "fragment",
                };
                write!(
                    f,
                    "Code {{ {via}, {kind:?}, wait {wait:?}, resend {resend} }}"
                )
            }
            Self::Password { .. } => f.write_str("Password"),
            Self::Qr { .. } => f.write_str("Qr"),
            Self::Done { .. } => f.write_str("Done"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoginError {
    PhoneInvalid,
    PhoneBanned,
    /// The number has no account.
    NoAccount,
    CodeInvalid,
    CodeExpired,
    PasswordInvalid,
    RateLimited {
        seconds: u32,
    },
    /// Too many wrong or repeated attempts: wait, for a time not told.
    TooManyAttempts,
    AppOutdated,
    Frozen,
    PaymentRequired,
    EmailRequired,
    Unreachable,
    /// The password was not checked: ask for it again.
    TryAgain,
    UnknownPasswordAlgorithm,
    /// Not a command for the step the login is at.
    WrongStep,
    /// This session file exists already.
    AlreadySignedIn,
    Other(TgError),
}

impl fmt::Display for LoginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PhoneInvalid => f.write_str("that is not a phone number"),
            Self::PhoneBanned => f.write_str("this number is banned"),
            Self::NoAccount => f.write_str("this number has no account"),
            Self::CodeInvalid => f.write_str("wrong code"),
            Self::CodeExpired => f.write_str("the code expired"),
            Self::PasswordInvalid => f.write_str("wrong password"),
            Self::RateLimited { seconds } => write!(f, "rate limited for {seconds} s"),
            Self::TooManyAttempts => f.write_str("too many attempts, try again later"),
            Self::AppOutdated => f.write_str("this app is too old to sign in"),
            Self::Frozen => f.write_str("the account is frozen"),
            Self::PaymentRequired => {
                f.write_str("Telegram asks for payment: sign in in the Telegram app first")
            }
            Self::EmailRequired => {
                f.write_str("Telegram asks for an email: set one in the Telegram app first")
            }
            Self::Unreachable => f.write_str("could not reach Telegram"),
            Self::TryAgain => f.write_str("the password was not checked, try again"),
            Self::UnknownPasswordAlgorithm => f.write_str("unknown password algorithm"),
            Self::WrongStep => f.write_str("not expected at this step"),
            Self::AlreadySignedIn => f.write_str("already signed in: run logout first"),
            Self::Other(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for LoginError {}

impl LoginError {
    /// No answer came.
    pub fn lost(&self) -> bool {
        matches!(
            self,
            Self::Unreachable | Self::Other(TgError::Timeout | TgError::Unanswered)
        )
    }
}

impl From<TgError> for LoginError {
    fn from(error: TgError) -> Self {
        match error {
            TgError::RateLimited { seconds } => Self::RateLimited { seconds },
            TgError::Frozen => Self::Frozen,
            TgError::Network | TgError::Transport { .. } | TgError::Closed => Self::Unreachable,
            TgError::Rpc { code, name } => match name.as_str() {
                "PHONE_NUMBER_INVALID" => Self::PhoneInvalid,
                "PHONE_NUMBER_BANNED" => Self::PhoneBanned,
                "PHONE_NUMBER_UNOCCUPIED" => Self::NoAccount,
                "PHONE_CODE_INVALID" | "PHONE_CODE_EMPTY" => Self::CodeInvalid,
                "PHONE_CODE_EXPIRED" => Self::CodeExpired,
                "PASSWORD_HASH_INVALID" => Self::PasswordInvalid,
                "PHONE_PASSWORD_FLOOD" | "PHONE_NUMBER_FLOOD" => Self::TooManyAttempts,
                "UPDATE_APP_TO_LOGIN" => Self::AppOutdated,
                _ => Self::Other(TgError::Rpc { code, name }),
            },
            other => Self::Other(other),
        }
    }
}

fn is_rpc(error: &TgError, wanted: &str) -> bool {
    matches!(error, TgError::Rpc { name, .. } if name == wanted)
}

/// The step a sent code leads to. `sentCodeSuccess` is handled by the caller.
pub fn code_step(sent: &tl::types::auth::SentCode) -> Result<Step, LoginError> {
    use tl::enums::auth::SentCodeType as T;
    let (via, kind) = match &sent.r#type {
        T::App(t) => (Via::App, CodeKind::Digits(t.length)),
        T::Sms(t) => (Via::Sms, CodeKind::Digits(t.length)),
        T::Call(t) => (Via::Call, CodeKind::Digits(t.length)),
        T::EmailCode(t) => (
            Via::Email(t.email_pattern.clone()),
            CodeKind::Digits(t.length),
        ),
        T::FragmentSms(t) => (Via::Fragment(t.url.clone()), CodeKind::Digits(t.length)),
        T::FirebaseSms(t) => (Via::Sms, CodeKind::Digits(t.length)),
        T::SmsWord(_) => (Via::Sms, CodeKind::Word),
        T::SmsPhrase(_) => (Via::Sms, CodeKind::Phrase),
        // Switched off in the request; shown as a call if sent all the same.
        T::FlashCall(_) | T::MissedCall(_) => (Via::Call, CodeKind::Unknown),
        T::SetUpEmailRequired(_) => return Err(LoginError::EmailRequired),
    };
    Ok(Step::Code {
        via,
        kind,
        wait: sent.timeout.and_then(|t| u32::try_from(t).ok()),
        resend: sent.next_type.is_some(),
    })
}

fn base64url(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for i in 0..=chunk.len() {
            out.push(ABC[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

/// Whether `p` is a full 2048-bit number and `0 < g_b < p`.
fn in_range(g_b: &[u8], p: &[u8]) -> bool {
    let start = g_b.iter().position(|&b| b != 0);
    let g_b = start.map_or(&[][..], |at| &g_b[at..]);
    p.len() == 256 && p[0] >= 0x80 && !g_b.is_empty() && (g_b.len(), g_b) < (p.len(), p)
}

/// The answer to `account.getPassword`, for checking `password` against it.
///
/// Its own task: the arithmetic panics on parameters it does not expect.
pub async fn password_check(
    info: tl::types::account::Password,
    mut password: String,
) -> Result<tl::enums::InputCheckPasswordSrp, LoginError> {
    use tl::enums::PasswordKdfAlgo as Algo;
    let algo = match info.current_algo {
        Some(Algo::Sha256Sha256Pbkdf2Hmacsha512iter100000Sha256ModPow(algo)) => algo,
        _ => {
            wipe(&mut password);
            return Err(LoginError::UnknownPasswordAlgorithm);
        }
    };
    let (Some(g_b), Some(srp_id)) = (info.srp_b, info.srp_id) else {
        wipe(&mut password);
        return Err(LoginError::Other(TgError::Protocol));
    };
    let mut a = vec![0; 256];
    File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(&mut a))
        .map_err(|_| {
            wipe(&mut password);
            LoginError::Other(TgError::Protocol)
        })?;
    let task = tokio::task::spawn_blocking(move || {
        let fits = in_range(&g_b, &algo.p) && check_p_and_g(&algo.p, &algo.g);
        let found = fits.then(|| {
            calculate_2fa(
                &algo.salt1,
                &algo.salt2,
                &algo.p,
                &algo.g,
                g_b,
                a,
                &password,
            )
        });
        wipe(&mut password);
        found
    });
    match task.await {
        Ok(Some((m1, g_a))) => Ok(tl::types::InputCheckPasswordSrp {
            srp_id,
            a: g_a.to_vec(),
            m1: m1.to_vec(),
        }
        .into()),
        // Refused parameters and a panic alike.
        _ => Err(LoginError::UnknownPasswordAlgorithm),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Start,
    Code,
    Password,
    Qr,
    /// The number has no account; test servers can sign it up.
    NoAccount,
    /// Signed in, but the session could not be stored: only `cancel` is left.
    Unsaved,
    Over,
}

/// What giving a login up left behind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// No session is left open on the account.
    Closed,
    /// A session may be left open on the account.
    MaybeOpen,
    /// The login was complete already: the session is stored and was kept.
    Saved { user: i64, name: String },
}

pub struct Login {
    connection: Connection,
    /// The session as it would be stored.
    memory: Arc<Mutex<Vec<u8>>>,
    store: Save,
    username: Option<String>,
    /// Held from the first request to the write, so two logins cannot race.
    lock: Option<SessionLock>,
    api_id: i32,
    api_hash: String,
    phone: String,
    code_hash: String,
    stage: Stage,
    /// The stored account: its id and name.
    account: Option<(i64, String)>,
    email: bool,
    can_resend: bool,
    restarted: bool,
    /// A request that may have signed the key in has gone out.
    may_be_in: bool,
    token: Vec<u8>,
    /// The last QR export failed: the next one does not wait for a scan.
    retry: bool,
    /// The datacenter known to answer.
    reached: Option<i32>,
    signal: Option<Arc<Notify>>,
}

pub(crate) fn wipe_bytes(secret: &mut [u8]) {
    secret.fill(0);
    std::hint::black_box(secret);
}

/// Keeps the newest stored form, leaving no copy of the one before.
pub(crate) fn keep(memory: &Mutex<Vec<u8>>, bytes: &[u8]) {
    let mut memory = memory.lock().unwrap_or_else(PoisonError::into_inner);
    wipe_bytes(&mut memory);
    *memory = bytes.to_vec();
}

/// A stored session that is wiped however its holder ends.
pub(crate) struct Wiped(pub(crate) Vec<u8>);

impl Drop for Wiped {
    fn drop(&mut self) {
        wipe_bytes(&mut self.0);
    }
}

/// A text that is wiped however its holder ends, a dropped future included.
pub(crate) struct Secret(pub(crate) String);

impl Drop for Secret {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

impl Drop for Login {
    fn drop(&mut self) {
        wipe_bytes(&mut self.memory.lock().unwrap_or_else(PoisonError::into_inner));
        wipe(&mut self.api_hash);
        wipe(&mut self.phone);
        wipe(&mut self.code_hash);
    }
}

impl fmt::Debug for Login {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Login")
    }
}

/// shortcut: the serialized requests inside the network library are not zeroed;
/// only a library change could do that.
impl Login {
    /// A login whose session goes to the file at `path`. Nothing is sent yet.
    /// `dcs` replaces datacenter entries, for tests.
    pub async fn new(
        path: &Path,
        env: Env,
        api_id: i32,
        mut api_hash: String,
        limits: Limits,
        dcs: Vec<DcOption>,
    ) -> Result<Self, LoginError> {
        let store = |_| LoginError::Other(TgError::SessionStore);
        let lock = SessionLock::acquire(path).map_err(store);
        let existing = read_private(path).map_err(store);
        let (lock, existing) = match (lock, existing) {
            (Ok(lock), Ok(existing)) => (lock, existing),
            (Err(error), _) | (_, Err(error)) => {
                wipe(&mut api_hash);
                return Err(error);
            }
        };
        if existing.is_some() {
            wipe(&mut api_hash);
            return Err(LoginError::AlreadySignedIn);
        }
        let target = path.to_owned();
        let store = Box::new(move |bytes: &[u8]| write_private(&target, bytes));
        let mut login = Self::with_store(env, api_id, api_hash, limits, &dcs, store)?;
        login.lock = Some(lock);
        Ok(login)
    }

    /// A login whose session is handed to `store` once it is complete.
    pub fn with_store(
        env: Env,
        api_id: i32,
        api_hash: String,
        limits: Limits,
        dcs: &[DcOption],
        store: Save,
    ) -> Result<Self, LoginError> {
        let memory = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&memory);
        let session = TgSession::new(
            env,
            None,
            Box::new(move |bytes| {
                keep(&sink, bytes);
                Ok(())
            }),
        )
        .map_err(|_| TgError::SessionStore)?;
        session.preset(dcs).map_err(|_| TgError::SessionStore)?;
        // Or a login that never changes a key or a datacenter has nothing to keep.
        keep(
            &memory,
            &session.stored().map_err(|_| TgError::SessionStore)?,
        );
        Ok(Self {
            connection: Connection::new(session, api_id, limits),
            memory,
            store,
            username: None,
            lock: None,
            api_id,
            api_hash,
            phone: String::new(),
            code_hash: String::new(),
            stage: Stage::Start,
            account: None,
            email: false,
            can_resend: false,
            restarted: false,
            may_be_in: false,
            token: Vec::new(),
            retry: false,
            reached: None,
            signal: None,
        })
    }

    /// The stored form of the session, once signed in.
    pub fn stored(&self) -> Vec<u8> {
        self.memory
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The username of the account, once signed in.
    pub fn username(&self) -> Option<&str> {
        self.username.as_deref()
    }

    /// Whether a QR code is what the login waits for.
    pub fn awaits_scan(&self) -> bool {
        self.stage == Stage::Qr
    }

    /// Whether the session is stored and the login is over.
    pub fn is_over(&self) -> bool {
        self.stage == Stage::Over
    }

    pub fn home_dc(&self) -> Result<i32, LoginError> {
        Ok(self.connection.home_dc()?)
    }

    fn at(&self, stage: Stage) -> Result<(), LoginError> {
        (self.stage == stage)
            .then_some(())
            .ok_or(LoginError::WrongStep)
    }

    /// Connects to the home datacenter with a request that may be repeated, so
    /// that making a key does not eat the time of a request that is sent once.
    async fn reach(&mut self) -> Result<(), TgError> {
        let home = self.connection.home_dc()?;
        if self.reached != Some(home) {
            self.connection.invoke(None, &f::help::GetConfig {}).await?;
            self.reached = Some(home);
        }
        Ok(())
    }

    /// One request, moved to the datacenter the server names at most once.
    async fn call<R>(&mut self, request: &R) -> Result<R::Return, TgError>
    where
        R: RemoteCall + Identifiable,
    {
        self.reach().await?;
        match self.connection.invoke(None, request).await {
            Err(TgError::Migrate { dc }) => {
                self.connection.move_home(dc).await?;
                self.reach().await?;
                self.connection.invoke(None, request).await
            }
            answer => answer,
        }
    }

    /// Asks for a code for `phone`, digits with the country code.
    pub async fn phone(&mut self, mut phone: String) -> Result<Step, LoginError> {
        if let Err(error) = self.at(Stage::Start) {
            wipe(&mut phone);
            return Err(error);
        }
        wipe(&mut self.phone);
        self.phone = phone;
        self.send_code().await
    }

    async fn send_code(&mut self) -> Result<Step, LoginError> {
        let mut request = f::auth::SendCode {
            phone_number: self.phone.clone(),
            api_id: self.api_id,
            api_hash: self.api_hash.clone(),
            settings: tl::types::CodeSettings {
                allow_flashcall: false,
                current_number: false,
                allow_app_hash: false,
                allow_missed_call: false,
                allow_firebase: false,
                unknown_number: false,
                logout_tokens: None,
                token: None,
                app_sandbox: None,
            }
            .into(),
        };
        let mut answer = self.call(&request).await;
        if !self.restarted && matches!(&answer, Err(e) if is_rpc(e, "AUTH_RESTART")) {
            self.restarted = true;
            answer = self.call(&request).await;
        }
        wipe(&mut request.phone_number);
        wipe(&mut request.api_hash);
        self.sent(answer?).await
    }

    async fn sent(&mut self, sent: SentCode) -> Result<Step, LoginError> {
        match sent {
            SentCode::Code(sent) => {
                let step = code_step(&sent)?;
                if let Step::Code { via, resend, .. } = &step {
                    self.email = matches!(via, Via::Email(_));
                    self.can_resend = *resend;
                }
                wipe(&mut self.code_hash);
                self.code_hash = sent.phone_code_hash;
                self.stage = Stage::Code;
                Ok(step)
            }
            SentCode::Success(done) => self.finish(done.authorization).await,
            SentCode::PaymentRequired(_) => Err(LoginError::PaymentRequired),
        }
    }

    pub async fn resend(&mut self) -> Result<Step, LoginError> {
        self.at(Stage::Code)?;
        if !self.can_resend {
            return Err(LoginError::WrongStep);
        }
        let mut request = f::auth::ResendCode {
            phone_number: self.phone.clone(),
            phone_code_hash: self.code_hash.clone(),
            reason: None,
        };
        let answer = self.call(&request).await;
        wipe(&mut request.phone_number);
        wipe(&mut request.phone_code_hash);
        self.sent(answer?).await
    }

    pub async fn code(&mut self, mut code: String) -> Result<Step, LoginError> {
        if let Err(error) = self.at(Stage::Code) {
            wipe(&mut code);
            return Err(error);
        }
        let email = self.email;
        let mut request = f::auth::SignIn {
            phone_number: self.phone.clone(),
            phone_code_hash: self.code_hash.clone(),
            phone_code: (!email).then(|| code.clone()),
            email_verification: email
                .then(|| tl::types::EmailVerificationCode { code: code.clone() }.into()),
        };
        wipe(&mut code);
        self.may_be_in = true;
        let answer = self.call(&request).await;
        wipe(&mut request.phone_number);
        wipe(&mut request.phone_code_hash);
        if let Some(code) = request.phone_code.as_mut() {
            wipe(code);
        }
        if let Some(tl::enums::EmailVerification::Code(sent)) = &mut request.email_verification {
            wipe(&mut sent.code);
        }
        match answer {
            Ok(Authorization::SignUpRequired(_)) => {
                self.stage = Stage::NoAccount;
                Err(LoginError::NoAccount)
            }
            Ok(done) => self.finish(done).await,
            Err(e) if is_rpc(&e, "SESSION_PASSWORD_NEEDED") => self.ask_password().await,
            Err(e) if is_rpc(&e, "AUTH_RESTART") && !self.restarted => {
                self.restarted = true;
                self.send_code().await
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Creates the account of a number that has none. The method list refuses it
    /// anywhere but on the test servers.
    pub async fn sign_up(&mut self, first_name: &str) -> Result<Step, LoginError> {
        self.at(Stage::NoAccount)?;
        let mut request = f::auth::SignUp {
            no_joined_notifications: true,
            phone_number: self.phone.clone(),
            phone_code_hash: self.code_hash.clone(),
            first_name: first_name.to_owned(),
            last_name: String::new(),
        };
        let answer = self.call(&request).await;
        wipe(&mut request.phone_number);
        wipe(&mut request.phone_code_hash);
        match answer? {
            done @ Authorization::Authorization(_) => self.finish(done).await,
            Authorization::SignUpRequired(_) => Err(LoginError::NoAccount),
        }
    }

    async fn password_info(&mut self) -> Result<tl::types::account::Password, LoginError> {
        let tl::enums::account::Password::Password(info) =
            self.call(&f::account::GetPassword {}).await?;
        Ok(info)
    }

    async fn ask_password(&mut self) -> Result<Step, LoginError> {
        self.stage = Stage::Password;
        self.signal = None;
        self.connection.watch_login_token(false);
        // Without the hint if it cannot be read: the code is spent, and each
        // check reads the parameters again.
        let hint = match self.password_info().await {
            Ok(info) => info.hint,
            Err(error) if error.lost() => None,
            Err(error) => return Err(error),
        };
        Ok(Step::Password { hint })
    }

    /// Each try reads the parameters afresh: they are good for one check.
    pub async fn password(&mut self, password: String) -> Result<Step, LoginError> {
        let mut password = Secret(password);
        self.at(Stage::Password)?;
        let info = match self.password_info().await {
            Err(error) if error.lost() => return Err(LoginError::TryAgain),
            info => info?,
        };
        let password = password_check(info, std::mem::take(&mut password.0)).await?;
        self.may_be_in = true;
        match self.call(&f::auth::CheckPassword { password }).await {
            Ok(done @ Authorization::Authorization(_)) => self.finish(done).await,
            Ok(Authorization::SignUpRequired(_)) => Err(LoginError::Other(TgError::Protocol)),
            Err(e) if is_rpc(&e, "SRP_ID_INVALID") => Err(LoginError::TryAgain),
            Err(e) => Err(e.into()),
        }
    }

    /// Asks for a QR link to show.
    pub async fn qr(&mut self) -> Result<Step, LoginError> {
        self.at(Stage::Start)?;
        // A pool started before this would drop the signal.
        self.connection.close().await;
        self.signal = Some(self.connection.watch_login_token(true));
        self.stage = Stage::Qr;
        self.export().await
    }

    /// Waits until the link is scanned or expires, then says what follows: the
    /// same or a new link to show, the password, or done.
    pub async fn wait_qr(&mut self) -> Result<Step, LoginError> {
        self.at(Stage::Qr)?;
        let signal = self.signal.clone().ok_or(LoginError::WrongStep)?;
        let Step::Qr { expires, .. } = self.shown() else {
            return Err(LoginError::WrongStep);
        };
        if !self.retry {
            until_scan(&signal, qr_life(expires, unix_now()), unix_now).await;
        }
        self.export().await
    }

    fn shown(&self) -> Step {
        let (expires, token) = self.token.split_at(self.token.len().min(4));
        Step::Qr {
            link: format!("tg://login?token={}", base64url(token)),
            expires: expires.try_into().map_or(0, i32::from_le_bytes),
        }
    }

    async fn export(&mut self) -> Result<Step, LoginError> {
        let step = self.export_once().await;
        self.retry = step.is_err();
        step
    }

    async fn export_once(&mut self) -> Result<Step, LoginError> {
        // Nothing can have signed in before the datacenter answers.
        self.reach().await?;
        self.may_be_in = true;
        let mut request = f::auth::ExportLoginToken {
            api_id: self.api_id,
            api_hash: self.api_hash.clone(),
            except_ids: Vec::new(),
        };
        let mut answer = self.call(&request).await;
        if !self.restarted && matches!(&answer, Err(e) if is_rpc(e, "AUTH_RESTART")) {
            self.restarted = true;
            answer = self.call(&request).await;
        }
        wipe(&mut request.api_hash);
        if let Ok(LoginToken::MigrateTo(moved)) = &answer {
            let request = f::auth::ImportLoginToken {
                token: moved.token.clone(),
            };
            self.connection.move_home(moved.dc_id).await?;
            self.reach().await?;
            answer = self.connection.invoke(None, &request).await;
        }
        match answer {
            Ok(LoginToken::Token(new)) => {
                self.token = [new.expires.to_le_bytes().to_vec(), new.token].concat();
                Ok(self.shown())
            }
            Ok(LoginToken::Success(done)) => self.finish(done.authorization).await,
            // Moved twice.
            Ok(LoginToken::MigrateTo(_)) => Err(LoginError::Other(TgError::Protocol)),
            Err(e) if is_rpc(&e, "SESSION_PASSWORD_NEEDED") => self.ask_password().await,
            Err(e) => Err(e.into()),
        }
    }

    /// Signed in: stores the session, then closes the connection. In that order,
    /// so a login that cannot be stored can still sign itself out.
    async fn finish(&mut self, done: Authorization) -> Result<Step, LoginError> {
        self.may_be_in = true;
        let Authorization::Authorization(done) = done else {
            return Err(LoginError::NoAccount);
        };
        let tl::enums::User::User(user) = done.user else {
            return Err(LoginError::Other(TgError::Protocol));
        };
        let mut bytes = self
            .memory
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let kept = !bytes.is_empty() && (self.store)(&bytes).is_ok();
        wipe_bytes(&mut bytes);
        if !kept {
            // A login that cannot be kept must not stay open on the account:
            // the caller's `cancel` signs it out and says whether it did.
            self.stage = Stage::Unsaved;
            return Err(LoginError::Other(TgError::SessionStore));
        }
        let name = [user.first_name, user.last_name]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
        // Before anything is awaited: a stored login is never signed out.
        self.stage = Stage::Over;
        self.account = Some((user.id, name.clone()));
        self.username = user.username;
        self.connection.close().await;
        self.signal = None;
        self.lock = None;
        Ok(Step::Done {
            user: user.id,
            name,
        })
    }

    /// Whether giving up now has a sign-in to take back.
    pub fn may_be_open(&self) -> bool {
        self.stage != Stage::Over && self.may_be_in
    }

    /// What giving up without another request would leave.
    pub fn outcome(&self) -> Outcome {
        match &self.account {
            Some((user, name)) => Outcome::Saved {
                user: *user,
                name: name.clone(),
            },
            None if self.may_be_open() => Outcome::MaybeOpen,
            None => Outcome::Closed,
        }
    }

    /// Whether the server confirmed that this key is not signed in.
    async fn log_out(&self) -> bool {
        let answer = self.connection.invoke(None, &f::auth::LogOut {}).await;
        // A key that never got in is refused, which is as good.
        matches!(answer, Ok(_) | Err(TgError::LoginRequired(_)))
    }

    /// Gives the login up. Also the way to clean up after a command whose future
    /// was dropped: an answer that was lost may have signed the key in.
    pub async fn cancel(mut self) -> Outcome {
        self.give_up().await
    }

    /// [`cancel`](Self::cancel) that keeps the login, so that a dropped call of
    /// it can be made again.
    pub async fn give_up(&mut self) -> Outcome {
        let mut closed = true;
        if self.stage != Stage::Over {
            if self.may_be_in {
                closed = self.log_out().await;
                if !closed {
                    // Once more, on a new connection.
                    self.connection.close().await;
                    closed = self.log_out().await;
                }
            }
            if self.stage != Stage::Unsaved && !self.code_hash.is_empty() {
                let mut request = f::auth::CancelCode {
                    phone_number: self.phone.clone(),
                    phone_code_hash: self.code_hash.clone(),
                };
                // Best effort: the code dies by itself.
                let _ = self.connection.invoke(None, &request).await;
                wipe(&mut request.phone_number);
                wipe(&mut request.phone_code_hash);
            }
        }
        self.connection.close().await;
        match self.outcome() {
            Outcome::MaybeOpen if closed => Outcome::Closed,
            left => left,
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use grammers_tl_types::Deserializable;

    #[tokio::test]
    async fn a_login_given_up_while_closing_is_told_as_saved() {
        let dir = std::env::temp_dir().join(format!("telegram-core-saved-{}", std::process::id()));
        // Private, as the session's folder has to be.
        std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
            .recursive(true)
            .create(&dir)
            .unwrap();
        // Nowhere: nothing here may reach a real datacenter.
        let dcs = (1..=3)
            .map(|id| DcOption {
                id,
                ipv4: "127.0.0.1:1".parse().unwrap(),
                ipv6: "[::1]:1".parse().unwrap(),
                auth_key: None,
            })
            .collect();
        let path = dir.join("session.json");
        let limits = Limits::default();
        let mut login = Login::new(&path, Env::Test, 1, "hash".into(), limits, dcs)
            .await
            .unwrap();
        // flags, flags2, id
        let mut bytes = [0; 16];
        bytes[8] = 77;
        let done = tl::types::auth::Authorization {
            setup_password_required: false,
            otherwise_relogin_days: None,
            tmp_sessions: None,
            future_auth_token: None,
            user: tl::types::User::from_bytes(&bytes).unwrap().into(),
        };
        keep(&login.memory, b"a session");
        let busy = login.connection.hold(1).await;
        let closing = login.finish(done.into());
        assert!(tokio::time::timeout(Duration::from_millis(50), closing)
            .await
            .is_err());
        let saved = Outcome::Saved {
            user: 77,
            name: String::new(),
        };
        assert_eq!(login.outcome(), saved);
        drop(busy);
        assert_eq!(login.cancel().await, saved);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_link_ends_with_the_scan_its_time_or_the_sleep_of_the_machine() {
        let begun = tokio::time::Instant::now();
        let signal = Notify::new();
        let awake = || 1000 + begun.elapsed().as_secs();

        until_scan(&signal, 30, awake).await;
        assert_eq!(begun.elapsed().as_secs(), 30);
        // The clock was set back: no longer than that either.
        until_scan(&signal, 30, || 1000).await;
        assert_eq!(begun.elapsed().as_secs(), 60);
        // It sleeps through the first second.
        let slept = std::cell::Cell::new(1000);
        until_scan(&signal, 30, || slept.replace(9000)).await;
        assert_eq!(begun.elapsed().as_secs(), 61);

        signal.notify_one();
        until_scan(&signal, 30, awake).await;
        assert_eq!(begun.elapsed().as_secs(), 61);
    }

    #[test]
    fn secrets_are_overwritten() {
        let memory = Mutex::new(vec![1, 2]);
        keep(&memory, &[3]);
        assert_eq!(*memory.lock().unwrap_or_else(PoisonError::into_inner), [3]);
        let mut bytes = [7; 4];
        wipe_bytes(&mut bytes);
        assert_eq!(bytes, [0; 4]);
    }
}
