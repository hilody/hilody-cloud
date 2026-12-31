//! Command line probe of the connection library. Output is masked unless
//! `--show-names` is given.

mod account;
mod bench;
mod config;
mod dialog;
mod login;
mod net;
mod test_login;
mod verify;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{Display, Write};
use std::fs::File;
use std::future::Future;
use std::io::Read;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use grammers_tl_types as tl;
use grammers_tl_types::functions as f;
use telegram_core::bot::{self, BotChat, BotFile, Channel, Refused, Source};
use telegram_core::connection::{Connection, Limits, Pushed};
use telegram_core::download::Download;
use telegram_core::error::TgError;
use telegram_core::links::{self, LinkError};
use telegram_core::log::{self, Page, State};
use telegram_core::session::TgSession;
use telegram_core::walk::{holds, walk, Answer, Chat, Song, SongKind, Walk};
use telegram_core::{Env, Kind};

use config::{Channels, Folder, Owner, StoredChannel};

const SESSION: &str = "session-bot.json";
const CHANNELS: &str = "channels.json";
const OWNER: &str = "owner.json";
/// Between two requests that scan.
const PACE: Duration = Duration::from_millis(500);
const START_WAIT: Duration = Duration::from_secs(300);

const USAGE: &str = "usage: tg [--show-names] <command>
  ping [--env test|prod]
  bot-login | whoami | logout
  bot-add                        read links.txt
  bot-start                      print a start link and wait for /start
  bot-walk <n>                   0: posts sent to the bot
  bot-log <n> [pts] [--no-force] the same from the change log
  bot-topics <n>                 songs per forum topic
  watch <seconds>                count the updates pushed to an idle connection
                                 (bot-watch is the same)
  range <n> <message> <start> <length>
  verify <n> <message>
  bench <n>                      timings and 60 s of download
  heads <n> [--max 200]          read both ends of the newest songs
  stale <n> <message>            damage the file reference, then download
  net <n> <message> cut|stall|mute  the same servers over a failing relay
with an account:
  chats                          list and number the chats
  songs <n>                      read both filters to the end
  marks [n …]                    what tells that a chat changed; all of them
                                 without a number
  sponsored <n>                  ask once, report nothing
  range, verify, bench, heads, stale, net, watch take --as account too";

/// Commands that run with either kind of session.
const EITHER: [&str; 9] = [
    "range",
    "verify",
    "bench",
    "bench-first",
    "heads",
    "stale",
    "net",
    "watch",
    "bot-watch",
];

/// Only our own words, Telegram's error names and numbers go in here.
#[derive(Debug)]
pub struct Failure(String);

impl<T: Display> From<T> for Failure {
    fn from(error: T) -> Self {
        Self(error.to_string())
    }
}

fn main() -> ExitCode {
    // A panic message may quote data.
    std::panic::set_hook(Box::new(|info| {
        if let Some(at) = info.location() {
            eprintln!("internal error at {}:{}", at.file(), at.line());
        }
    }));
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let show = args.iter().any(|a| a == "--show-names");
    args.retain(|a| a != "--show-names");
    let force = !args.iter().any(|a| a == "--no-force");
    args.retain(|a| a != "--no-force");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build();
    let result = match runtime {
        Ok(runtime) => runtime.block_on(run(&args, show, force)),
        Err(error) => Err(error.into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(Failure(message)) => {
            // The account commands speak Vietnamese.
            let account = |a: &String| a == "login" || a == "account";
            let label = if args.iter().any(account) {
                "lỗi"
            } else {
                "error"
            };
            eprintln!("{label}: {message}");
            ExitCode::FAILURE
        }
    }
}

fn number<T: std::str::FromStr>(text: &str) -> Result<T, Failure> {
    text.parse().map_err(|_| USAGE.into())
}

async fn run(args: &[String], show: bool, force: bool) -> Result<(), Failure> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut folder = Folder::find()?;
    let mut args = args.as_slice();
    if let [rest @ .., "--as", "account"] = args {
        if rest.first().is_some_and(|c| EITHER.contains(c)) {
            folder.kind = Kind::Account;
            args = rest;
        }
    }
    match args {
        ["chats"] => {
            folder.kind = Kind::Account;
            account::chats(&folder, show).await
        }
        ["songs", n] => {
            folder.kind = Kind::Account;
            account::songs(&folder, number(n)?, show).await
        }
        ["marks", wanted @ ..] => {
            folder.kind = Kind::Account;
            let wanted: Result<Vec<u32>, _> = wanted.iter().map(|n| number(n)).collect();
            account::marks(&folder, &wanted?).await
        }
        ["sponsored", n] => {
            folder.kind = Kind::Account;
            account::sponsored(&folder, number(n)?).await
        }
        ["ping"] => ping(&folder, Env::Prod).await,
        ["ping", "--env", "test"] => ping(&folder, Env::Test).await,
        ["ping", "--env", "prod"] => ping(&folder, Env::Prod).await,
        ["bot-login"] => bot_login(&folder, show).await,
        ["whoami"] => whoami(&folder, show).await,
        ["watch" | "bot-watch", seconds] => watch(&folder, number(seconds)?).await,
        ["logout"] => logout(&folder).await,
        ["bot-add"] => bot_add(&folder, show).await,
        ["bot-start"] => bot_start(&folder).await,
        ["bot-log", n] => bot_log(&folder, number(n)?, 1, force).await,
        ["bot-log", n, pts] => bot_log(&folder, number(n)?, number(pts)?, force).await,
        ["bot-topics", n] => bot_topics(&folder, number(n)?, show).await,
        ["bot-walk", n] => bot_walk(&folder, number(n)?, show).await,
        ["range", n, message, start, length] => {
            let (n, message) = (number(n)?, number(message)?);
            range(&folder, n, message, number(start)?, number(length)?).await
        }
        ["verify", n, message] => {
            let (n, message) = (number(n)?, number(message)?);
            let connection = connect(&folder)?;
            let source = source(&folder, n)?;
            let result = verify::run(&connection, source, n, message).await;
            connection.close().await;
            result
        }
        ["bench", n] => bench::bench(&folder, number(n)?).await,
        ["bench-first", n, message] => bench::first(&folder, number(n)?, number(message)?).await,
        ["heads", n] => bench::heads(&folder, number(n)?, 200).await,
        ["heads", n, "--max", max] => bench::heads(&folder, number(n)?, number(max)?).await,
        ["stale", n, message] => bench::stale(&folder, number(n)?, number(message)?).await,
        ["net", n, message, case] => net::net(&folder, number(n)?, number(message)?, case).await,
        _ => login::run(&folder, args, show).await,
    }
}

fn api_id(folder: &Folder) -> Result<i32, Failure> {
    let [id] = folder.secrets(["TG_API_ID"])?;
    id.parse().map_err(|_| "TG_API_ID is not a number".into())
}

/// The stored session of this kind.
fn session_file(folder: &Folder) -> Result<PathBuf, Failure> {
    let (name, how) = match folder.kind {
        Kind::Bot => (SESSION, "bot-login"),
        Kind::Account => (login::SESSION, "login"),
    };
    let path = folder.path(name);
    if !path.exists() {
        return Err(format!("not signed in: run {how}").into());
    }
    Ok(path)
}

/// Opens it. It reads no token.
fn connect(folder: &Folder) -> Result<Connection, Failure> {
    let api_id = api_id(folder)?;
    let session = TgSession::open_as(folder.kind, &session_file(folder)?, Env::Prod)?;
    Ok(Connection::new(session, api_id, Limits::default()))
}

/// Ids are shown by their last three digits.
fn mask(id: i64, show: bool) -> String {
    if show {
        id.to_string()
    } else {
        format!("…{:03}", id.rem_euclid(1000))
    }
}

async fn ping(folder: &Folder, env: Env) -> Result<(), Failure> {
    let api_id = api_id(folder)?;
    let session = TgSession::new(env, None, Box::new(|_| Ok(())))?;
    // Tests point this at a closed port; not in the release build.
    #[cfg(debug_assertions)]
    if let Ok(address) = std::env::var("HILODY_TG_PING_ADDR") {
        use grammers_session::Session;
        let home = session.home_dc_id()?;
        if let Some(mut dc) = session.dc_option(home)? {
            dc.ipv4 = address.parse()?;
            session.set_dc_option(&dc).await?;
        }
    }
    let connection = Connection::new(session, api_id, Limits::default());
    let started = Instant::now();
    let answer = connection.invoke(None, &f::help::GetConfig {}).await;
    connection.close().await;
    let tl::enums::Config::Config(config) = answer?;
    println!(
        "ok: datacenter {} in {} ms",
        config.this_dc,
        started.elapsed().as_millis()
    );
    Ok(())
}

async fn bot_login(folder: &Folder, show: bool) -> Result<(), Failure> {
    let [id, hash, token] = folder.secrets(["TG_API_ID", "TG_API_HASH", "TG_BOT_TOKEN"])?;
    let api_id = id.parse().map_err(|_| "TG_API_ID is not a number")?;
    let path = folder.path(SESSION);
    let open = || TgSession::open_as(Kind::Bot, &path, Env::Prod);
    // Reported here so that a locked or damaged file says why.
    drop(open()?);
    let (connection, bot) = bot::sign_in(open, api_id, hash, token, Limits::default()).await?;
    connection.close().await;
    println!("signed in: bot {}", mask(bot, show));
    Ok(())
}

async fn whoami(folder: &Folder, show: bool) -> Result<(), Failure> {
    let connection = connect(folder)?;
    let me = bot::me(&connection).await;
    connection.close().await;
    println!("signed in: bot {}", mask(me?.0, show));
    Ok(())
}

/// Holds one connection open and counts what the server pushes to it.
async fn watch(folder: &Folder, seconds: u64) -> Result<(), Failure> {
    let mut connection = connect(folder)?;
    let pushed = connection.count_updates();
    let me = bot::me(&connection).await;
    if me.is_ok() {
        tokio::time::sleep(Duration::from_secs(seconds)).await;
    }
    connection.close().await;
    me?;
    println!("{}", watched(&pushed)?);
    Ok(())
}

/// A count from a connection that was cut proves nothing, a zero least of all.
fn watched(pushed: &Pushed) -> Result<String, Failure> {
    if pushed.cut.load(Ordering::SeqCst) {
        return Err("the connection was closed: nothing was measured".into());
    }
    let updates = pushed.updates.load(Ordering::SeqCst);
    Ok(format!("updates pushed: {updates}"))
}

async fn logout(folder: &Folder) -> Result<(), Failure> {
    let connection = connect(folder)?;
    let result = connection.invoke(None, &f::auth::LogOut {}).await;
    let gone = signed_out(&result);
    if gone {
        // Removed while the session still holds its lock.
        std::fs::remove_file(folder.path(SESSION))?;
    }
    connection.close().await;
    if !gone {
        result?;
    }
    println!("signed out, session removed");
    Ok(())
}

/// Telegram ended the session, now or before: either way the file is dead.
fn signed_out<T>(answer: &Result<T, TgError>) -> bool {
    matches!(answer, Ok(_) | Err(TgError::LoginRequired(_)))
}

async fn bot_add(folder: &Folder, show: bool) -> Result<(), Failure> {
    let text = folder.text("links.txt")?;
    let connection = connect(folder)?;
    let mut channels: Channels = folder.load(CHANNELS)?.unwrap_or_default();
    let lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    let mut result = Ok(());
    for (n, line) in (1..).zip(lines) {
        let link = match links::parse(line) {
            Ok(link) => link,
            Err(LinkError::Invite) => {
                println!("{n}: refused, an invite link");
                channels.remove(&n);
                continue;
            }
            Err(LinkError::Invalid) => {
                println!("{n}: refused, not a link to a post");
                channels.remove(&n);
                continue;
            }
        };
        let form = match link.chat {
            links::Chat::Id(_) => "private post link",
            links::Chat::Username(_) => "public post link",
        };
        if n > 1 {
            tokio::time::sleep(PACE).await;
        }
        // The stored entry stays until there is an answer: a network failure
        // must not lose it.
        let holds_it = |channel| {
            let mut chat = BotChat {
                connection: &connection,
                source: Source::Channel(channel),
            };
            async move { holds(&mut chat, link.message).await }
        };
        let found = check(bot::resolve(&connection, &link.chat), holds_it).await;
        match found {
            Ok(Ok((_, false))) => {
                println!("{n}: {form}, refused: no message with this number");
                channels.remove(&n);
            }
            Ok(Ok((joined, true))) => {
                let rights = if joined.rights.is_empty() {
                    "no admin rights".into()
                } else {
                    format!("admin: {}", joined.rights.join(", "))
                };
                let kind = if joined.group { "group" } else { "channel" };
                println!("{n}: {form}, {kind}, member, {rights}");
                if show {
                    println!("   {}", clean(&joined.title));
                }
                channels.insert(
                    n,
                    StoredChannel {
                        id: joined.channel.id,
                        access_hash: joined.channel.access_hash,
                        message: link.message,
                    },
                );
            }
            Ok(Err(refused)) => {
                println!("{n}: {form}, refused: {}", reason(&refused));
                channels.remove(&n);
            }
            Err(error @ (TgError::RateLimited { .. } | TgError::LoginRequired(_))) => {
                result = Err(error.into());
                break;
            }
            Err(error) => println!("{n}: {form}, failed: {error}"),
        }
    }
    connection.close().await;
    folder.store(CHANNELS, &channels)?;
    result
}

/// The two requests a link costs, spaced like any other two.
async fn check<F>(
    resolve: impl Future<Output = Result<Result<bot::Joined, Refused>, TgError>>,
    holds: impl FnOnce(Channel) -> F,
) -> Result<Result<(bot::Joined, bool), Refused>, TgError>
where
    F: Future<Output = Result<bool, TgError>>,
{
    match resolve.await? {
        Ok(joined) => {
            tokio::time::sleep(PACE).await;
            let held = holds(joined.channel).await?;
            Ok(Ok((joined, held)))
        }
        Err(refused) => Ok(Err(refused)),
    }
}

fn reason(refused: &Refused) -> &'static str {
    match refused {
        Refused::NotMember => "the bot is not a member",
        Refused::Group => "a basic group",
        Refused::NotAChannel => "not a channel",
    }
}

/// A name a stranger chose, without what would move the terminal's cursor or
/// turn the text around.
fn clean(name: &str) -> String {
    let turns = |c| matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    name.chars()
        .filter(|&c| !c.is_control() && !turns(c))
        .collect()
}

/// From the operating system's random source.
pub fn random<const N: usize>() -> Result<[u8; N], Failure> {
    let mut bytes = [0; N];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes)
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

async fn bot_start(folder: &Folder) -> Result<(), Failure> {
    let connection = connect(folder)?;
    let result = wait_for_start(&connection).await;
    connection.close().await;
    let (user, message) = result?;
    folder.store(OWNER, &Owner { user, message })?;
    println!("got /start: message {message}. Now send music to the bot, then: bot-walk 0");
    Ok(())
}

async fn wait_for_start(connection: &Connection) -> Result<(i64, i32), Failure> {
    let username = bot::me(connection)
        .await?
        .1
        .ok_or("the bot has no username")?;
    let tl::enums::updates::State::State(mut state) =
        connection.invoke(None, &f::updates::GetState {}).await?;
    let code = hex(&random::<16>()?);
    println!("open this and press Start:\nhttps://t.me/{username}?start={code}");
    let deadline = Instant::now() + START_WAIT;
    while Instant::now() < deadline {
        tokio::time::sleep(Duration::from_secs(2)).await;
        let request = f::updates::GetDifference {
            pts: state.pts,
            pts_limit: None,
            pts_total_limit: None,
            date: state.date,
            qts: state.qts,
            qts_limit: None,
        };
        let (found, skipped) = advance(&mut state, connection.invoke(None, &request).await?);
        if skipped {
            println!("the server skipped some updates: if nothing happens, press Start again");
        }
        if let Some(owner) = bot::start_owner(&found, &code) {
            return Ok(owner);
        }
    }
    Err("no /start within 5 minutes".into())
}

/// Moves `state` past an answer: its new messages, and whether the server left
/// some out.
fn advance(
    state: &mut tl::types::updates::State,
    difference: tl::enums::updates::Difference,
) -> (Vec<tl::enums::Message>, bool) {
    use tl::enums::updates::Difference;
    match difference {
        Difference::Empty(empty) => state.date = empty.date,
        Difference::Difference(all) => {
            let tl::enums::updates::State::State(next) = all.state;
            *state = next;
            return (all.new_messages, false);
        }
        Difference::Slice(slice) => {
            let tl::enums::updates::State::State(next) = slice.intermediate_state;
            *state = next;
            return (slice.new_messages, false);
        }
        Difference::TooLong(long) => {
            state.pts = long.pts;
            return (Vec::new(), true);
        }
    }
    (Vec::new(), false)
}

/// The chat numbered `n` and the message to start looking from.
fn chat(folder: &Folder, n: u32) -> Result<(Source, i32), Failure> {
    if n == 0 {
        let owner: Owner = folder.load(OWNER)?.ok_or("run bot-start first")?;
        return Ok((Source::Owner(owner.user), owner.message));
    }
    let channels: Channels = folder.load(CHANNELS)?.ok_or("run bot-add first")?;
    let stored = channels.get(&n).ok_or("no channel with this number")?;
    let channel = Channel {
        id: stored.id,
        access_hash: stored.access_hash,
    };
    Ok((Source::Channel(channel), stored.message))
}

fn source(folder: &Folder, n: u32) -> Result<Source, Failure> {
    match folder.kind {
        Kind::Bot => Ok(chat(folder, n)?.0),
        Kind::Account => Ok(account::place(folder, n)?.source()),
    }
}

/// Longest rate limit worth sitting out, and how many of them.
const LONGEST_WAIT: u32 = 60;
const MOST_WAITS: usize = 20;

/// Requests that went through before each limit, and its seconds.
type Waits = Vec<(u32, u32)>;

/// Waits out a rate limit if it is short enough and there were not too many:
/// the same request can then be repeated, where starting over would cost more.
async fn sat_out(error: &TgError, asked: u32, waits: &mut Waits) -> bool {
    match *error {
        TgError::RateLimited { seconds } if seconds <= LONGEST_WAIT && waits.len() < MOST_WAITS => {
            waits.push((asked, seconds));
            tokio::time::sleep(Duration::from_secs(u64::from(seconds) + 1)).await;
            true
        }
        _ => false,
    }
}

struct Patient<C> {
    chat: C,
    asked: u32,
    waits: Waits,
}

impl<C: Chat> Chat for Patient<C> {
    async fn ask(&mut self, ids: &[i32]) -> Result<Vec<(i32, Answer)>, TgError> {
        loop {
            match self.chat.ask(ids).await {
                Err(error) if sat_out(&error, self.asked, &mut self.waits).await => {}
                answer => {
                    self.asked += 1;
                    return answer;
                }
            }
        }
    }
}

async fn bot_walk(folder: &Folder, n: u32, show: bool) -> Result<(), Failure> {
    let (source, hint) = chat(folder, n)?;
    let connection = connect(folder)?;
    // Asked first: a failure here must not throw a finished walk away.
    let member = match source {
        Source::Channel(channel) => bot::channel(&connection, channel).await.map(|j| j.is_ok()),
        Source::Owner(_) | Source::Group(_) => Ok(true),
    };
    let member = match member {
        Ok(member) => member,
        Err(error) => {
            connection.close().await;
            return Err(error.into());
        }
    };
    let started = Instant::now();
    let mut reader = Patient {
        chat: BotChat {
            connection: &connection,
            source,
        },
        asked: 0,
        waits: Vec::new(),
    };
    let result = walk(&mut reader, hint, PACE).await;
    connection.close().await;
    println!("rate limits (requests before, seconds): {:?}", reader.waits);
    print!("{}", report(&result?, member, started.elapsed(), show));
    Ok(())
}

async fn read_log(connection: &Connection, channel: Channel, pts: i32, force: bool) -> LogRead {
    let fetch = |pts| log::read_page(connection, channel, pts, force);
    collect(fetch, pts, PACE).await
}

fn channel_of(folder: &Folder, n: u32) -> Result<Channel, Failure> {
    match source(folder, n)? {
        Source::Channel(channel) => Ok(channel),
        _ => Err("only for channels and groups".into()),
    }
}

/// A log read from a later mark shows what changed, never the whole chat.
fn verdict(from: i32, state: State) -> String {
    match state {
        State::End if from > 1 => "changes only".into(),
        _ => format!("complete: {}", yes(state == State::End)),
    }
}

/// How far the log was read, and the error that stopped it, if any.
fn finish(read: &LogRead, from: i32) -> Result<(), Failure> {
    println!("rate limits (requests before, seconds): {:?}", read.waits);
    println!("{}, next pts {}", verdict(from, read.state), read.pts);
    read.error.clone().map_or(Ok(()), |error| Err(error.into()))
}

/// Reads a chat from its change log: a bot may ask for far more at once there.
async fn bot_log(folder: &Folder, n: u32, pts: i32, force: bool) -> Result<(), Failure> {
    let channel = channel_of(folder, n)?;
    let connection = connect(folder)?;
    let started = Instant::now();
    let read = read_log(&connection, channel, pts, force).await;
    connection.close().await;
    println!("{:.1} s in all", started.elapsed().as_secs_f32());
    print!("{}", log_text(&read.messages));
    finish(&read, pts)
}

fn log_text(messages: &BTreeMap<i32, tl::enums::Message>) -> String {
    let mut text = String::new();
    _ = writeln!(
        text,
        "messages: {}, highest id: {:?}",
        messages.len(),
        messages.keys().next_back()
    );
    let mut songs = 0;
    let mut files = BTreeSet::new();
    let mut formats = BTreeMap::<&str, u32>::new();
    let mut extensions = Vec::new();
    for message in messages.values() {
        let Some((song, document)) = bot::song(message) else {
            continue;
        };
        songs += 1;
        files.insert(document.id);
        extensions.push(song.extension);
    }
    for extension in &extensions {
        *formats.entry(bot::format_label(extension)).or_default() += 1;
    }
    _ = writeln!(text, "songs: {songs}, different files: {}", files.len());
    _ = writeln!(text, "formats: {formats:?}");
    let sizes: Vec<u32> = by_topic(messages).into_iter().map(|t| t.1).collect();
    _ = writeln!(text, "songs per topic: {sizes:?}");
    text
}

/// Each topic with songs and how many, the biggest first.
fn by_topic(messages: &BTreeMap<i32, tl::enums::Message>) -> Vec<(i32, u32)> {
    let mut topics = BTreeMap::<i32, u32>::new();
    for message in messages.values() {
        if bot::song(message).is_some() {
            *topics.entry(bot::topic(message)).or_default() += 1;
        }
    }
    let mut topics: Vec<_> = topics.into_iter().collect();
    topics.sort_by_key(|t| std::cmp::Reverse(t.1));
    topics
}

/// Titles are printed only when a map of them is given.
fn topics_text(topics: &[(i32, u32)], titles: Option<&BTreeMap<i32, String>>) -> String {
    let mut text = String::new();
    for (n, (id, songs)) in (1..).zip(topics) {
        let title = titles
            .and_then(|t| t.get(id))
            .map(|t| clean(t))
            .unwrap_or_default();
        _ = writeln!(text, "topic {n}: {songs} songs {title}");
    }
    text
}

async fn bot_topics(folder: &Folder, n: u32, show: bool) -> Result<(), Failure> {
    let channel = channel_of(folder, n)?;
    let connection = connect(folder)?;
    let read = read_log(&connection, channel, 1, true).await;
    let topics = by_topic(&read.messages);
    let ids: Vec<i32> = topics.iter().map(|t| t.0).collect();
    let titles = bot::topic_titles(&connection, channel, ids).await;
    connection.close().await;
    match &titles {
        Ok(found) => println!("topic names answered: {} of {}", found.len(), topics.len()),
        Err(error) => println!("topic names refused: {error}"),
    }
    print!(
        "{}",
        topics_text(&topics, titles.ok().filter(|_| show).as_ref())
    );
    finish(&read, 1)
}

struct LogRead {
    /// The chat by message id, as far as it was read.
    messages: BTreeMap<i32, tl::enums::Message>,
    pts: i32,
    state: State,
    waits: Waits,
    /// What stopped the reading; the pages before it are kept.
    error: Option<TgError>,
}

async fn collect<F>(mut fetch: impl FnMut(i32) -> F, pts: i32, pace: Duration) -> LogRead
where
    F: Future<Output = Result<Page, TgError>>,
{
    let mut read = LogRead {
        messages: BTreeMap::new(),
        pts,
        state: State::More,
        waits: Vec::new(),
        error: None,
    };
    let mut asked = 0;
    while read.state == State::More {
        if asked > 0 {
            tokio::time::sleep(pace).await;
        }
        let sent = Instant::now();
        match fetch(read.pts).await {
            Ok(page) => {
                asked += 1;
                println!(
                    "request {asked}: {:?}, pts {} -> {}, messages {}, edited {}, deleted {}, {:.1} s",
                    page.state,
                    read.pts,
                    page.pts,
                    page.added.len(),
                    page.edited.len(),
                    page.deleted.len(),
                    sent.elapsed().as_secs_f32()
                );
                (read.state, read.pts) = (page.state, page.pts);
                page.apply(&mut read.messages);
            }
            Err(error) if sat_out(&error, asked, &mut read.waits).await => {}
            Err(error) => {
                read.error = Some(error);
                break;
            }
        }
    }
    read
}

fn yes(complete: bool) -> &'static str {
    if complete {
        "yes"
    } else {
        "no"
    }
}

fn report(walk: &Walk, member: bool, took: Duration, show: bool) -> String {
    let mut text = String::new();
    let count = |kind| walk.songs.iter().filter(|s| s.kind == kind).count();
    _ = writeln!(
        text,
        "requests: {} ({} to find the top), {:.1} s",
        walk.requests,
        walk.top_requests,
        took.as_secs_f32()
    );
    _ = writeln!(
        text,
        "top id: {}, highest with a message: {}",
        walk.top, walk.last
    );
    _ = writeln!(
        text,
        "messages: {}, of other chats: {}, unanswered ids: {}",
        walk.messages, walk.foreign, walk.unanswered
    );
    _ = writeln!(text, "empty ids: {:?}", walk.empty);
    _ = writeln!(
        text,
        "songs: {} music, {} audio files",
        count(SongKind::Music),
        count(SongKind::File)
    );
    _ = writeln!(text, "complete: {}", yes(member && walk.complete()));
    text + &sample(&walk.songs, show)
}

/// A few songs of each format, biggest first, to choose what to verify.
fn sample(songs: &[Song], show: bool) -> String {
    let mut text = String::new();
    let mut songs: Vec<_> = songs.iter().collect();
    songs.sort_by_key(|song| std::cmp::Reverse(song.size));
    let mut shown = std::collections::BTreeMap::<&str, u32>::new();
    for song in songs {
        let format = bot::format_label(&song.extension);
        let so_far = shown.entry(format).or_default();
        if *so_far >= 3 {
            continue;
        }
        *so_far += 1;
        let kind = match song.kind {
            SongKind::Music => "music",
            SongKind::File => "file",
        };
        let name = if show {
            clean(&song.name)
        } else {
            String::new()
        };
        _ = writeln!(
            text,
            "  message {} {} {:.1} MB {kind} {name}",
            song.id,
            format,
            song.size as f64 / 1048576.0
        );
    }
    text
}

async fn range(
    folder: &Folder,
    n: u32,
    message: i32,
    start: u64,
    length: u64,
) -> Result<(), Failure> {
    let source = source(folder, n)?;
    let connection = connect(folder)?;
    let started = Instant::now();
    let result = async {
        let (song, file) = BotFile::open(&connection, source, message).await?;
        if start >= song.size {
            return Err("the start is past the end of the file".into());
        }
        let length = length.min(song.size - start);
        let dc = file.dc();
        let mut bytes = Vec::new();
        Download::new(file, Some(dc))
            .read(start, length, |part| {
                bytes.extend_from_slice(part);
                Ok(())
            })
            .await?;
        println!(
            "{} of {} bytes, sha256 {}, {} ms",
            bytes.len(),
            song.size,
            verify::digest(&bytes),
            started.elapsed().as_millis()
        );
        Ok::<_, Failure>(())
    }
    .await;
    connection.close().await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_that_is_already_dead_counts_as_signed_out() {
        assert!(signed_out(&Ok(())));
        assert!(signed_out::<()>(&Err(TgError::LoginRequired("X".into()))));
        assert!(!signed_out::<()>(&Err(TgError::Timeout)));
    }

    #[tokio::test(start_paused = true)]
    async fn a_limit_is_waited_out_and_a_failure_keeps_the_pages_before_it() {
        let page = |pts, state, deleted| Page {
            chats: Vec::new(),
            added: Vec::new(),
            edited: Vec::new(),
            deleted,
            pts,
            state,
        };
        let mut first = page(2, State::More, Vec::new());
        first.added = vec![tl::types::MessageEmpty {
            id: 7,
            peer_id: None,
        }
        .into()];
        let mut answers = vec![
            Ok(first),
            Err(TgError::RateLimited { seconds: 3 }),
            Ok(page(3, State::More, Vec::new())),
            Err(TgError::Network),
        ]
        .into_iter();
        let mut asked = Vec::new();
        let fetch = |pts| {
            asked.push(pts);
            let answer = answers.next().unwrap_or(Err(TgError::Closed));
            async move { answer }
        };
        let read = collect(fetch, 1, Duration::ZERO).await;
        assert_eq!(asked, [1, 2, 2, 3]);
        assert_eq!(read.waits, [(1, 3)]);
        assert_eq!((read.pts, read.state), (3, State::More));
        assert_eq!(read.error, Some(TgError::Network));
        assert_eq!(read.messages.keys().collect::<Vec<_>>(), [&7]);
    }

    #[tokio::test(start_paused = true)]
    async fn the_two_requests_of_a_link_are_paced() {
        let joined = bot::Joined {
            forum: false,
            restriction: None,
            channel: Channel {
                id: 1,
                access_hash: 2,
            },
            title: String::new(),
            group: false,
            rights: Vec::new(),
        };
        let started = tokio::time::Instant::now();
        let found = check(async { Ok(Ok(joined)) }, |_| async move {
            assert!(started.elapsed() >= PACE, "asked at once");
            Ok(true)
        })
        .await;
        assert!(matches!(found, Ok(Ok((_, true)))));
    }

    #[test]
    fn a_log_from_a_later_mark_is_never_called_complete() {
        assert_eq!(verdict(1, State::End), "complete: yes");
        assert_eq!(verdict(2, State::End), "changes only");
        assert_eq!(verdict(2, State::Lost), "complete: no");
    }

    #[test]
    fn a_cut_watch_is_an_error_not_a_zero() {
        let pushed = Pushed::default();
        assert!(matches!(watched(&pushed), Ok(text) if text == "updates pushed: 0"));
        pushed.cut.store(true, Ordering::SeqCst);
        assert!(watched(&pushed).is_err());
    }

    #[test]
    fn a_walk_is_reported_without_names_or_odd_extensions() {
        let song = telegram_core::walk::Song {
            id: 7,
            kind: SongKind::File,
            size: 1,
            extension: "lan".into(),
            name: "Bai hat.Lan".into(),
        };
        let walk = Walk {
            songs: vec![song],
            messages: 1,
            ..Walk::default()
        };
        let text = report(&walk, true, Duration::ZERO, false);
        assert!(text.contains("message 7 other"), "{text}");
        assert!(text.contains("complete: yes"), "{text}");
        assert!(!text.to_lowercase().contains("lan"), "{text}");
        assert!(report(&walk, true, Duration::ZERO, true).contains("Bai hat.Lan"));
    }

    #[test]
    fn skipped_updates_are_told_apart_from_none() {
        let mut state = tl::types::updates::State {
            pts: 1,
            qts: 0,
            date: 0,
            seq: 0,
            unread_count: 0,
        };
        let long = tl::types::updates::DifferenceTooLong { pts: 9 };
        assert!(advance(&mut state, long.into()).1);
        assert_eq!(state.pts, 9);
        let empty = tl::types::updates::DifferenceEmpty { date: 4, seq: 0 };
        assert!(!advance(&mut state, empty.into()).1);
        assert_eq!(state.date, 4);
    }

    #[tokio::test]
    async fn a_full_disk_is_not_blamed_on_the_session() {
        struct Bytes;
        impl telegram_core::download::FileSource for Bytes {
            async fn get(
                &mut self,
                _: Option<i32>,
                _: u64,
                limit: u64,
            ) -> Result<tl::enums::upload::File, TgError> {
                Ok(tl::types::upload::File {
                    r#type: tl::enums::storage::FileType::FileUnknown,
                    mtime: 0,
                    bytes: vec![0; limit as usize],
                }
                .into())
            }
            async fn refresh(&mut self) -> Result<(), TgError> {
                Ok(())
            }
            async fn authorize(&mut self, _: i32) -> Result<(), TgError> {
                Ok(())
            }
        }
        let mut none: [u8; 0] = [];
        let mut full = &mut none[..];
        let saved = verify::save(&mut Download::new(Bytes, None), 10, &mut full).await;
        let Err(Failure(message)) = saved else {
            panic!("nothing was written")
        };
        assert!(message.starts_with("could not write the file"), "{message}");
    }

    #[test]
    fn a_name_cannot_steer_the_terminal() {
        let name = "a\u{1b}[2J\r\n\u{202e}b\u{2066}\u{200f}c";
        assert_eq!(clean(name), "a[2Jbc");
        let songs = [Song {
            id: 1,
            kind: SongKind::File,
            size: 1,
            extension: String::new(),
            name: name.into(),
        }];
        assert!(sample(&songs, true).contains("a[2Jbc"));
        let titles = BTreeMap::from([(5, name.to_owned())]);
        assert!(topics_text(&[(5, 1)], Some(&titles)).contains("a[2Jbc"));
    }

    #[test]
    fn topic_titles_appear_only_when_given() {
        let topics = [(5, 3), (bot::GENERAL_TOPIC, 1)];
        let titles = BTreeMap::from([(5, "Secret topic".to_owned())]);
        let hidden = topics_text(&topics, None);
        assert_eq!(hidden, "topic 1: 3 songs \ntopic 2: 1 songs \n");
        assert!(topics_text(&topics, Some(&titles)).contains("Secret topic"));
        assert!(log_text(&BTreeMap::new()).contains("songs: 0"));
    }
}
