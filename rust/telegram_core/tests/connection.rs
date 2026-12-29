//! The real library against a relay on 127.0.0.1 that takes connections and
//! never answers. A key is preset, so connecting needs no handshake.
#![allow(clippy::unwrap_used)]

use std::io::{ErrorKind, Read};
use std::net::{SocketAddr, SocketAddrV4, TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use grammers_mtsender::{InvocationError, RetryContext, RpcError};
use grammers_session::Session;
use grammers_tl_types as tl;
use grammers_tl_types::{functions, Identifiable, Serializable};
use telegram_core::bot::{is_bot_token, sign_in};
use telegram_core::connection::{connection_params, Connection, Limits};
use telegram_core::error::TgError;
use telegram_core::files::FileError;
use telegram_core::session::{SessionError, TgSession};
use telegram_core::{Env, Kind};

mod common;
use common::server::{serve, serve_counted, Act};
use common::TempDir;

struct Seen {
    listener: TcpListener,
    open: Vec<TcpStream>,
    total: usize,
    most_at_once: usize,
    bytes: usize,
}

impl Seen {
    /// Takes every pending connection, so a count asked for now is complete.
    /// The kernel has a close on loopback queued before a later connect returns,
    /// so sweeping after each accept cannot count a closed socket as open.
    fn poll(&mut self) {
        while let Ok((stream, _)) = self.listener.accept() {
            stream.set_nonblocking(true).unwrap();
            self.sweep();
            self.open.push(stream);
            self.total += 1;
            self.most_at_once = self.most_at_once.max(self.open.len());
        }
        self.sweep();
    }

    /// Reads what arrived and forgets the sockets the client has closed.
    fn sweep(&mut self) {
        let mut bytes = 0;
        self.open.retain_mut(|stream| {
            let mut buffer = [0; 1024];
            loop {
                match stream.read(&mut buffer) {
                    Ok(0) => return false,
                    Ok(read) => bytes += read,
                    Err(error) => return error.kind() == ErrorKind::WouldBlock,
                }
            }
        });
        self.bytes += bytes;
    }
}

struct Relay {
    address: SocketAddrV4,
    seen: Arc<Mutex<Seen>>,
}

impl Relay {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let SocketAddr::V4(address) = listener.local_addr().unwrap() else {
            unreachable!("bound to IPv4")
        };
        let seen = Arc::new(Mutex::new(Seen {
            listener,
            open: Vec::new(),
            total: 0,
            most_at_once: 0,
            bytes: 0,
        }));
        // Watches between the questions too, or two sockets could go unseen.
        let weak = Arc::downgrade(&seen);
        std::thread::spawn(move || {
            while let Some(seen) = weak.upgrade() {
                seen.lock().unwrap().poll();
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        Self { address, seen }
    }

    fn seen(&self) -> std::sync::MutexGuard<'_, Seen> {
        let mut seen = self.seen.lock().unwrap();
        seen.poll();
        seen
    }

    fn total(&self) -> usize {
        self.seen().total
    }

    fn most_at_once(&self) -> usize {
        self.seen().most_at_once
    }

    fn open(&self) -> usize {
        self.seen().open.len()
    }

    /// Waits for a pool that is still closing in the background: the wait would
    /// otherwise come out of the next request's time.
    async fn settle(&self) {
        while self.open() > 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// Cuts every connection once something has been sent over one.
    async fn cut_after_bytes(&self) {
        loop {
            {
                let mut seen = self.seen();
                if seen.bytes > 0 {
                    seen.open.clear();
                    return;
                }
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
}

const QUICK: Limits = Limits {
    request: Duration::from_millis(1200),
    total: Duration::from_millis(2400),
    close: Duration::from_millis(400),
};

/// Points datacenter `id` of `session` at the relay, with a key already there.
async fn route(session: &TgSession, id: i32, relay: &Relay) {
    let mut dc = session.dc_option(id).unwrap().unwrap();
    dc.ipv4 = relay.address;
    dc.auth_key = Some([id as u8; 256]);
    session.set_dc_option(&dc).await.unwrap();
}

async fn session_on(relay: &Relay) -> TgSession {
    let session = TgSession::new(Env::Test, None, Box::new(|_| Ok(()))).unwrap();
    route(&session, 2, relay).await;
    session
}

/// Points datacenter `id` at a stand-in server for the same key.
async fn alive(session: &TgSession, id: i32, then: fn() -> Act) {
    let address = serve([id as u8; 256], move |_, _| then());
    let mut dc = session.dc_option(id).unwrap().unwrap();
    dc.ipv4 = address;
    dc.auth_key = Some([id as u8; 256]);
    session.set_dc_option(&dc).await.unwrap();
}

fn state() -> Act {
    let state: tl::enums::updates::State = tl::types::updates::State {
        pts: 1,
        qts: 0,
        date: 0,
        seq: 0,
        unread_count: 0,
    }
    .into();
    Act::Answer(state.to_bytes())
}

async fn ask_state(connection: &Connection) -> Result<(), TgError> {
    let request = functions::updates::GetState {};
    connection.invoke(None, &request).await.map(drop)
}

async fn config(connection: &Connection, dc: Option<i32>) -> Result<(), TgError> {
    let request = functions::help::GetConfig {};
    let answer = tokio::time::timeout(Duration::from_secs(8), connection.invoke(dc, &request));
    answer.await.expect("the request had no deadline").map(drop)
}

#[test]
fn the_limits_are_the_agreed_ones() {
    let limits = Limits::default();
    assert_eq!(limits.request, Duration::from_secs(10));
    assert_eq!(limits.total, Duration::from_secs(14));
    assert_eq!(limits.close, Duration::from_secs(2));
}

#[test]
fn a_rate_limit_is_returned_not_slept_through() {
    let params = connection_params();
    let context = RetryContext {
        fail_count: std::num::NonZeroU32::MIN,
        slept_so_far: Duration::ZERO,
        error: InvocationError::Rpc(RpcError {
            code: 420,
            name: "FLOOD_WAIT".into(),
            value: Some(3),
            caused_by: None,
        }),
    };
    assert!(params.retry_policy.should_retry(&context).is_break());
    assert_eq!(params.device_model, "Hilody");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_silent_server_costs_one_rebuild_and_never_two_sockets() {
    let relay = Relay::start();
    let connection = Connection::new(session_on(&relay).await, 1, QUICK);
    let started = Instant::now();
    assert_eq!(config(&connection, None).await, Err(TgError::Timeout));
    let took = started.elapsed();
    assert!(
        took >= QUICK.total && took < QUICK.total + Duration::from_secs(1),
        "{took:?}"
    );
    assert_eq!(relay.total(), 2);

    // The next request connects again, after the second pool is fully gone.
    relay.settle().await;
    assert_eq!(config(&connection, None).await, Err(TgError::Timeout));
    assert_eq!(relay.total(), 4);
    assert_eq!(relay.most_at_once(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn closing_waits_so_a_reopen_is_alone() {
    let relay = Relay::start();
    let connection = Arc::new(Connection::new(session_on(&relay).await, 1, QUICK));
    let waiting = Arc::clone(&connection);
    let first = tokio::spawn(async move { config(&waiting, None).await });
    while relay.total() == 0 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let ((), second) = tokio::join!(connection.close(), config(&connection, None));
    assert_eq!(second, Err(TgError::Timeout));
    assert_eq!(first.await.unwrap(), Err(TgError::Closed));
    assert_eq!(relay.most_at_once(), 1);

    connection.close().await;
    connection.close().await;
    assert_eq!(relay.open(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cut_request_goes_again_on_a_socket_of_its_own() {
    let relay = Relay::start();
    let connection = Connection::new(session_on(&relay).await, 1, QUICK);
    let cut = async {
        relay.cut_after_bytes().await;
        let started = Instant::now();
        until(|| relay.total() == 2).await;
        started.elapsed()
    };
    let (answer, took) = tokio::join!(config(&connection, None), cut);
    assert!(took < QUICK.request, "{took:?}");
    assert_eq!(answer, Err(TgError::Timeout));
    assert_eq!(relay.most_at_once(), 1);
}

async fn state_of(connection: &Connection, dc: i32) -> Result<(), TgError> {
    let request = functions::updates::GetState {};
    connection.invoke(Some(dc), &request).await.map(drop)
}

/// A bot session: home answers through `alive`, datacenter 1 through `media`.
async fn beside(media: &Relay, then: fn() -> Act) -> TgSession {
    let session = TgSession::new_as(Kind::Bot, Env::Test, None, Box::new(|_| Ok(()))).unwrap();
    alive(&session, 2, then).await;
    route(&session, 1, media).await;
    session
}

async fn until(what: impl Fn() -> bool) {
    let started = Instant::now();
    while !what() {
        assert!(started.elapsed() < Duration::from_secs(5), "never happened");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_silent_media_datacenter_holds_up_nothing_at_home() {
    let media = Relay::start();
    let connection = Arc::new(Connection::new(beside(&media, state).await, 1, QUICK));
    let waiting = Arc::clone(&connection);
    let away = tokio::spawn(async move { config(&waiting, Some(1)).await });
    until(|| media.total() == 1).await;
    let started = Instant::now();
    assert_eq!(ask_state(&connection).await, Ok(()));
    assert!(started.elapsed() < Duration::from_secs(1));
    assert!(!away.is_finished());

    // It costs only its own request: the next one is sent all the same.
    assert_eq!(away.await.unwrap(), Err(TgError::Timeout));
    assert_eq!(media.total(), 2);
    media.settle().await;
    assert_eq!(config(&connection, Some(1)).await, Err(TgError::Timeout));
    assert_eq!(media.total(), 4);
    assert_eq!(media.most_at_once(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_that_holds_a_request_but_answers_pings_keeps_its_pool() {
    let session = TgSession::new(Env::Test, None, Box::new(|_| Ok(()))).unwrap();
    let (address, connections) = serve_counted([1; 256], |_, _| Act::Silent);
    let mut dc = session.dc_option(1).unwrap().unwrap();
    dc.ipv4 = address;
    dc.auth_key = Some([1; 256]);
    session.set_dc_option(&dc).await.unwrap();
    let connection = Connection::new(session, 1, QUICK);
    for _ in 0..2 {
        let started = Instant::now();
        assert_eq!(config(&connection, Some(1)).await, Err(TgError::Unanswered));
        assert!(started.elapsed() < QUICK.total);
        assert_eq!(connections.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_silent_home_that_comes_back_leaves_the_others_alone() {
    let silent = Arc::new(AtomicBool::new(true));
    let session = TgSession::new_as(Kind::Bot, Env::Test, None, Box::new(|_| Ok(()))).unwrap();
    let told = Arc::clone(&silent);
    let address = serve([2; 256], move |_, _| {
        if told.load(Ordering::SeqCst) {
            Act::Mute
        } else {
            state()
        }
    });
    let mut dc = session.dc_option(2).unwrap().unwrap();
    dc.ipv4 = address;
    dc.auth_key = Some([2; 256]);
    session.set_dc_option(&dc).await.unwrap();
    // Answers a sign-out slowly: sent once, so a pool dropped under it shows.
    let address = serve([1; 256], |method, _| {
        if method != functions::auth::LogOut::CONSTRUCTOR_ID {
            return state();
        }
        std::thread::sleep(Duration::from_millis(900));
        let out: tl::enums::auth::LoggedOut = tl::types::auth::LoggedOut {
            future_auth_token: None,
        }
        .into();
        Act::Answer(out.to_bytes())
    });
    let mut dc = session.dc_option(1).unwrap().unwrap();
    dc.ipv4 = address;
    dc.auth_key = Some([1; 256]);
    session.set_dc_option(&dc).await.unwrap();
    let connection = Connection::new(session, 1, QUICK);

    let across = async {
        // In flight while home gives up its first pool.
        tokio::time::sleep(Duration::from_millis(600)).await;
        let request = functions::auth::LogOut {};
        connection.invoke(Some(1), &request).await.map(drop)
    };
    let (home, out) = tokio::join!(ask_state(&connection), across);
    assert_eq!(home, Err(TgError::Timeout));
    assert_eq!(out, Ok(()));
    silent.store(false, Ordering::SeqCst);
    assert_eq!(ask_state(&connection).await, Ok(()));
    assert_eq!(state_of(&connection, 1).await, Ok(()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pool_that_is_slow_to_close_blocks_no_other() {
    let home = Relay::start();
    let session = TgSession::new_as(Kind::Bot, Env::Test, None, Box::new(|_| Ok(()))).unwrap();
    route(&session, 2, &home).await;
    alive(&session, 1, state).await;
    let limits = Limits {
        request: Duration::from_millis(500),
        total: Duration::from_millis(2000),
        close: Duration::from_millis(1500),
    };
    let connection = Connection::new(session, 1, limits);
    let away = async {
        // Home gave up its first attempt and is closing that pool.
        tokio::time::sleep(Duration::from_millis(700)).await;
        let started = Instant::now();
        assert_eq!(state_of(&connection, 1).await, Ok(()));
        started.elapsed()
    };
    let (_, took) = tokio::join!(config(&connection, None), away);
    assert!(took < Duration::from_millis(500), "{took:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_datacenter_has_one_socket_through_closes_and_give_ups() {
    let home = Relay::start();
    let media = Relay::start();
    let session = session_on(&home).await;
    route(&session, 1, &media).await;
    let connection = Connection::new(session, 1, QUICK);
    let both = || async { tokio::join!(config(&connection, None), config(&connection, Some(1))) };
    let closed_under = async {
        until(|| home.total() == 1 && media.total() == 1).await;
        tokio::join!(connection.close(), both()).1
    };
    let (first, second) = tokio::join!(both(), closed_under);
    assert_eq!(first, (Err(TgError::Closed), Err(TgError::Closed)));
    assert_eq!(second, (Err(TgError::Timeout), Err(TgError::Timeout)));

    // Given up while connecting, then asked again.
    for _ in 0..3 {
        let _ = tokio::time::timeout(Duration::from_millis(100), both()).await;
    }
    connection.close().await;
    assert_eq!((home.open(), media.open()), (0, 0));
    assert_eq!((home.most_at_once(), media.most_at_once()), (1, 1));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lost_import_is_sent_only_once() {
    let media = Relay::start();
    let session = TgSession::new(Env::Test, None, Box::new(|_| Ok(()))).unwrap();
    alive(&session, 2, state).await;
    route(&session, 1, &media).await;
    let connection = Connection::new(session, 1, QUICK);
    let request = functions::auth::ImportAuthorization {
        id: 1,
        bytes: Vec::new(),
    };
    let answer = connection.invoke(Some(1), &request).await;
    assert_eq!(answer.map(drop), Err(TgError::Timeout));
    assert_eq!(media.total(), 1);
}

/// `rpc_error` with code 401.
fn refused() -> Act {
    let mut answer = 0x2144_ca19_u32.to_le_bytes().to_vec();
    answer.extend(401_i32.to_le_bytes());
    answer.extend("AUTH_KEY_UNREGISTERED".to_owned().to_bytes());
    Act::Answer(answer)
}

/// What a waiting request to datacenter 1 does when home fails with `then`.
async fn home_fails(then: fn() -> Act, expected: TgError, sockets: usize) {
    let media = Relay::start();
    let connection = Arc::new(Connection::new(beside(&media, then).await, 1, QUICK));
    let waiting = Arc::clone(&connection);
    let away = tokio::spawn(async move { config(&waiting, Some(1)).await });
    until(|| media.total() == 1).await;
    assert_eq!(ask_state(&connection).await, Err(expected));
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(media.total(), sockets);
    assert_eq!(media.most_at_once(), 1);
    away.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_login_refused_at_home_drops_every_pool() {
    let expected = TgError::LoginRequired("AUTH_KEY_UNREGISTERED".into());
    // Dropped under it, the waiting read connects again.
    home_fails(refused, expected, 2).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_network_error_at_home_drops_only_the_home_pool() {
    home_fails(|| Act::HangUp, TgError::Network, 1).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_connection_the_server_cuts_is_noted() {
    let session = TgSession::new_as(Kind::Bot, Env::Test, None, Box::new(|_| Ok(()))).unwrap();
    let address = serve([2; 256], |method, _| {
        if method == functions::updates::GetState::CONSTRUCTOR_ID {
            state()
        } else {
            Act::HangUp
        }
    });
    let mut dc = session.dc_option(2).unwrap().unwrap();
    dc.ipv4 = address;
    dc.auth_key = Some([2; 256]);
    session.set_dc_option(&dc).await.unwrap();
    let mut connection = Connection::new(session, 1, QUICK);
    let pushed = connection.count_updates();
    assert_eq!(ask_state(&connection).await, Ok(()));
    assert!(!pushed.cut.load(Ordering::SeqCst));
    // Asked at once after each cut: never into the dead connection. A race, so
    // tried many times.
    for _ in 0..30 {
        assert_eq!(config(&connection, None).await, Err(TgError::Network));
        assert_eq!(ask_state(&connection).await, Ok(()));
    }
    let started = Instant::now();
    while !pushed.cut.load(Ordering::SeqCst) {
        assert!(started.elapsed() < Duration::from_secs(1));
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_token_of_the_wrong_shape_goes_nowhere() {
    let opened = std::cell::Cell::new(false);
    let open = || {
        opened.set(true);
        TgSession::new(Env::Test, None, Box::new(|_| Ok(())))
    };
    let long = "a".repeat(30);
    for token in [
        "token".to_owned(),
        format!(":{long}"),
        format!("a:{long}"),
        format!("1:{}", "a".repeat(29)),
        format!("1:{long} "),
    ] {
        let result = sign_in(open, 1, "hash".into(), token, QUICK).await;
        assert_eq!(result.map(drop), Err(TgError::BadToken));
    }
    assert!(!opened.get());
    assert!(is_bot_token(&format!("1:{}_-A9", "a".repeat(26))));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_first_sign_in_leaves_no_session_file() {
    let dir = TempDir::new();
    let path = dir.join("session-bot.json");
    let relay = Relay::start();
    let open = || {
        let session = TgSession::open_as(Kind::Bot, &path, Env::Test)?;
        // The test servers' own address is replaced before anything connects.
        tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(route(&session, 2, &relay));
        });
        Ok(session)
    };
    let token = format!("1:{}", "a".repeat(30));
    let result = sign_in(open, 1, "hash".into(), token, QUICK).await;
    assert_eq!(result.map(drop), Err(TgError::Timeout));
    assert!(!path.exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_method_off_the_list_never_reaches_the_network() {
    let relay = Relay::start();
    let connection = Connection::new(session_on(&relay).await, 1, QUICK);
    let request = functions::account::DeleteAccount {
        reason: String::new(),
        password: None,
    };
    let answer = connection.invoke(None, &request).await;
    assert_eq!(answer.map(drop), Err(TgError::NotAllowed));
    assert_eq!(relay.total(), 0);
}

fn open(path: &Path) -> Result<TgSession, SessionError> {
    TgSession::open(path, Env::Test)
}

/// A locked session file with a request waiting on each of two datacenters.
async fn two_waiting(path: &Path, home: &Relay, media: &Relay) -> Arc<Connection> {
    let session = open(path).unwrap();
    route(&session, 2, home).await;
    route(&session, 1, media).await;
    let connection = Arc::new(Connection::new(session, 1, QUICK));
    let waiting: Vec<_> = [2, 1]
        .map(|dc| {
            let connection = Arc::clone(&connection);
            tokio::spawn(async move { config(&connection, Some(dc)).await })
        })
        .into();
    until(|| home.total() == 1 && media.total() == 1).await;
    // Given up, or dropping the connection would leave them holding it.
    for request in waiting {
        request.abort();
        let _ = request.await;
    }
    assert_eq!((home.open(), media.open()), (1, 1));
    connection
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_file_stays_locked_until_the_sockets_are_gone() {
    let (home, media) = (Relay::start(), Relay::start());
    let dir = TempDir::new();
    let path = dir.join("session.json");
    drop(two_waiting(&path, &home, &media).await);
    // The sockets close a moment after the drop; the lock must not open before.
    let locked = Err(SessionError::Files(FileError::Locked));
    let started = Instant::now();
    while open(&path).map(drop) == locked {
        assert!(started.elapsed() < Duration::from_secs(2));
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    assert_eq!((home.open(), media.open()), (0, 0));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn closing_waits_for_the_sockets_of_every_datacenter() {
    let (home, media) = (Relay::start(), Relay::start());
    let dir = TempDir::new();
    let path = dir.join("session.json");
    let connection = two_waiting(&path, &home, &media).await;
    connection.close().await;
    assert_eq!((home.open(), media.open()), (0, 0));
    drop(connection);
    assert!(open(&path).is_ok());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_request_keeps_its_deadline_while_the_pool_closes() {
    let relay = Relay::start();
    let limits = Limits {
        request: Duration::from_millis(1000),
        total: Duration::from_millis(2000),
        close: Duration::from_millis(1500),
    };
    let connection = Connection::new(session_on(&relay).await, 1, limits);
    let second = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let started = Instant::now();
        assert_eq!(config(&connection, None).await, Err(TgError::Timeout));
        started.elapsed()
    };
    let (_, took) = tokio::join!(config(&connection, None), second);
    assert!(took < limits.total + Duration::from_millis(250), "{took:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sign_in_or_out_is_sent_only_once() {
    let relay = Relay::start();
    let connection = Connection::new(session_on(&relay).await, 1, QUICK);
    let request = functions::auth::LogOut {};
    let answer = connection.invoke(None, &request).await;
    assert_eq!(answer.map(drop), Err(TgError::Timeout));
    assert_eq!(relay.total(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_sign_in_leaves_no_socket_behind() {
    let relay = Relay::start();
    let dir = TempDir::new();
    let path = dir.join("session-bot.json");
    let open = || TgSession::open_as(Kind::Bot, &path, Env::Test);
    route(&open().unwrap(), 2, &relay).await;
    let token = format!("1:{}", "a".repeat(30));
    let result = sign_in(open, 1, "hash".into(), token, QUICK).await;
    assert_eq!(result.map(drop), Err(TgError::Timeout));
    assert_eq!(relay.open(), 0);
    assert!(open().is_ok(), "the file is still locked");
    assert!(path.exists(), "a session that was there is kept");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_connection_shut_down_never_connects_again() {
    let relay = Relay::start();
    let connection = Connection::new(session_on(&relay).await, 1, QUICK);
    connection.shutdown().await;
    assert_eq!(config(&connection, None).await, Err(TgError::Closed));
    assert_eq!(relay.total(), 0);
}
