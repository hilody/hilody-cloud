//! The connections of a session, one pool for each datacenter.
//!
//! Two connections with the same key make Telegram revoke the session, and the
//! library has no deadlines of its own. Each datacenter has its own key, so: one
//! pool for it at a time, the next one only after the last has closed every
//! socket, and a deadline around every request. The library connects one request
//! at a time inside a pool: apart, a silent datacenter holds up only itself.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::future::{poll_fn, Future};
use std::num::NonZeroUsize;
use std::pin::pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::Poll;
use std::time::Duration;

use grammers_mtproto::transport::{Error as TransportError, Full, Transport, UnpackedOffset};
use grammers_mtsender::{
    ConnectionParams, InvocationError, NoRetries, SenderPool, SenderPoolFatHandle,
};
use grammers_session::updates::UpdatesLike;
use grammers_session::Session;
use grammers_tl_types::{
    self as tl, functions, Deserializable, Identifiable, RemoteCall, Serializable,
};
use tokio::sync::{mpsc, Mutex as AsyncMutex, Notify};
use tokio::task::JoinHandle;
use tokio::time::{timeout, timeout_at, Instant};

use crate::error::TgError;
use crate::files::SessionLock;
use crate::methods::{is_allowed, is_sign_in, may_resend};
use crate::session::TgSession;
use crate::Kind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// One attempt, connecting included.
    pub request: Duration,
    /// Both attempts together: the player gives up at 15 s.
    pub total: Duration,
    /// How long a pool gets to stop before it is aborted.
    pub close: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            request: Duration::from_secs(10),
            total: Duration::from_secs(14),
            close: Duration::from_secs(2),
        }
    }
}

/// Before a request the server failed on is sent again.
const RESEND_PAUSE: Duration = Duration::from_secs(1);

/// How long before an attempt expires the connection is pinged: a pong tells a
/// server holding one request from a dead link, without making the attempt longer.
const PROBE: Duration = Duration::from_secs(1);

/// The server's own trouble, such as `INTERNAL` (500) or `Timeout` (-503): the
/// request itself was not refused.
fn is_server_fault(error: &InvocationError) -> bool {
    matches!(error, InvocationError::Rpc(rpc) if rpc.code < 0 || rpc.code >= 500)
}

/// Lives inside every socket of a pool and is dropped with it: it tells when
/// the last one is gone and keeps the session file locked until then.
#[derive(Clone)]
struct Alive {
    // Fields drop in this order: whoever waits for the last sender to go may
    // open the file again at once.
    _lock: Option<Arc<SessionLock>>,
    _open: mpsc::Sender<Infallible>,
}

struct Tracked {
    inner: Full,
    _alive: Alive,
}

impl Transport for Tracked {
    fn pack(&mut self, buffer: &mut grammers_mtproto::DequeBuffer<u8>) {
        self.inner.pack(buffer);
    }

    fn unpack(&mut self, buffer: &mut [u8]) -> Result<UnpackedOffset, TransportError> {
        self.inner.unpack(buffer)
    }
}

/// What every pool is built with.
///
/// Every field is spelled out: `ConnectionParams::default()` runs `lsb_release`
/// and `getconf`, and until a child execs it holds a copy of every socket, so a
/// socket closed meanwhile stays connected.
pub fn connection_params() -> ConnectionParams {
    ConnectionParams {
        device_model: "Hilody".into(),
        system_version: std::env::consts::OS.into(),
        app_version: env!("CARGO_PKG_VERSION").into(),
        system_lang_code: "en".into(),
        lang_code: "en".into(),
        use_ipv6: false,
        // The default sleeps through rate limits; the caller must see them.
        retry_policy: Box::new(NoRetries),
        updates_channel_capacity: NonZeroUsize::MIN,
        transport: Box::new(|| Box::new(Full::new())),
        __non_exhaustive: (),
    }
}

/// The bytes that go out for `request`.
pub fn request_body<R: RemoteCall + Identifiable>(request: &R) -> Vec<u8> {
    let mut body = Vec::new();
    if !is_sign_in(R::CONSTRUCTOR_ID) {
        // Or the server pushes private chats to us.
        let wrapper = functions::InvokeWithoutUpdates::<R>::CONSTRUCTOR_ID;
        body.extend(wrapper.to_le_bytes());
    }
    body.extend(request.to_bytes());
    body
}

struct Pool {
    id: u64,
    handle: SenderPoolFatHandle,
    runner: JoinHandle<()>,
    closed: mpsc::Receiver<Infallible>,
}

impl Pool {
    fn start(
        id: u64,
        session: &Arc<TgSession>,
        api_id: i32,
        counter: Option<&Arc<Pushed>>,
        login: Option<Arc<LoginToken>>,
    ) -> Self {
        let (open, closed) = mpsc::channel(1);
        let alive = Alive {
            _open: open,
            _lock: session.lock(),
        };
        let mut params = connection_params();
        params.transport = Box::new(move || {
            Box::new(Tracked {
                inner: Full::new(),
                _alive: alive.clone(),
            })
        });
        if counter.is_some() || login.is_some() {
            params.updates_channel_capacity = NonZeroUsize::MIN.saturating_add(1023);
        }
        let pool = SenderPool::with_configuration(Arc::clone(session), api_id, params);
        // Updates are dropped unless counted: nothing here asks for them.
        if let Some(login) = login {
            tokio::spawn(watch(pool.updates, login));
        } else if let Some(counter) = counter {
            tokio::spawn(count(pool.updates, Arc::clone(counter)));
        }
        Self {
            id,
            handle: pool.handle,
            runner: tokio::spawn(pool.runner.run()),
            closed,
        }
    }

    /// Returns once the runner has ended and every socket is closed.
    async fn close(mut self, grace: Duration) {
        self.handle.quit();
        // A runner busy connecting does not read `quit`.
        if timeout(grace, &mut self.runner).await.is_err() {
            self.runner.abort();
            // Cancelled or panicked, it has ended either way.
            let _ = (&mut self.runner).await;
        }
        // Aborted sender tasks drop their sockets a moment later.
        let _ = self.closed.recv().await;
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        self.runner.abort();
    }
}

/// What the home connections did unasked.
#[derive(Default)]
pub struct Pushed {
    pub updates: AtomicU64,
    /// The server or the network cut a connection: the count missed what came
    /// after.
    pub cut: AtomicBool,
}

/// Counts what the server sent unasked, without looking into it.
async fn count(mut updates: mpsc::Receiver<UpdatesLike>, pushed: Arc<Pushed>) {
    while let Some(update) = updates.recv().await {
        if matches!(update, UpdatesLike::ConnectionClosed) {
            pushed.cut.store(true, Ordering::SeqCst);
        } else {
            pushed.updates.fetch_add(1, Ordering::SeqCst);
        }
    }
}

/// Set while a QR login waits to be scanned.
#[derive(Default)]
struct LoginToken {
    wanted: AtomicBool,
    signal: Arc<Notify>,
}

/// Says that the QR code was scanned. Every other update is dropped unread.
async fn watch(mut updates: mpsc::Receiver<UpdatesLike>, login: Arc<LoginToken>) {
    while let Some(update) = updates.recv().await {
        let UpdatesLike::Updates(updates) = update else {
            continue;
        };
        let scan = |update: &tl::enums::Update| matches!(update, tl::enums::Update::LoginToken);
        let scanned = match &updates {
            tl::enums::Updates::UpdateShort(short) => scan(&short.update),
            tl::enums::Updates::Updates(many) => many.updates.iter().any(scan),
            tl::enums::Updates::Combined(many) => many.updates.iter().any(scan),
            _ => false,
        };
        if scanned && login.wanted.load(Ordering::SeqCst) {
            login.signal.notify_one();
        }
    }
}

/// The pool of one datacenter. Held while that pool closes, so no other can
/// start for it meanwhile.
type Slot = Arc<AsyncMutex<Option<Pool>>>;

pub struct Connection {
    session: Arc<TgSession>,
    api_id: i32,
    limits: Limits,
    slots: Mutex<BTreeMap<i32, Slot>>,
    /// Pools ever opened: tells one apart from the next.
    opened: AtomicU64,
    /// Counts `close` calls: a request never reopens what was closed under it.
    closes: AtomicU64,
    /// Set for good by `shutdown`.
    dead: AtomicBool,
    /// Set to count the updates of the pools, a probe's measurement.
    counter: Option<Arc<Pushed>>,
    login: Arc<LoginToken>,
}

impl Connection {
    /// Takes the session: nothing else may connect with its keys.
    pub fn new(session: TgSession, api_id: i32, limits: Limits) -> Self {
        Self {
            session: Arc::new(session),
            api_id,
            limits,
            slots: Mutex::default(),
            opened: AtomicU64::new(0),
            closes: AtomicU64::new(0),
            dead: AtomicBool::new(false),
            counter: None,
            login: Arc::default(),
        }
    }

    /// Watches for the scan of a QR code, on pools opened from now on; `false`
    /// stops. The signal fires once per scan.
    pub(crate) fn watch_login_token(&self, wanted: bool) -> Arc<Notify> {
        self.login.wanted.store(wanted, Ordering::SeqCst);
        Arc::clone(&self.login.signal)
    }

    /// Keeps the slot of `dc` busy, so that `close` cannot finish.
    #[cfg(test)]
    pub(crate) async fn hold(&self, dc: i32) -> impl Drop {
        self.slot(dc).lock_owned().await
    }

    /// The server said the account lives in `dc`.
    pub(crate) async fn move_home(&self, dc: i32) -> Result<(), TgError> {
        self.session
            .set_home_dc_id(dc)
            .await
            .map_err(|_| TgError::SessionStore)
    }

    pub fn kind(&self) -> Kind {
        self.session.kind()
    }

    /// The datacenter of the account, where requests go unless told otherwise.
    pub fn home_dc(&self) -> Result<i32, TgError> {
        self.session.home_dc_id().map_err(|_| TgError::SessionStore)
    }

    /// Counts the updates the server pushes to connections opened from now on.
    pub fn count_updates(&mut self) -> Arc<Pushed> {
        Arc::clone(self.counter.get_or_insert_with(Arc::default))
    }

    /// Sends one request to `dc` (`None`: the home datacenter). One that may be
    /// sent twice is, once, after a cut or a fault of the server.
    pub async fn invoke<R>(&self, dc: Option<i32>, request: &R) -> Result<R::Return, TgError>
    where
        R: RemoteCall + Identifiable,
    {
        if !is_allowed(self.session.env(), self.session.kind(), R::CONSTRUCTOR_ID) {
            return Err(TgError::NotAllowed);
        }
        let body = request_body(request);

        let home = self
            .session
            .home_dc_id()
            .map_err(|_| TgError::SessionStore)?;
        let dc = dc.unwrap_or(home);
        let resend = may_resend(R::CONSTRUCTOR_ID);
        let closes = self.closes.load(Ordering::SeqCst);
        let deadline = Instant::now() + self.limits.total;
        let mut timed_out = false;
        let mut rebuilt = false;
        let mut resent = false;
        loop {
            let Ok(acquired) = timeout_at(deadline, self.acquire(dc, closes)).await else {
                return Err(TgError::Timeout);
            };
            let (pool, handle) = acquired?;
            let started = Instant::now();
            let attempt = deadline.min(started + self.limits.request);
            let mut call = pin!(handle.raw_invoke_in_dc(dc, body.clone()));
            let mut alive = false;
            let answer = match timeout_at(attempt - PROBE, &mut call).await {
                Ok(answer) => Ok(answer),
                Err(_) => {
                    let ping = functions::Ping { ping_id: 0 }.to_bytes();
                    let pong = timeout_at(attempt, handle.raw_invoke_in_dc(dc, ping)).await;
                    alive = matches!(pong, Ok(Ok(_)));
                    // An answer that came meanwhile is kept by the call.
                    timeout_at(attempt, &mut call).await
                }
            };
            match answer {
                Ok(Ok(answer)) => {
                    return R::Return::from_bytes(&answer).map_err(|_| TgError::Protocol)
                }
                Ok(Err(error)) => {
                    let dropped = matches!(error, InvocationError::Dropped(_));
                    // Another request gave the pool up under this one: go again.
                    if dropped
                        && resend
                        && Instant::now() < deadline
                        && matches!(
                            timeout_at(deadline, self.is_current(dc, pool)).await,
                            Ok(false)
                        )
                    {
                        continue;
                    }
                    // The runner of this pool died, a panic in the library: its
                    // connection is broken. The next pool waits for this one.
                    if dropped && resend && !rebuilt && Instant::now() < deadline {
                        rebuilt = true;
                        if timeout_at(deadline, self.discard(dc, pool)).await == Ok(true) {
                            continue;
                        }
                    }
                    let again = resend && !resent;
                    // Only with time for a second answer as slow as this one: the
                    // deadline would hide what the server said.
                    let room = RESEND_PAUSE + started.elapsed() * 2;
                    if again && is_server_fault(&error) && Instant::now() + room < deadline {
                        resent = true;
                        tokio::time::sleep(RESEND_PAUSE).await;
                        continue;
                    }
                    let cut = matches!(error, InvocationError::Io(_));
                    let error = TgError::from_invocation(error, dc == home);
                    // After a network error the pool may still hold the dead
                    // connection, and the next request would be lost in it.
                    if matches!(
                        error,
                        TgError::LoginRequired(_) | TgError::Network | TgError::Transport { .. }
                    ) {
                        let discarded = timeout_at(deadline, self.discard(dc, pool)).await;
                        // The login is gone for every datacenter.
                        if matches!(error, TgError::LoginRequired(_)) && discarded == Ok(true) {
                            self.shut(Some(dc)).await;
                        }
                        if cut && again && discarded.is_ok() {
                            resent = true;
                            continue;
                        }
                    }
                    return Err(error);
                }
                // The link works: the pool stays, and asking again would not help.
                Err(_) if alive => return Err(TgError::Unanswered),
                Err(_) => {
                    // The pool finishes closing on its own; its lock keeps the
                    // next one waiting. Past the deadline, someone else is
                    // closing it already.
                    let _ = timeout_at(deadline, self.discard(dc, pool)).await;
                    if !resend || timed_out || Instant::now() >= deadline {
                        return Err(TgError::Timeout);
                    }
                    timed_out = true;
                }
            }
        }
    }

    /// Closes every connection and waits until they are gone. Later requests
    /// open new ones. Safe to call again.
    pub async fn close(&self) {
        self.closes.fetch_add(1, Ordering::SeqCst);
        for closing in self.shut(None).await {
            // It only fails if the runtime is going away, which closes the
            // sockets too.
            let _ = closing.await;
        }
    }

    /// [`close`](Self::close) for good: no later request connects again.
    pub async fn shutdown(&self) {
        self.dead.store(true, Ordering::SeqCst);
        self.close().await;
    }

    /// Starts closing the pool of every datacenter but `spare`. The tasks finish
    /// even if the caller is dropped.
    async fn shut(&self, spare: Option<i32>) -> Vec<JoinHandle<()>> {
        let slots: Vec<Slot> = self
            .slots()
            .iter()
            .filter(|(&dc, _)| Some(dc) != spare)
            .map(|(_, slot)| Arc::clone(slot))
            .collect();
        let mut closing = Vec::new();
        for slot in slots {
            let mut lock = Box::pin(slot.lock_owned());
            // Polled once here, so that it queues ahead of requests made after
            // this call; the task below only waits it out.
            let early = poll_fn(|cx| Poll::Ready(lock.as_mut().poll(cx))).await;
            let grace = self.limits.close;
            closing.push(tokio::spawn(async move {
                let mut pool = match early {
                    Poll::Ready(pool) => pool,
                    Poll::Pending => lock.await,
                };
                if let Some(pool) = pool.take() {
                    pool.close(grace).await;
                }
            }));
        }
        closing
    }

    fn slots(&self) -> MutexGuard<'_, BTreeMap<i32, Slot>> {
        self.slots.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn slot(&self, dc: i32) -> Slot {
        Arc::clone(self.slots().entry(dc).or_default())
    }

    async fn acquire(&self, dc: i32, closes: u64) -> Result<(u64, SenderPoolFatHandle), TgError> {
        let slot = self.slot(dc);
        let mut slot = slot.lock().await;
        if self.dead.load(Ordering::SeqCst) || self.closes.load(Ordering::SeqCst) != closes {
            return Err(TgError::Closed);
        }
        // A runner that ended by itself panicked: clear it before the next one.
        if slot.as_ref().is_some_and(|pool| pool.runner.is_finished()) {
            // It stays in place until its sockets are gone, so a caller that
            // gives up here leaves no room for a second pool.
            if let Some(pool) = slot.as_mut() {
                let _ = pool.closed.recv().await;
            }
            *slot = None;
        }
        let pool = match &mut *slot {
            Some(pool) => pool,
            empty => {
                let home = self.home_dc()? == dc;
                empty.insert(Pool::start(
                    self.opened.fetch_add(1, Ordering::SeqCst) + 1,
                    &self.session,
                    self.api_id,
                    self.counter.as_ref().filter(|_| home),
                    (home && self.login.wanted.load(Ordering::SeqCst))
                        .then(|| Arc::clone(&self.login)),
                ))
            }
        };
        Ok((pool.id, pool.handle.clone()))
    }

    async fn is_current(&self, dc: i32, id: u64) -> bool {
        let slot = self.slot(dc);
        let slot = slot.lock().await;
        slot.as_ref().is_some_and(|pool| pool.id == id)
    }

    /// Starts closing pool `id` of `dc`; `false` if someone already did.
    async fn discard(&self, dc: i32, id: u64) -> bool {
        let mut slot = self.slot(dc).lock_owned().await;
        let Some(pool) = slot.take_if(|pool| pool.id == id) else {
            return false;
        };
        let grace = self.limits.close;
        tokio::spawn(async move {
            pool.close(grace).await;
            drop(slot);
        });
        true
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::Env;
    use std::sync::Weak;
    use std::task::{Context, Wake};

    fn connection() -> Connection {
        let session = TgSession::new(Env::Test, None, Box::new(|_| Ok(()))).unwrap();
        Connection::new(session, 1, Limits::default())
    }

    /// A pool whose runner has ended while a socket is still open.
    async fn dead_pool(connection: &Connection) -> mpsc::Sender<Infallible> {
        let (socket, closed) = mpsc::channel(1);
        let mut pool = Pool::start(1, &connection.session, 1, None, None);
        pool.runner.abort();
        pool.closed = closed;
        while !pool.runner.is_finished() {
            tokio::task::yield_now().await;
        }
        connection.opened.store(1, Ordering::SeqCst);
        *connection.slot(2).lock().await = Some(pool);
        socket
    }

    async fn briefly<T>(future: impl std::future::Future<Output = T>) -> Option<T> {
        timeout(Duration::from_millis(50), future).await.ok()
    }

    #[tokio::test]
    async fn a_given_up_close_still_closes() {
        let connection = connection();
        connection.acquire(1, 0).await.unwrap();
        connection.acquire(2, 0).await.unwrap();
        let slot = connection.slot(1);
        let busy = slot.lock().await;
        assert!(briefly(connection.close()).await.is_none());
        drop(busy);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(connection.slot(1).lock().await.is_none());
        assert!(connection.slot(2).lock().await.is_none());
    }

    #[tokio::test]
    async fn close_waits_for_the_last_socket() {
        let connection = connection();
        let (socket, closed) = mpsc::channel(1);
        let mut pool = Pool::start(1, &connection.session, 1, None, None);
        pool.closed = closed;
        *connection.slot(2).lock().await = Some(pool);
        let closing = connection.close();
        tokio::pin!(closing);
        assert!(briefly(&mut closing).await.is_none(), "a socket is open");
        drop(socket);
        assert!(briefly(&mut closing).await.is_some());
    }

    #[tokio::test]
    async fn only_the_home_pool_is_counted() {
        let mut connection = connection();
        let pushed = connection.count_updates();
        let idle = Arc::strong_count(&pushed);
        connection.acquire(1, 0).await.unwrap();
        assert_eq!(Arc::strong_count(&pushed), idle);
        connection.acquire(2, 0).await.unwrap();
        assert_eq!(Arc::strong_count(&pushed), idle + 1);
    }

    #[test]
    fn the_file_is_unlocked_before_the_last_socket_is_reported_gone() {
        struct Woken(Weak<SessionLock>, Mutex<Option<usize>>);
        impl Wake for Woken {
            fn wake(self: Arc<Self>) {
                *self.1.lock().unwrap() = Some(self.0.strong_count());
            }
        }
        // A folder of its own: the shared one is open to everyone, and the lock refuses that.
        let dir = std::env::temp_dir().join(format!("telegram-core-lock-{}", std::process::id()));
        std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
            .create(&dir)
            .unwrap();
        let lock = Arc::new(SessionLock::acquire(&dir.join("session.json")).unwrap());
        let woken = Arc::new(Woken(Arc::downgrade(&lock), Mutex::default()));
        let (open, mut closed) = mpsc::channel(1);
        let alive = Alive {
            _open: open,
            _lock: Some(lock),
        };
        let waker = woken.clone().into();
        assert!(closed
            .poll_recv(&mut Context::from_waker(&waker))
            .is_pending());
        drop(alive);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            *woken.1.lock().unwrap(),
            Some(0),
            "locks still held at wake"
        );
    }

    #[tokio::test]
    async fn a_closed_socket_is_told_apart_from_pushed_updates() {
        let (send, receive) = mpsc::channel(4);
        send.send(UpdatesLike::MalformedUpdates).await.unwrap();
        send.send(UpdatesLike::ConnectionClosed).await.unwrap();
        send.send(UpdatesLike::MalformedUpdates).await.unwrap();
        drop(send);
        let pushed = Arc::new(Pushed::default());
        count(receive, Arc::clone(&pushed)).await;
        assert_eq!(pushed.updates.load(Ordering::SeqCst), 2);
        assert!(pushed.cut.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn only_a_scanned_code_is_signalled_and_only_while_wanted() {
        let short =
            |update| UpdatesLike::Updates(tl::types::UpdateShort { update, date: 0 }.into());
        let login = Arc::new(LoginToken::default());
        for (wanted, update, signalled) in [
            (true, tl::enums::Update::LoginToken, true),
            (true, tl::enums::Update::PtsChanged, false),
            (false, tl::enums::Update::LoginToken, false),
        ] {
            login.wanted.store(wanted, Ordering::SeqCst);
            let (send, receive) = mpsc::channel(1);
            send.send(short(update)).await.unwrap();
            drop(send);
            watch(receive, Arc::clone(&login)).await;
            assert_eq!(briefly(login.signal.notified()).await.is_some(), signalled);
        }
        login.wanted.store(true, Ordering::SeqCst);
        let many = || vec![tl::enums::Update::LoginToken];
        let (users, chats, date) = (Vec::new(), Vec::new(), 0);
        let plain = tl::types::Updates {
            updates: many(),
            users,
            chats,
            date,
            seq: 0,
        };
        let combined = tl::types::UpdatesCombined {
            updates: many(),
            users: Vec::new(),
            chats: Vec::new(),
            date,
            seq_start: 0,
            seq: 0,
        };
        for updates in [plain.into(), combined.into()] {
            let (send, receive) = mpsc::channel(1);
            send.send(UpdatesLike::Updates(updates)).await.unwrap();
            drop(send);
            watch(receive, Arc::clone(&login)).await;
            assert!(briefly(login.signal.notified()).await.is_some());
        }
    }

    #[tokio::test]
    async fn a_given_up_wait_keeps_the_dead_pool_in_the_way() {
        let connection = connection();
        let socket = dead_pool(&connection).await;
        assert!(briefly(connection.acquire(2, 0)).await.is_none());
        assert!(
            briefly(connection.acquire(2, 0)).await.is_none(),
            "a second pool"
        );
        drop(socket);
        assert_eq!(connection.acquire(2, 0).await.unwrap().0, 2);
    }
}
