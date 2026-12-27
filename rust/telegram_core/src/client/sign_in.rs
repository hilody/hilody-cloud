//! Signing in: a bot by its token, an account by code or QR. One call at a time.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use grammers_tl_types as tl;
use grammers_tl_types::functions as f;
use tokio::sync::MutexGuard;

use super::types::{CodeKind, CodeVia, SignInStep, TgUser};
use super::{convert, locked, Client, Failure, FailureKind};
use crate::bot::{is_bot_token, wipe};
use crate::error::TgError;
use crate::files::FileError;
use crate::login::{self, Login, LoginError, Outcome, Step};

/// The one call of a sign-in that the account's methods make.
enum Command {
    Phone(String),
    Resend,
    Code(String),
    Password(String),
    Qr,
}

impl Client {
    /// The token is not kept, the session is.
    pub async fn sign_in_bot(&self, mut token: String) -> Result<SignInStep, Failure> {
        let signing = self.only_one();
        if !is_bot_token(&token) {
            wipe(&mut token);
            return Err(Failure::of(FailureKind::BadToken));
        }
        let _signing = signing?;
        if locked(&self.link).is_some() {
            return Err(TgError::NotAllowed.into());
        }
        let mut cancels = self.cancels.subscribe();
        tokio::select! {
            biased;
            () = self.until_closed() => Err(Failure::of(FailureKind::Closed)),
            done = self.import_bot(token) => done,
            _ = cancels.changed() => Err(Failure::of(FailureKind::Closed)),
        }
    }

    async fn import_bot(&self, mut token: String) -> Result<SignInStep, Failure> {
        // Left by a call that was dropped.
        let old = locked(&self.pending).take();
        if let Some(old) = old {
            old.connection.shutdown().await;
        }
        let link = self.link(None).map_err(|_| TgError::SessionStore)?;
        self.install(&self.pending, Arc::clone(&link))?;
        let mut request = f::auth::ImportBotAuthorization {
            flags: 0,
            api_id: self.config.api_id,
            api_hash: self.config.api_hash.clone(),
            bot_auth_token: std::mem::take(&mut token),
        };
        let mut answer = link.connection.invoke(None, &request).await;
        if let Err(TgError::Migrate { dc }) = answer {
            answer = match link.connection.move_home(dc).await {
                Ok(()) => link.connection.invoke(None, &request).await,
                Err(error) => Err(error),
            };
        }
        wipe(&mut request.api_hash);
        wipe(&mut request.bot_auth_token);
        let user = match answer {
            Ok(tl::enums::auth::Authorization::Authorization(done)) => match done.user {
                tl::enums::User::User(user) => Ok(convert::user(user)),
                tl::enums::User::Empty(_) => Err(TgError::Protocol),
            },
            Ok(tl::enums::auth::Authorization::SignUpRequired(_)) => Err(TgError::Protocol),
            Err(error) => Err(error),
        };
        let user = match user {
            Ok(user) => user,
            Err(error) => {
                link.connection.shutdown().await;
                *locked(&self.pending) = None;
                return Err(error.into());
            }
        };
        self.install(&self.link, Arc::clone(&link))?;
        *locked(&self.pending) = None;
        let bytes = locked(&link.memory).clone();
        (self.changes)(&bytes);
        link.live.store(true, Ordering::SeqCst);
        Ok(SignInStep::Done { user })
    }

    pub async fn send_code(&self, phone: String) -> Result<SignInStep, Failure> {
        self.account_step(Command::Phone(phone)).await
    }

    pub async fn resend_code(&self) -> Result<SignInStep, Failure> {
        self.account_step(Command::Resend).await
    }

    pub async fn submit_code(&self, code: String) -> Result<SignInStep, Failure> {
        self.account_step(Command::Code(code)).await
    }

    pub async fn submit_password(&self, password: String) -> Result<SignInStep, Failure> {
        self.account_step(Command::Password(password)).await
    }

    /// The first call shows a link; each later one waits for the scan or the end
    /// of the link, and answers what follows. Call again after a failure.
    pub async fn qr_next(&self) -> Result<SignInStep, Failure> {
        self.account_step(Command::Qr).await
    }

    fn only_one(&self) -> Result<MutexGuard<'_, Option<Login>>, Failure> {
        if *self.closed.borrow() {
            return Err(Failure::of(FailureKind::Closed));
        }
        self.signing
            .try_lock()
            .map_err(|_| Failure::of(FailureKind::Busy))
    }

    /// No deadline of its own: every request inside has one, and a step given up
    /// half way would not know what Telegram holds.
    async fn account_step(&self, command: Command) -> Result<SignInStep, Failure> {
        let mut slot = self.only_one()?;
        if locked(&self.link).is_some() {
            return Err(TgError::NotAllowed.into());
        }
        let login = match &mut *slot {
            Some(login) => login,
            empty => empty.insert(self.new_login()?),
        };
        let mut cancels = self.cancels.subscribe();
        let answer = tokio::select! {
            biased;
            () = self.until_closed() => None,
            answer = run(login, command) => Some(answer),
            _ = cancels.changed() => None,
        };
        // A session that was stored is a sign-in, however the call ended.
        if login.is_over() {
            return self.adopt(&mut slot).await;
        }
        match answer {
            None => Err(Failure::of(FailureKind::Closed)),
            Some(Ok(step)) => Ok(convert_step(step)),
            Some(Err(error)) => {
                if matches!(error, LoginError::NoAccount) {
                    login.give_up().await;
                    *slot = None;
                }
                Err(error.into())
            }
        }
    }

    fn new_login(&self) -> Result<Login, Failure> {
        let changes = Arc::clone(&self.changes);
        Ok(Login::with_store(
            self.config.env,
            self.config.api_id,
            self.config.api_hash.clone(),
            self.config.limits,
            &self.config.dcs,
            Box::new(move |bytes| {
                changes(bytes);
                Ok::<(), FileError>(())
            }),
        )?)
    }

    /// The login is complete and its connection closed: goes on with a new one
    /// for the session it stored.
    async fn adopt(&self, slot: &mut Option<Login>) -> Result<SignInStep, Failure> {
        let Some(login) = slot.as_mut() else {
            return Err(TgError::Protocol.into());
        };
        let Outcome::Saved { user, name } = login.outcome() else {
            return Err(TgError::Protocol.into());
        };
        let username = login.username().map(str::to_owned);
        let stored = login.stored();
        // Its connection may still be closing if the call was cancelled.
        login.give_up().await;
        *slot = None;
        let link = self
            .link(Some(&stored))
            .map_err(|_| TgError::SessionStore)?;
        link.live.store(true, Ordering::SeqCst);
        self.install(&self.link, link)?;
        *locked(&self.me) = Some(user);
        Ok(SignInStep::Done {
            user: TgUser {
                id: user,
                name,
                username,
            },
        })
    }

    /// Gives the sign-in up; a session already answered as done stays. `true`: a
    /// session may still be open at Telegram, under Devices.
    pub async fn cancel_sign_in(&self) -> Result<bool, Failure> {
        if *self.closed.borrow() {
            return Err(Failure::of(FailureKind::Closed));
        }
        self.cancels.send_modify(|n| *n += 1);
        let mut slot = self.signing.lock().await;
        let mut open = false;
        if let Some(login) = slot.as_mut() {
            open = login.give_up().await == Outcome::MaybeOpen;
            *slot = None;
        }
        let pending = locked(&self.pending).clone();
        if let Some(link) = pending {
            // The answer to the token may have been lost.
            let answer = link.connection.invoke(None, &f::auth::LogOut {}).await;
            open |= !matches!(answer, Ok(_) | Err(TgError::LoginRequired(_)));
            link.connection.shutdown().await;
            *locked(&self.pending) = None;
        }
        Ok(open)
    }
}

async fn run(login: &mut Login, command: Command) -> Result<Step, LoginError> {
    match command {
        Command::Phone(phone) => login.phone(phone).await,
        Command::Resend => login.resend().await,
        Command::Code(code) => login.code(code).await,
        Command::Password(password) => login.password(password).await,
        Command::Qr if login.awaits_scan() => login.wait_qr().await,
        Command::Qr => login.qr().await,
    }
}

fn convert_step(step: Step) -> SignInStep {
    match step {
        Step::Code {
            via,
            kind,
            wait,
            resend,
        } => {
            let (via, target) = match via {
                login::Via::App => (CodeVia::App, None),
                login::Via::Sms => (CodeVia::Sms, None),
                login::Via::Call => (CodeVia::Call, None),
                login::Via::Email(at) => (CodeVia::Email, Some(at)),
                login::Via::Fragment(at) => (CodeVia::Fragment, Some(at)),
            };
            let (kind, length) = match kind {
                login::CodeKind::Digits(length) => (CodeKind::Digits, Some(length)),
                login::CodeKind::Word => (CodeKind::Word, None),
                login::CodeKind::Phrase => (CodeKind::Phrase, None),
                login::CodeKind::Unknown => (CodeKind::Unknown, None),
            };
            SignInStep::Code {
                via,
                kind,
                length,
                wait,
                can_resend: resend,
                target,
            }
        }
        Step::Password { hint } => SignInStep::Password { hint },
        Step::Qr { link, .. } => SignInStep::Qr { link },
        Step::Done { user, name } => SignInStep::Done {
            user: TgUser {
                id: user,
                name,
                username: None,
            },
        },
    }
}
