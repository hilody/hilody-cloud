//! A failing network between the probe and the real servers: a relay on
//! 127.0.0.1 that can cut, stall or ignore connections.

use std::collections::{BTreeMap, VecDeque};
use std::future::Future;
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, SocketAddrV4, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use grammers_session::Session;
use grammers_tl_types::functions as f;
use telegram_core::bot::{self, BotFile};
use telegram_core::connection::{Connection, Limits};
use telegram_core::download::{Download, FileSource};
use telegram_core::error::TgError;
use telegram_core::session::TgSession;
use telegram_core::Env;

use crate::config::Folder;
use crate::{api_id, session_file, source, Failure};

/// Bytes from the server before a fault starts: inside a range.
const BEFORE_FAULT: u64 = 32 * 1024;

#[derive(Clone, Copy, PartialEq)]
enum Fault {
    /// Closes every connection, once.
    Cut,
    /// Keeps them open and passes nothing, until mended.
    Stall,
}

#[derive(Default)]
struct Control {
    /// A fault and the bytes still to pass before it.
    armed: Option<(Fault, u64)>,
    stalled: bool,
    muted: Option<i32>,
    /// By datacenter, so by key: connections ever, and most at one time.
    seen: BTreeMap<i32, (u32, usize)>,
}

type Shared = Arc<Mutex<Control>>;

fn lock(control: &Shared) -> std::sync::MutexGuard<'_, Control> {
    control.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Pipe {
    dc: i32,
    client: TcpStream,
    /// `None`: nobody answers this one.
    server: Option<TcpStream>,
    up: VecDeque<u8>,
    down: VecDeque<u8>,
}

/// Moves what it can; `false` once the source is closed.
fn take(from: &mut TcpStream, into: &mut VecDeque<u8>) -> bool {
    let mut buffer = [0; 16 * 1024];
    loop {
        // Reading stops while the other side is behind.
        if into.len() > 256 * 1024 {
            return true;
        }
        match from.read(&mut buffer) {
            Ok(0) => return false,
            Ok(read) => into.extend(&buffer[..read]),
            Err(error) => return error.kind() == ErrorKind::WouldBlock,
        }
    }
}

fn give(from: &mut VecDeque<u8>, to: &mut TcpStream) -> (bool, usize) {
    let mut moved = 0;
    while !from.is_empty() {
        match to.write(from.as_slices().0) {
            Ok(written) => {
                from.drain(..written);
                moved += written;
            }
            Err(error) => return (error.kind() == ErrorKind::WouldBlock, moved),
        }
    }
    (true, moved)
}

fn sweep(pipes: &mut Vec<Pipe>, control: &mut Control) -> usize {
    let mut total = 0;
    pipes.retain_mut(|pipe| {
        let mut open = take(&mut pipe.client, &mut pipe.up);
        let silent = control.stalled || pipe.server.is_none();
        if let Some(server) = pipe.server.as_mut() {
            open &= take(server, &mut pipe.down);
        }
        if silent {
            pipe.up.clear();
            pipe.down.clear();
        } else if let Some(server) = pipe.server.as_mut() {
            open &= give(&mut pipe.up, server).0;
            let (alive, moved) = give(&mut pipe.down, &mut pipe.client);
            open &= alive;
            total += moved;
        }
        open
    });
    total
}

fn run(listeners: Vec<(i32, TcpListener, SocketAddrV4)>, control: Shared) {
    let mut pipes: Vec<Pipe> = Vec::new();
    loop {
        {
            let mut control = lock(&control);
            let moved = sweep(&mut pipes, &mut control);
            if let Some((fault, left)) = control.armed {
                match left.checked_sub(moved as u64) {
                    Some(left) if left > 0 => control.armed = Some((fault, left)),
                    _ => {
                        control.armed = None;
                        match fault {
                            Fault::Cut => pipes.clear(),
                            Fault::Stall => control.stalled = true,
                        }
                    }
                }
            }
            for (dc, listener, real) in &listeners {
                while let Ok((client, _)) = listener.accept() {
                    // A close made before this connect is already queued, so
                    // sweeping now never counts a closed socket as open.
                    sweep(&mut pipes, &mut control);
                    let server = if control.muted == Some(*dc) {
                        None
                    } else {
                        let real = SocketAddr::V4(*real);
                        match TcpStream::connect_timeout(&real, Duration::from_secs(5)) {
                            Ok(server) => Some(server),
                            // Refused upstream: the client sees a close.
                            Err(_) => continue,
                        }
                    };
                    let ready = client.set_nonblocking(true).is_ok()
                        && server
                            .as_ref()
                            .is_none_or(|s| s.set_nonblocking(true).is_ok());
                    if !ready {
                        continue;
                    }
                    pipes.push(Pipe {
                        dc: *dc,
                        client,
                        server,
                        up: VecDeque::new(),
                        down: VecDeque::new(),
                    });
                    let open = pipes.iter().filter(|p| p.dc == *dc).count();
                    let seen = control.seen.entry(*dc).or_default();
                    *seen = (seen.0 + 1, seen.1.max(open));
                }
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// One listener per datacenter; the address to use instead of each real one.
fn relay(
    real: &BTreeMap<i32, SocketAddrV4>,
    control: &Shared,
) -> std::io::Result<BTreeMap<i32, SocketAddrV4>> {
    let mut listeners = Vec::new();
    let mut routes = BTreeMap::new();
    for (&dc, &address) in real {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        if let SocketAddr::V4(here) = listener.local_addr()? {
            routes.insert(dc, here);
        }
        listeners.push((dc, listener, address));
    }
    let control = Arc::clone(control);
    std::thread::spawn(move || run(listeners, control));
    Ok(routes)
}

fn outcome<T>(result: &Result<T, TgError>) -> String {
    match result {
        Ok(_) => "ok".into(),
        Err(error) => error.to_string(),
    }
}

/// After one of these, asking again only makes it worse.
fn stops<T>(answer: &Result<T, TgError>) -> Result<(), TgError> {
    match answer {
        Err(
            error @ (TgError::RateLimited { .. } | TgError::LoginRequired(_) | TgError::Frozen),
        ) => Err(error.clone()),
        _ => Ok(()),
    }
}

/// Reads the start of a file while the network fails, then asks again.
async fn broken_range(
    connection: &Connection,
    folder: &Folder,
    control: &Shared,
    n: u32,
    message: i32,
    fault: Fault,
) -> Result<(), Failure> {
    let source = source(folder, n)?;
    let (song, file) = BotFile::open(connection, source, message).await?;
    let dc = file.dc();
    let mut download = Download::new(file, Some(dc));
    println!("the file is on datacenter {dc}");
    through_fault(&mut download, song.size, control, fault).await
}

async fn through_fault<S: FileSource>(
    download: &mut Download<S>,
    size: u64,
    control: &Shared,
    fault: Fault,
) -> Result<(), Failure> {
    lock(control).armed = Some((fault, BEFORE_FAULT));
    let mut got = 0;
    let started = Instant::now();
    let read = download
        .read(0, size.min(4 * 1024 * 1024), |part| {
            got += part.len();
            Ok(())
        })
        .await;
    let took = started.elapsed();
    println!(
        "range: {} after {} ms, {got} bytes in hand",
        outcome(&read),
        took.as_millis()
    );
    {
        let mut control = lock(control);
        control.armed = None;
        control.stalled = false;
    }
    stops(&read)?;
    let started = Instant::now();
    let after = download.read(0, size.min(1024), |_| Ok(())).await;
    println!(
        "next request: {} after {} ms",
        outcome(&after),
        started.elapsed().as_millis()
    );
    stops(&after)?;
    if read.is_ok() || took > Duration::from_secs(15) || after.is_err() {
        return Err("not an error within 15 s followed by a reconnect".into());
    }
    Ok(())
}

/// Asks the muted datacenter twice and home every half second for 25 s; the
/// time of each home request, how many failed and the longest one beside a
/// silent request. A limit on either side ends both at once.
async fn while_muted<M, H>(
    away: i32,
    mut media: impl FnMut() -> M,
    mut home: impl FnMut() -> H,
) -> Result<(Vec<Duration>, u32, Duration), TgError>
where
    M: Future<Output = Result<(), TgError>>,
    H: Future<Output = Result<(), TgError>>,
{
    use tokio::time::Instant;
    let silent = AtomicBool::new(false);
    let media = async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        silent.store(true, Ordering::SeqCst);
        for name in ["", " again"] {
            let started = Instant::now();
            let answer = media().await;
            println!(
                "datacenter {away}{name}: {} after {} ms",
                outcome(&answer),
                started.elapsed().as_millis()
            );
            stops(&answer)?;
        }
        silent.store(false, Ordering::SeqCst);
        Ok::<_, TgError>(())
    };
    let home = async {
        let started = Instant::now();
        let mut times = Vec::new();
        let mut failed = 0;
        let mut beside = Duration::ZERO;
        while started.elapsed() < Duration::from_secs(25) {
            let asked = Instant::now();
            let during = silent.load(Ordering::SeqCst);
            let answer = home().await;
            let took = asked.elapsed();
            if took > Duration::from_secs(2) {
                println!(
                    "home: asked at {} ms, answered {} ms later",
                    (asked - started).as_millis(),
                    took.as_millis()
                );
            }
            times.push(took);
            if during || silent.load(Ordering::SeqCst) {
                beside = beside.max(took);
            }
            stops(&answer)?;
            failed += u32::from(answer.is_err());
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        Ok((times, failed, beside))
    };
    let ((), home) = tokio::try_join!(media, home)?;
    Ok(home)
}

/// Home goes on while another datacenter never answers.
async fn muted(
    connection: &Connection,
    folder: &Folder,
    control: &Shared,
    n: u32,
    message: i32,
    away: i32,
) -> Result<(), Failure> {
    let source = source(folder, n)?;
    bot::messages(connection, source, &[message]).await?;
    lock(control).muted = Some(away);
    let media = || async {
        let request = f::help::GetConfig {};
        connection.invoke(Some(away), &request).await.map(drop)
    };
    let home = || async {
        bot::messages(connection, source, &[message])
            .await
            .map(drop)
    };
    let (mut times, failed, beside) = while_muted(away, media, home).await?;
    times.sort_unstable();
    let slow = times
        .iter()
        .filter(|t| **t > Duration::from_secs(2))
        .count();
    let longest = times.last().copied().unwrap_or_default();
    println!(
        "home: {} requests, {failed} failed, {slow} over 2 s, longest {} ms",
        times.len(),
        longest.as_millis()
    );
    println!(
        "home while datacenter {away} was silent: longest {} ms",
        beside.as_millis()
    );
    if failed > 0 || beside > Duration::from_millis(1500) {
        return Err("home was held up by the silent datacenter".into());
    }
    Ok(())
}

pub async fn net(folder: &Folder, n: u32, message: i32, case: &str) -> Result<(), Failure> {
    if !matches!(case, "cut" | "stall" | "mute") {
        return Err("the cases are cut, stall and mute".into());
    }
    let api_id = api_id(folder)?;
    let mut session = TgSession::open_as(folder.kind, &session_file(folder)?, Env::Prod)?;
    let mut real = BTreeMap::new();
    for id in 1..=5 {
        if let Some(dc) = session.dc_option(id)? {
            real.insert(id, dc.ipv4);
        }
    }
    let control = Shared::default();
    // From here on the session saves nothing.
    session.route(relay(&real, &control)?);
    let away = if session.home_dc_id()? == 4 { 2 } else { 4 };
    let connection = Connection::new(session, api_id, Limits::default());
    let result = match case {
        "cut" => broken_range(&connection, folder, &control, n, message, Fault::Cut).await,
        "stall" => broken_range(&connection, folder, &control, n, message, Fault::Stall).await,
        _ => muted(&connection, folder, &control, n, message, away).await,
    };
    connection.close().await;
    let seen = lock(&control).seen.clone();
    println!("by datacenter, (connections, most at once): {seen:?}");
    if seen.values().any(|&(_, most)| most > 1) {
        return Err("two connections with one key were open together".into());
    }
    result
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// Sends `ping` and waits briefly for an echo.
    fn echoed(stream: &mut TcpStream) -> std::io::Result<usize> {
        stream.write_all(b"ping")?;
        let mut buffer = [0; 4];
        stream.read(&mut buffer)
    }

    #[test]
    fn the_relay_passes_stalls_cuts_and_counts() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let SocketAddr::V4(real) = listener.local_addr().unwrap() else {
            panic!("bound to IPv4")
        };
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let stream = stream.unwrap();
                std::thread::spawn(move || std::io::copy(&mut &stream, &mut &stream));
            }
        });
        let control = Shared::default();
        let routes = relay(&BTreeMap::from([(2, real)]), &control).unwrap();
        let open = || {
            let stream = TcpStream::connect(routes[&2]).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_millis(300)))
                .unwrap();
            stream
        };
        let mut first = open();
        assert_eq!(echoed(&mut first).unwrap(), 4);
        lock(&control).stalled = true;
        assert!(echoed(&mut first).is_err(), "passed while stalled");
        lock(&control).stalled = false;
        lock(&control).armed = Some((Fault::Cut, 4));
        assert_eq!(echoed(&mut first).unwrap(), 4);
        assert_eq!(first.read(&mut [0; 1]).unwrap(), 0, "not cut");
        drop(first);
        let mut second = open();
        assert_eq!(echoed(&mut second).unwrap(), 4);
        lock(&control).muted = Some(2);
        let mut third = open();
        assert!(echoed(&mut third).is_err(), "a muted one answered");
        assert_eq!(lock(&control).seen[&2], (3, 2));
    }

    const LIMITED: TgError = TgError::RateLimited { seconds: 30 };

    #[tokio::test(start_paused = true)]
    async fn a_limit_ends_the_muted_case_at_once() {
        let asked = std::cell::Cell::new(0);
        let ask = |answer: Result<(), TgError>| {
            asked.set(asked.get() + 1);
            async move { answer }
        };
        let ended = while_muted(4, || ask(Ok(())), || ask(Err(LIMITED))).await;
        assert_eq!(ended.map(drop), Err(LIMITED));
        assert_eq!(asked.get(), 1);

        // And from the other side: home stops too.
        asked.set(0);
        let started = tokio::time::Instant::now();
        let ended = while_muted(4, || ask(Err(LIMITED)), || async { Ok(()) }).await;
        assert_eq!(ended.map(drop), Err(LIMITED));
        assert_eq!(asked.get(), 1);
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[tokio::test]
    async fn a_limit_ends_the_broken_range_at_once() {
        struct Limited(u32);
        impl FileSource for Limited {
            async fn get(
                &mut self,
                _: Option<i32>,
                _: u64,
                _: u64,
            ) -> Result<grammers_tl_types::enums::upload::File, TgError> {
                self.0 += 1;
                Err(LIMITED)
            }
            async fn refresh(&mut self) -> Result<(), TgError> {
                Ok(())
            }
            async fn authorize(&mut self, _: i32) -> Result<(), TgError> {
                Ok(())
            }
        }
        let mut download = Download::new(Limited(0), Some(2));
        let ended = through_fault(&mut download, 2048, &Shared::default(), Fault::Cut).await;
        assert!(matches!(ended, Err(Failure(text)) if text.contains("30 s")));
        assert_eq!(download.source.0, 1);
    }
}
