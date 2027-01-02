//! One object for one Telegram connection, one request for each call: the shape
//! of the Dart `TelegramClient`. Pacing, batching and walking are the caller's.
//!
//! The session is never written here: each change goes to the caller.

mod account;
mod bot;
mod bot_chat;
mod convert;
mod failure;
mod media;
mod sign_in;
mod sponsored;
pub mod types;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use grammers_session::types::DcOption;
use grammers_tl_types as tl;
use grammers_tl_types::functions as f;
use grammers_tl_types::{Identifiable, RemoteCall};
use tokio::sync::{watch, Mutex as AsyncMutex, OnceCell};

use crate::bot::wipe;
use crate::connection::{Connection, Limits};
use crate::error::TgError;
use crate::login::{keep, wipe_bytes, Login, Wiped};
use crate::session::TgSession;
use crate::Env;

use crate::chats::Api;
use account::Listed;
pub use failure::{Failure, FailureKind};
use types::{ChatId, ChatKind, TgBot, TgUser};

/// Takes the whole stored session each time it changes. It is called inside the
/// request that changed it, so it must not block.
pub type Changes = Arc<dyn Fn(&[u8]) + Send + Sync>;

pub struct Config {
    pub env: Env,
    pub api_id: i32,
    pub api_hash: String,
    pub limits: Limits,
    /// Datacenter entries used instead of the built-in ones: for tests.
    pub dcs: Vec<DcOption>,
}

/// A connection with a session, and where its changes go.
struct Link {
    connection: Connection,
    /// Set once the session is complete: from then on changes are delivered.
    live: Arc<AtomicBool>,
    memory: Arc<Mutex<Vec<u8>>>,
}

pub struct Client {
    config: Config,
    changes: Changes,
    closed: watch::Sender<bool>,
    /// Counts `cancel_sign_in` calls.
    cancels: watch::Sender<u64>,
    /// The signed in connection.
    link: Mutex<Option<Arc<Link>>>,
    /// The connection a bot is signing in on.
    pending: Mutex<Option<Arc<Link>>>,
    /// A bot sign-in that was given up for a new one may still be signed in.
    left_open: AtomicBool,
    /// Held by the one call of an account sign-in that runs.
    signing: AsyncMutex<Option<Login>>,
    hashes: Mutex<HashMap<ChatId, i64>>,
    /// Held by the one call that asks for a missing hash.
    meeting: AsyncMutex<()>,
    /// Chats Telegram forbids on this platform, as seen on this connection.
    forbidden: Mutex<HashSet<ChatId>>,
    rules: OnceCell<convert::Rules>,
    /// Asked for when a sponsored message first names one of its colours.
    palette: OnceCell<sponsored::Palette>,
    /// What the newest chat listings have returned, by their number.
    listed: Mutex<BTreeMap<u64, Listed>>,
    /// The bots `find_bot` and `open_bot` have confirmed on this connection.
    bots: Mutex<HashMap<i64, TgBot>>,
    /// The account's own id, once known: its Saved Messages.
    me: Mutex<Option<i64>>,
}

impl Drop for Link {
    fn drop(&mut self) {
        wipe_bytes(&mut locked(&self.memory));
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        wipe(&mut self.config.api_hash);
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Client {
    pub fn new(config: Config, changes: Changes) -> Self {
        Self {
            config,
            changes,
            closed: watch::Sender::new(false),
            cancels: watch::Sender::new(0),
            link: Mutex::default(),
            pending: Mutex::default(),
            left_open: AtomicBool::default(),
            signing: AsyncMutex::default(),
            hashes: Mutex::default(),
            meeting: AsyncMutex::default(),
            forbidden: Mutex::default(),
            rules: OnceCell::new(),
            palette: OnceCell::new(),
            listed: Mutex::default(),
            bots: Mutex::default(),
            me: Mutex::default(),
        }
    }

    /// Takes the stored session; `None` signs nobody in yet. Nothing is sent: the
    /// first request connects.
    pub async fn open(&self, login: Option<&[u8]>) -> Result<(), Failure> {
        self.run(async {
            let Some(stored) = login else {
                return Ok(());
            };
            let gone = |_| Failure::of(FailureKind::LoginRequired);
            let link = self.link(Some(stored)).map_err(gone)?;
            link.live.store(true, Ordering::SeqCst);
            self.install(&self.link, link)
        })
        .await
    }

    /// Completes once every connection is closed and every session change is
    /// delivered. Calls that wait end as `closed`, and none connects again.
    pub async fn close(&self) {
        self.closed.send_replace(true);
        {
            // The sign-in call that ran has let go by now.
            let mut signing = self.signing.lock().await;
            if let Some(login) = signing.as_mut() {
                login.give_up().await;
            }
            *signing = None;
        }
        for slot in [&self.pending, &self.link] {
            let link = locked(slot).clone();
            if let Some(link) = link {
                link.connection.shutdown().await;
            }
        }
    }

    /// A new connection for the session `stored`; without one, for a bot that
    /// signs in.
    fn link(&self, stored: Option<&[u8]>) -> Result<Arc<Link>, crate::session::SessionError> {
        let kind = match stored {
            Some(stored) => TgSession::stored_kind(stored)?,
            None => crate::Kind::Bot,
        };
        let live = Arc::new(AtomicBool::new(false));
        let memory = Arc::new(Mutex::new(Vec::new()));
        let (on, kept, changes) = (
            Arc::clone(&live),
            Arc::clone(&memory),
            Arc::clone(&self.changes),
        );
        let save = Box::new(move |bytes: &[u8]| {
            if on.load(Ordering::SeqCst) {
                changes(bytes);
            } else {
                keep(&kept, bytes);
            }
            Ok(())
        });
        let session = TgSession::new_as(kind, self.config.env, stored, save)?;
        if stored.is_none() {
            session.preset(&self.config.dcs)?;
            keep(&memory, &Wiped(session.stored()?).0);
        }
        Ok(Arc::new(Link {
            connection: Connection::new(session, self.config.api_id, self.config.limits),
            live,
            memory,
        }))
    }

    /// Puts `link` where `close` will find it, unless that has begun.
    fn install(&self, slot: &Mutex<Option<Arc<Link>>>, link: Arc<Link>) -> Result<(), Failure> {
        let mut slot = locked(slot);
        if *self.closed.borrow() {
            return Err(Failure::of(FailureKind::Closed));
        }
        // A second connection with one key would end the session.
        if slot.is_some() {
            return Err(TgError::NotAllowed.into());
        }
        *slot = Some(link);
        Ok(())
    }

    fn signed_in(&self) -> Result<Arc<Link>, Failure> {
        locked(&self.link)
            .clone()
            .ok_or(Failure::of(FailureKind::LoginRequired))
    }

    async fn until_closed(&self) {
        let _ = self.closed.subscribe().wait_for(|closed| *closed).await;
    }

    /// One call: it ends at the deadline, and at once when the client closes.
    async fn run<T>(&self, work: impl Future<Output = Result<T, Failure>>) -> Result<T, Failure> {
        tokio::select! {
            biased;
            () = self.until_closed() => Err(Failure::of(FailureKind::Closed)),
            done = tokio::time::timeout(self.config.limits.total, work) => {
                done.unwrap_or(Err(Failure::of(FailureKind::Timeout)))
            }
        }
    }

    /// One request of the signed in session, to the home datacenter. A move of
    /// the account is followed once.
    async fn invoke<R>(&self, request: &R) -> Result<R::Return, TgError>
    where
        R: RemoteCall + Identifiable,
    {
        let link = locked(&self.link)
            .clone()
            .ok_or_else(|| TgError::LoginRequired(String::new()))?;
        match link.connection.invoke(None, request).await {
            Err(TgError::Migrate { dc }) => {
                link.connection.move_home(dc).await?;
                link.connection.invoke(None, request).await
            }
            answer => answer,
        }
    }

    pub async fn me(&self) -> Result<TgUser, Failure> {
        self.run(async {
            let request = f::users::GetUsers {
                id: vec![tl::enums::InputUser::UserSelf],
            };
            let user = match self.invoke(&request).await?.into_iter().next() {
                Some(tl::enums::User::User(user)) => user,
                _ => return Err(TgError::Protocol.into()),
            };
            *locked(&self.me) = Some(user.id);
            Ok(convert::user(user))
        })
        .await
        .map_err(Failure::shared)
    }

    pub async fn log_out(&self) -> Result<(), Failure> {
        self.run(async {
            match self.invoke(&f::auth::LogOut {}).await {
                // Signed out already.
                Ok(_) | Err(TgError::LoginRequired(_)) => Ok(()),
                Err(error) => Err(error.into()),
            }
        })
        .await
    }

    /// The access hashes kept from an earlier connection. That of a person opens
    /// their chat for reading, never for a message to them: see `bot_chat`.
    pub fn remember(&self, hashes: impl IntoIterator<Item = (ChatId, i64)>) {
        // Zero is no hash of a person, and would hide a good one.
        let kept = hashes
            .into_iter()
            .filter(|(chat, hash)| *hash != 0 || chat.kind != ChatKind::User);
        locked(&self.hashes).extend(kept);
    }

    fn hash(&self, chat: ChatId) -> Option<i64> {
        locked(&self.hashes).get(&chat).copied()
    }

    /// A channel as a bot names it: without a hash of its own, zero.
    fn channel(&self, chat: ChatId) -> Result<crate::bot::Channel, Failure> {
        if chat.kind != ChatKind::Channel {
            return Err(TgError::NotAllowed.into());
        }
        Ok(crate::bot::Channel {
            id: chat.id,
            access_hash: self.hash(chat).unwrap_or(0),
        })
    }
}

impl Api for Client {
    async fn call<R>(&self, request: &R) -> Result<R::Return, TgError>
    where
        R: RemoteCall + Identifiable + 'static,
    {
        self.invoke(request).await
    }
}
