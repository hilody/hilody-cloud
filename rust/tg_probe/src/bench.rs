//! Timing against the real servers. Only numbers are printed.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::future::Future;
use std::io::Write;
use std::process::Command;
use std::time::{Duration, Instant};

use grammers_tl_types as tl;
use telegram_core::bot::{self, BotFile, Source};
use telegram_core::connection::Connection;
use telegram_core::download::{Download, FileSource, BLOCK};
use telegram_core::error::TgError;
use telegram_core::Kind;

use crate::config::Folder;
use crate::{
    account, channel_of, connect, random, read_log, sat_out, source, Failure, Waits, PACE,
};

/// How many measurements of each kind, and the pauses outside their clocks.
#[derive(Debug, PartialEq, Eq)]
struct Tempo {
    times: usize,
    between: Duration,
    /// Before closing and opening a connection again, or a new process.
    reconnect: Duration,
    process: Duration,
}

/// An account is the one that can be banned: few measurements, spaced.
fn tempo(kind: Kind) -> Tempo {
    match kind {
        Kind::Bot => Tempo {
            times: 30,
            between: Duration::ZERO,
            reconnect: Duration::ZERO,
            process: PACE,
        },
        Kind::Account => Tempo {
            times: 10,
            between: Duration::from_secs(1),
            reconnect: Duration::from_secs(3),
            process: Duration::from_secs(3),
        },
    }
}
const SUSTAINED: Duration = Duration::from_secs(60);
const WINDOW: Duration = Duration::from_secs(5);
/// What reading the tags of one song may cost: 3 requests, 256 KB.
const HEAD: u64 = 64 * 1024;
const MORE: u64 = 128 * 1024;
const TAIL: u64 = 64 * 1024;

/// Nearest rank of a sorted list.
fn percentile(sorted: &[Duration], percent: usize) -> Duration {
    let rank = (sorted.len() * percent).div_ceil(100);
    sorted
        .get(rank.saturating_sub(1))
        .copied()
        .unwrap_or_default()
}

fn summary(name: &str, mut times: Vec<Duration>) -> String {
    times.sort_unstable();
    format!(
        "{name}: p50 {} ms, p95 {} ms, max {} ms ({} times)",
        percentile(&times, 50).as_millis(),
        percentile(&times, 95).as_millis(),
        percentile(&times, 100).as_millis(),
        times.len()
    )
}

/// Takes `times` measurements, `pause` before each. What was measured before an
/// error is still printed.
async fn measured<F>(
    out: &mut impl Write,
    name: &str,
    times: usize,
    pause: Duration,
    mut one: impl FnMut(usize) -> F,
) -> Result<(), Failure>
where
    F: Future<Output = Result<Duration, Failure>>,
{
    let mut taken = Vec::new();
    let mut result = Ok(());
    for i in 0..times {
        tokio::time::sleep(pause).await;
        match one(i).await {
            Ok(took) => taken.push(took),
            Err(failure) => {
                result = Err(failure);
                break;
            }
        }
    }
    writeln!(out, "{}", summary(name, taken))?;
    result
}

/// Average and slowest window, in Mbps.
fn rates(windows: &[u64], window: Duration) -> (f64, f64) {
    let mbps = |bytes: u64, over: f64| bytes as f64 * 8.0 / over / 1e6;
    let seconds = window.as_secs_f64();
    let all = mbps(windows.iter().sum(), seconds * windows.len() as f64);
    let worst = windows.iter().min().map_or(0.0, |&b| mbps(b, seconds));
    (all, worst)
}

/// Reads until the first bytes are there.
async fn first_bytes<S: FileSource>(
    download: &mut Download<S>,
    start: u64,
    length: u64,
) -> Result<(), TgError> {
    let mut got = false;
    let read = download
        .read(start, length, |_| {
            got = true;
            Err(TgError::Closed)
        })
        .await;
    match read {
        Err(TgError::Closed) if got => Ok(()),
        other => other,
    }
}

/// From a message's number to the first bytes of its file.
async fn play(connection: &Connection, source: Source, message: i32) -> Result<(), TgError> {
    let (song, file) = BotFile::open(connection, source, message).await?;
    let dc = file.dc();
    first_bytes(&mut Download::new(file, Some(dc)), 0, song.size).await
}

/// The child of `bench`: a process that has no connection yet.
pub async fn first(folder: &Folder, n: u32, message: i32) -> Result<(), Failure> {
    let started = Instant::now();
    let source = source(folder, n)?;
    let connection = connect(folder)?;
    let played = play(&connection, source, message).await;
    let took = started.elapsed();
    connection.close().await;
    played?;
    println!("first {}", took.as_micros());
    Ok(())
}

fn cold(n: u32, message: i32, kind: Kind) -> Result<Duration, Failure> {
    let mut command = Command::new(std::env::current_exe()?);
    command.args(["bench-first", &n.to_string(), &message.to_string()]);
    if kind == Kind::Account {
        command.args(["--as", "account"]);
    }
    let output = command.output()?;
    let text = String::from_utf8_lossy(&output.stdout);
    text.trim()
        .strip_prefix("first ")
        .and_then(|micros| micros.parse().ok())
        .map(Duration::from_micros)
        .ok_or_else(|| String::from_utf8_lossy(&output.stderr).trim().into())
}

/// The messages of a chat by id: a bot reads its change log, an account asks
/// for the ids `songs` wrote.
async fn messages_of(
    folder: &Folder,
    connection: &Connection,
    n: u32,
) -> Result<Vec<(i32, tl::enums::Message)>, Failure> {
    if folder.kind == Kind::Bot {
        let read = read_log(connection, channel_of(folder, n)?, 1, true).await;
        return match read.error {
            Some(error) => Err(error.into()),
            None => Ok(read.messages.into_iter().collect()),
        };
    }
    let source = source(folder, n)?;
    by_ids(&account::listed(folder, n)?, |ids| async move {
        bot::messages(connection, source, &ids).await
    })
    .await
}

/// At most one request's worth of ids, from all over the list.
fn spread(ids: &[i32]) -> Vec<i32> {
    const MOST: usize = 100;
    if ids.len() <= MOST {
        return ids.to_vec();
    }
    (0..MOST).map(|i| ids[i * ids.len() / MOST]).collect()
}

/// The listed messages an account's timings work on, read by one request.
async fn by_ids<F>(
    ids: &[i32],
    read: impl FnOnce(Vec<i32>) -> F,
) -> Result<Vec<(i32, tl::enums::Message)>, Failure>
where
    F: Future<Output = Result<Vec<tl::enums::Message>, TgError>>,
{
    // Matched by the file, the id is only for reading it again.
    Ok(read(spread(ids))
        .await?
        .into_iter()
        .filter_map(|message| {
            let (song, _) = bot::song(&message)?;
            Some((song.id, message))
        })
        .collect())
}

/// The songs of a chat, one per file.
struct Found {
    message: tl::enums::Message,
    id: i32,
    size: u64,
    dc: i32,
}

pub async fn bench(folder: &Folder, n: u32) -> Result<(), Failure> {
    let source = source(folder, n)?;
    let connection = connect(folder)?;
    let messages = match messages_of(folder, &connection, n).await {
        Ok(messages) => messages,
        Err(failure) => {
            connection.close().await;
            return Err(failure);
        }
    };
    let mut files = BTreeMap::new();
    for (id, message) in messages {
        if let Some((song, document)) = bot::song(&message) {
            let (size, dc) = (song.size, document.dc_id);
            files.entry(document.id).or_insert(Found {
                message,
                id,
                size,
                dc,
            });
        }
    }
    let songs: Vec<Found> = files.into_values().filter(|f| f.size > 0).collect();
    if songs.is_empty() {
        connection.close().await;
        return Err("no songs here".into());
    }
    let home = connection.home_dc()?;
    let away: Vec<&Found> = songs.iter().filter(|f| f.dc != home).collect();
    println!(
        "files: {} on the home datacenter, {} on others",
        songs.len() - away.len(),
        away.len()
    );
    let tempo = tempo(folder.kind);
    let times = tempo.times;
    let out = &mut std::io::stdout();
    // Spread over the whole list, repeating a short one.
    let pick = |i: usize| &songs[(i * songs.len() / times + i) % songs.len()];
    let connection_of = &connection;

    measured(out, "read a message", times, tempo.between, |i| {
        let id = pick(i).id;
        async move {
            let started = Instant::now();
            bot::messages(connection_of, source, &[id]).await?;
            Ok(started.elapsed())
        }
    })
    .await?;

    if away.is_empty() {
        println!("another datacenter: no file there");
    } else {
        let name = "first KB from another datacenter, not connected";
        measured(out, name, times, tempo.reconnect, |i| {
            let found = away[i % away.len()];
            async move {
                connection_of.close().await;
                bot::me(connection_of).await?;
                let (song, file) =
                    BotFile::of(connection_of, source, &found.message).ok_or("no song")?;
                let started = Instant::now();
                first_bytes(
                    &mut Download::new(file, Some(found.dc)),
                    0,
                    song.size.min(1024),
                )
                .await?;
                Ok(started.elapsed())
            }
        })
        .await?;
    }

    measured(out, "first byte, connected", times, tempo.between, |i| {
        let id = pick(i).id;
        async move {
            // Connected to where the file is, before the clock starts.
            play(connection_of, source, id).await?;
            let started = Instant::now();
            play(connection_of, source, id).await?;
            Ok(started.elapsed())
        }
    })
    .await?;

    measured(out, "seek", times, tempo.between, |i| {
        let id = pick(i).id;
        async move {
            let (song, file) = BotFile::open(connection_of, source, id).await?;
            let dc = file.dc();
            let mut download = Download::new(file, Some(dc));
            first_bytes(&mut download, 0, song.size).await?;
            let at = u64::from_le_bytes(random::<8>()?) % song.size;
            let started = Instant::now();
            first_bytes(&mut download, at, song.size - at).await?;
            Ok(started.elapsed())
        }
    })
    .await?;

    // A new process each time; two connections of one key must never be open.
    let ids: Vec<i32> = (0..times).map(|i| pick(i).id).collect();
    connection.close().await;
    drop(connection);
    let kind = folder.kind;
    measured(out, "first byte, new process", times, tempo.process, |i| {
        let id = ids[i];
        async move { cold(n, id, kind) }
    })
    .await?;

    tokio::time::sleep(tempo.reconnect).await;
    let connection = connect(folder)?;
    let patient = folder.kind == Kind::Bot;
    let result = sustained(&connection, source, &songs, patient).await;
    connection.close().await;
    result
}

async fn sustained(
    connection: &Connection,
    source: Source,
    songs: &[Found],
    patient: bool,
) -> Result<(), Failure> {
    let mut windows = vec![0u64; (SUSTAINED.as_secs() / WINDOW.as_secs()) as usize];
    let windows = RefCell::new(&mut windows);
    let started = Instant::now();
    drain(&mut std::io::stdout(), &windows, patient, |next| {
        let id = songs[next % songs.len()].id;
        let windows = &windows;
        async move {
            let (song, file) = BotFile::open(connection, source, id).await?;
            let dc = file.dc();
            Download::new(file, Some(dc))
                .read(0, song.size, |part| {
                    let at = (started.elapsed().as_secs() / WINDOW.as_secs()) as usize;
                    let mut windows = windows.borrow_mut();
                    let window = windows.get_mut(at).ok_or(TgError::Closed)?;
                    *window += part.len() as u64;
                    Ok(())
                })
                .await
        }
    })
    .await
}

/// Downloads file after file for 60 s. What came before an error is still
/// printed.
async fn drain<F>(
    out: &mut impl Write,
    windows: &RefCell<&mut Vec<u64>>,
    patient: bool,
    mut one: impl FnMut(usize) -> F,
) -> Result<(), Failure>
where
    F: Future<Output = Result<(), TgError>>,
{
    let mut waits = Waits::new();
    let started = tokio::time::Instant::now();
    let mut next = 0;
    let mut result = Ok(());
    while started.elapsed() < SUSTAINED {
        next += 1;
        match one(next - 1).await {
            Ok(()) => {}
            Err(TgError::Closed) if started.elapsed() >= SUSTAINED => break,
            Err(error) if patient && sat_out(&error, next as u32, &mut waits).await => {}
            Err(error) => {
                result = Err(error.into());
                break;
            }
        }
    }
    let (average, worst) = rates(&windows.borrow(), WINDOW);
    writeln!(
        out,
        "60 s of download: {average:.1} Mbps on average, {worst:.1} Mbps in the slowest 5 s"
    )?;
    writeln!(out, "rate limits (files before, seconds): {waits:?}")?;
    result
}

/// Counts what goes to the server.
struct Counted<S> {
    inner: S,
    gets: u32,
    refreshed: u32,
}

impl<S: FileSource> FileSource for Counted<S> {
    async fn get(
        &mut self,
        dc: Option<i32>,
        offset: u64,
        limit: u64,
    ) -> Result<tl::enums::upload::File, TgError> {
        self.gets += 1;
        self.inner.get(dc, offset, limit).await
    }

    async fn refresh(&mut self) -> Result<(), TgError> {
        self.refreshed += 1;
        self.inner.refresh().await
    }

    async fn authorize(&mut self, dc: i32) -> Result<(), TgError> {
        self.inner.authorize(dc).await
    }
}

fn counted<S: FileSource>(inner: S, dc: i32) -> Download<Counted<S>> {
    let inner = Counted {
        inner,
        gets: 0,
        refreshed: 0,
    };
    Download::new(inner, Some(dc))
}

/// The ranges a tag reader may ask for, one request each.
fn tag_ranges(size: u64) -> Vec<(u64, u64)> {
    let mut ranges = vec![(0, size.min(HEAD))];
    if size > HEAD {
        ranges.push((HEAD, (size - HEAD).min(MORE)));
    }
    if size > HEAD + MORE {
        // Kept inside the last block, or it would take two requests.
        let block = (size - 1) / BLOCK * BLOCK;
        let start = size.saturating_sub(TAIL).max(HEAD + MORE).max(block);
        ranges.push((start, size - start));
    }
    ranges
}

/// The message ids to read, 100 a request, newest first. A bot takes every id
/// below the newest; an account the listed ones, as its chats may share one
/// numbering.
async fn batches(
    folder: &Folder,
    connection: &Connection,
    n: u32,
) -> Result<Box<dyn Iterator<Item = Vec<i32>>>, Failure> {
    if folder.kind == Kind::Account {
        let ids = account::listed(folder, n)?;
        let chunks: Vec<Vec<i32>> = ids.chunks(100).map(<[i32]>::to_vec).collect();
        return Ok(Box::new(chunks.into_iter()));
    }
    let log = read_log(connection, channel_of(folder, n)?, 1, true).await;
    if let Some(error) = log.error {
        return Err(error.into());
    }
    let top = log.messages.keys().next_back().copied().unwrap_or(0);
    Ok(Box::new(
        (1..=top)
            .rev()
            .step_by(100)
            .map(|top| ((top - 100).max(0) + 1..=top).rev().collect()),
    ))
}

/// Reads the newest songs the way the app reads tags, one request at a time.
/// An account's requests are spaced, and its first rate limit ends the run.
pub async fn heads(folder: &Folder, n: u32, max: u32) -> Result<(), Failure> {
    let source = source(folder, n)?;
    let connection = connect(folder)?;
    let patient = folder.kind == Kind::Bot;
    let pace = if patient { Duration::ZERO } else { PACE };
    let result = async {
        let batches_to_read = batches(folder, &connection, n).await?;
        let (mut songs, mut batches, mut gets, mut waits) = (0, 0, 0, Waits::new());
        let started = Instant::now();
        for ids in batches_to_read {
            if songs >= max {
                break;
            }
            batches += 1;
            let found = loop {
                tokio::time::sleep(pace).await;
                match bot::messages(&connection, source, &ids).await {
                    Ok(found) => break found,
                    Err(error)
                        if patient && sat_out(&error, batches + gets, &mut waits).await => {}
                    Err(error) => return Err(Failure::from(error)),
                }
            };
            for message in &found {
                if songs == max {
                    break;
                }
                let Some((song, file)) = BotFile::of(&connection, source, message) else {
                    continue;
                };
                let dc = file.dc();
                let mut download = counted(file, dc);
                for (start, length) in tag_ranges(song.size) {
                    tokio::time::sleep(pace).await;
                    while let Err(error) = download.read(start, length, |_| Ok(())).await {
                        if !(patient && sat_out(&error, batches + gets, &mut waits).await) {
                            return Err(error.into());
                        }
                    }
                }
                gets += download.source.gets;
                songs += 1;
            }
        }
        let seconds = started.elapsed().as_secs_f64();
        println!(
            "songs: {songs}, requests: {} ({batches} for messages, {gets} for files), {seconds:.1} s",
            batches + gets
        );
        println!("rate limits (requests before, seconds): {waits:?}");
        if songs > 0 {
            let hours = seconds / f64::from(songs) * 10_000.0 / 3600.0;
            println!("10000 songs at this pace: {hours:.1} h");
        }
        Ok(())
    }
    .await;
    connection.close().await;
    result
}

/// Damages the file reference and downloads: it has to be read again, once.
pub async fn stale(folder: &Folder, n: u32, message: i32) -> Result<(), Failure> {
    let source = source(folder, n)?;
    let connection = connect(folder)?;
    let result = async {
        let mut digests = Vec::new();
        for spoil in [false, true] {
            let (song, mut file) = BotFile::open(&connection, source, message).await?;
            if spoil {
                file.spoil_reference();
            }
            let dc = file.dc();
            let mut download = counted(file, dc);
            let mut bytes = Vec::new();
            download
                .read(0, song.size.min(2 * BLOCK), |part| {
                    bytes.extend_from_slice(part);
                    Ok(())
                })
                .await?;
            println!(
                "{} reference: {} bytes, message read again {} times",
                if spoil { "damaged" } else { "good" },
                bytes.len(),
                download.source.refreshed
            );
            digests.push((crate::verify::digest(&bytes), download.source.refreshed));
        }
        if digests[0].0 == digests[1].0 && digests[1].1 == 1 {
            println!("same bytes, read again once");
            Ok(())
        } else {
            Err(Failure::from("the damaged reference was not replaced once"))
        }
    }
    .await;
    connection.close().await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_rates_are_summed_up_right() {
        let ms: Vec<Duration> = (1..=30).map(Duration::from_millis).collect();
        assert_eq!(percentile(&ms, 50), ms[14]);
        assert_eq!(percentile(&ms, 95), ms[28]);
        assert_eq!(percentile(&ms, 100), ms[29]);
        let (average, worst) = rates(&[5_000_000, 1_250_000], Duration::from_secs(5));
        assert_eq!((average, worst), (5.0, 2.0));
    }

    #[test]
    fn reading_tags_stays_within_three_requests_and_256_kb() {
        for size in [1, HEAD, HEAD + 1, HEAD + MORE + 1, BLOCK + 10, 9 * BLOCK] {
            let ranges = tag_ranges(size);
            assert!(ranges.len() <= 3, "{size}");
            assert!(ranges.iter().map(|r| r.1).sum::<u64>() <= 256 * 1024);
            for (start, length) in ranges {
                assert!(length > 0 && start + length <= size, "{size}");
                assert_eq!(start / BLOCK, (start + length - 1) / BLOCK, "{size}");
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn an_account_is_measured_less_and_slower_than_a_bot() {
        let account = tempo(Kind::Account);
        assert_eq!(account.times, 10);
        assert_eq!(account.between, Duration::from_secs(1));
        assert_eq!(account.reconnect, Duration::from_secs(3));
        assert_eq!(account.process, Duration::from_secs(3));
        assert_eq!(tempo(Kind::Bot).times, 30);

        let started = tokio::time::Instant::now();
        let mut out = Vec::new();
        measured(&mut out, "x", 3, account.between, |_| async {
            Ok(Duration::from_millis(7))
        })
        .await
        .unwrap_or_else(|_| panic!("nothing fails"));
        assert_eq!(started.elapsed(), Duration::from_secs(3));
        assert!(String::from_utf8_lossy(&out).contains("p50 7 ms"));
    }

    #[tokio::test]
    async fn an_account_reads_no_more_than_a_hundred_listed_ids() {
        let ids: Vec<i32> = (1..=950).rev().collect();
        let mut asked = Vec::new();
        by_ids(&ids, |wanted| {
            asked.push(wanted);
            async { Ok(Vec::new()) }
        })
        .await
        .unwrap_or_else(|_| panic!("nothing fails"));
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].len(), 100);
        assert_eq!(asked[0][0], 950);
        assert!(asked[0][99] <= 10, "not spread to the end");
    }

    #[tokio::test]
    async fn what_was_measured_is_printed_before_the_error() {
        let limited = TgError::RateLimited { seconds: 30 };
        let mut out = Vec::new();
        let result = measured(&mut out, "seek", 10, Duration::ZERO, |i| async move {
            match i {
                2 => Err(Failure::from("stop")),
                _ => Ok(Duration::from_millis(5)),
            }
        })
        .await;
        assert!(result.is_err());
        assert!(String::from_utf8_lossy(&out).contains("(2 times)"));

        let mut windows = vec![0; 12];
        let windows = RefCell::new(&mut windows);
        let mut out = Vec::new();
        let result = drain(&mut out, &windows, false, |next| {
            windows.borrow_mut()[0] += 5_000_000;
            let limited = limited.clone();
            async move {
                match next {
                    0 => Ok(()),
                    _ => Err(limited),
                }
            }
        })
        .await;
        assert!(result.is_err());
        assert!(String::from_utf8_lossy(&out).contains("Mbps on average"));
    }
}
