//! The account commands. Numbers, codes and passwords of real accounts are typed
//! by the person at a terminal; only the test servers' made-up ones come as
//! arguments.

use std::future::Future;
use std::io::{BufRead, IsTerminal, Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use grammers_tl_types as tl;
use grammers_tl_types::functions as f;
use telegram_core::bot::wipe;
use telegram_core::connection::{Connection, Limits};
use telegram_core::login::Login;
use telegram_core::session::TgSession;
use telegram_core::{Env, Kind};
use tokio::signal::unix::{signal, SignalKind};
use tokio::sync::oneshot;

use crate::config::Folder;
use crate::dialog::{sign_in, unseen, vietnamese, without_newline, Ask, Terminal, LEFT_OPEN};
use crate::{account, api_id, clean, mask, signed_out, Failure, USAGE};

pub const SESSION: &str = "session.json";

pub const COMMANDS: &str = "
  login [--qr]                   sign an account in, typed at the terminal
  login --env test [--qr --number YYYY | --phone P --code C]
  test-login [--no-account]      every sign-in case, on the test servers
  whoami|logout --as account [--env test --number YYYY]
  ping --env test --dc <1-3>";

/// `99966XYYYY`, the numbers the test servers answer to: the datacenter and the
/// last four digits.
pub fn test_number(phone: &str) -> Option<(i32, &str)> {
    let rest = phone.strip_prefix("99966")?;
    let fine = rest.len() == 5 && rest.bytes().all(|b| b.is_ascii_digit());
    let dc = fine.then(|| rest[..1].parse().ok())??;
    (1..=3).contains(&dc).then(|| (dc, &rest[1..]))
}

pub fn session_path(folder: &Folder, env: Env, number: &str) -> Result<PathBuf, Failure> {
    match env {
        Env::Prod => Ok(folder.path(SESSION)),
        Env::Test if number.len() == 4 && number.bytes().all(|b| b.is_ascii_digit()) => {
            Ok(folder.path(&format!("session-test-{number}.json")))
        }
        Env::Test => Err("thêm --number là bốn số cuối của số thử".into()),
    }
}

/// The values of the options; anything else is refused.
#[derive(Default)]
struct Options<'a> {
    test: bool,
    qr: bool,
    account: bool,
    number: Option<&'a str>,
    phone: Option<&'a str>,
    code: Option<&'a str>,
    dc: Option<&'a str>,
}

fn options<'a>(args: &[&'a str]) -> Result<Options<'a>, Failure> {
    let mut found = Options::default();
    let mut args = args.iter();
    while let Some(&name) = args.next() {
        match name {
            "--qr" => found.qr = true,
            _ => {
                let &value = args.next().ok_or(USAGE)?;
                match (name, value) {
                    ("--env", "test") => found.test = true,
                    ("--env", "prod") => found.test = false,
                    ("--as", "account") => found.account = true,
                    ("--number", _) => found.number = Some(value),
                    ("--phone", _) => found.phone = Some(value),
                    ("--code", _) => found.code = Some(value),
                    ("--dc", _) => found.dc = Some(value),
                    _ => return Err(USAGE.into()),
                }
            }
        }
    }
    Ok(found)
}

pub async fn run(folder: &Folder, args: &[&str], show: bool) -> Result<(), Failure> {
    let Some((&command, rest)) = args.split_first() else {
        return Err(format!("{USAGE}{COMMANDS}").into());
    };
    let options = match command {
        "test-login" => Options::default(),
        _ => options(rest)?,
    };
    let env = if options.test { Env::Test } else { Env::Prod };
    match command {
        "login" => login(folder, env, &options, show).await,
        "test-login" if rest.is_empty() => crate::test_login::run(folder, true).await,
        "test-login" if rest == ["--no-account"] => crate::test_login::run(folder, false).await,
        "whoami" if options.account => {
            let path = session_path(folder, env, options.number.unwrap_or_default())?;
            let connection = open(folder, &path, env)?;
            let me = me(&connection).await;
            connection.close().await;
            let (id, name) = me?;
            println!("signed in: account {}", mask(id, show));
            if show {
                println!("   {}", clean(&name));
            }
            Ok(())
        }
        "logout" if options.account => {
            let path = session_path(folder, env, options.number.unwrap_or_default())?;
            if !path.exists() {
                return Err("chưa đăng nhập, không có gì để đăng xuất".into());
            }
            let connection = open(folder, &path, env)?;
            let result = connection.invoke(None, &f::auth::LogOut {}).await;
            let gone = signed_out(&result);
            if gone {
                // Before the session file: while that is there, a failed
                // cleanup can be run again.
                if env == Env::Prod {
                    account::forget(folder)?;
                }
                // Removed while the session still holds its lock.
                std::fs::remove_file(&path)?;
            }
            connection.close().await;
            if let Err(error) = result {
                if !gone {
                    println!("{LEFT_OPEN}");
                    println!("Hoặc chạy lại lệnh này khi có mạng.");
                    let error = vietnamese(&error.into());
                    return Err(format!("chưa đăng xuất được: {error}").into());
                }
            }
            println!("Đã đăng xuất, đã xoá file phiên.");
            Ok(())
        }
        "ping" if options.test => {
            let dc = crate::number(options.dc.ok_or(USAGE)?)?;
            let ms = ping(folder, dc).await?;
            println!("ok: test datacenter {dc} in {ms} ms");
            Ok(())
        }
        _ => Err(format!("{USAGE}{COMMANDS}").into()),
    }
}

pub async fn ping(folder: &Folder, dc: i32) -> Result<u128, Failure> {
    let session = TgSession::new(Env::Test, None, Box::new(|_| Ok(())))?;
    let connection = Connection::new(session, api_id(folder)?, Limits::default());
    let started = std::time::Instant::now();
    let answer = connection.invoke(Some(dc), &f::help::GetConfig {}).await;
    let ms = started.elapsed().as_millis();
    connection.close().await;
    let tl::enums::Config::Config(config) = answer?;
    if config.this_dc != dc || !config.test_mode {
        return Err("another datacenter answered".into());
    }
    Ok(ms)
}

pub fn open(folder: &Folder, path: &std::path::Path, env: Env) -> Result<Connection, Failure> {
    let api_id = api_id(folder)?;
    if !path.exists() {
        return Err("not signed in: run login".into());
    }
    let session = TgSession::open_as(Kind::Account, path, env)?;
    Ok(Connection::new(session, api_id, Limits::default()))
}

/// The account's id and name.
pub async fn me(connection: &Connection) -> Result<(i64, String), Failure> {
    let request = f::users::GetUsers {
        id: vec![tl::enums::InputUser::UserSelf],
    };
    match connection.invoke(None, &request).await?.into_iter().next() {
        Some(tl::enums::User::User(user)) => {
            let name = [user.first_name, user.last_name];
            let name: Vec<_> = name.into_iter().flatten().collect();
            Ok((user.id, name.join(" ")))
        }
        _ => Err("no user in the answer".into()),
    }
}

pub async fn new_login(
    folder: &Folder,
    path: &std::path::Path,
    env: Env,
) -> Result<Login, Failure> {
    let [id, hash] = folder.secrets(["TG_API_ID", "TG_API_HASH"])?;
    let id = id.parse().map_err(|_| "TG_API_ID is not a number")?;
    let login = Login::new(path, env, id, hash, Limits::default(), Vec::new()).await;
    Ok(login.map_err(|error| vietnamese(&error))?)
}

async fn login(
    folder: &Folder,
    env: Env,
    options: &Options<'_>,
    show: bool,
) -> Result<(), Failure> {
    // Arguments stay in the shell history: made-up test values only.
    if env == Env::Prod && (options.phone.or(options.code).or(options.number)).is_some() {
        return Err("số và mã phải gõ tay, không đưa vào dòng lệnh".into());
    }
    let number = match (env, options.phone) {
        (Env::Prod, _) => "",
        (Env::Test, Some(phone)) => test_number(phone).ok_or("chỉ nhận số thử 99966XYYYY")?.1,
        (Env::Test, None) if options.qr => options.number.unwrap_or_default(),
        (Env::Test, None) => return Err("thêm --phone và --code, hoặc --qr".into()),
    };
    if env == Env::Prod && !std::io::stdin().is_terminal() {
        return Err("hãy tự chạy lệnh này trong terminal".into());
    }
    let path = session_path(folder, env, number)?;
    // From here on a stop is caught, to sign out before leaving.
    let stop = stopped()?;
    let mut term = Tty::new()?;
    let login = new_login(folder, &path, env).await?;
    if env == Env::Prod {
        println!("Hãy dùng tài khoản phụ, đừng dùng tài khoản chính.");
        println!("Đang kết nối Telegram...");
    }
    let ask = Ask {
        env,
        qr: options.qr,
        phone: options.phone,
        code: options.code,
    };
    let (user, name) = sign_in(login, &mut term, &ask, stop).await?;
    println!("Đã đăng nhập: tài khoản {}", mask(user, show));
    if show {
        println!("   {}", clean(&name));
    }
    let test = match env {
        Env::Prod => String::new(),
        Env::Test => format!(" --env test --number {number}"),
    };
    println!("Phiên nằm ở {}", path.display());
    println!("Đăng xuất: tool/tg logout --as account{test}");
    Ok(())
}

/// Resolves on Ctrl+C, or when the terminal window is closed.
fn stopped() -> std::io::Result<impl Future<Output = ()>> {
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut hangup = signal(SignalKind::hangup())?;
    Ok(async move {
        tokio::select! {
            _ = interrupt.recv() => {}
            _ = hangup.recv() => {}
        }
    })
}

/// A closed terminal refuses every write: that must not end the command before
/// it has signed out, as a panicking `println!` would.
fn print(text: &str) {
    let mut out = std::io::stdout();
    let _ = out.write_all(text.as_bytes()).and_then(|()| out.flush());
}

fn stty(args: &[&str]) -> Result<String, Failure> {
    // `output` alone would give it no terminal to work on.
    let done = Command::new("stty")
        .args(args)
        .stdin(Stdio::inherit())
        .output()?;
    if !done.status.success() {
        return Err("không chỉnh được terminal: gõ lệnh reset rồi chạy lại".into());
    }
    Ok(String::from_utf8_lossy(&done.stdout).trim().to_owned())
}

/// The terminal's settings as they were before the first question, put back
/// when dropped, however the command ends.
struct Saved<S: FnMut(&[&str]) -> Result<String, Failure>> {
    stty: S,
    state: String,
}

impl<S: FnMut(&[&str]) -> Result<String, Failure>> Saved<S> {
    fn new(mut stty: S) -> Result<Self, Failure> {
        let state = stty(&["-g"])?;
        Ok(Self { stty, state })
    }

    fn set(&mut self, args: &[&str]) -> Result<(), Failure> {
        (self.stty)(args).map(drop)
    }

    /// Ctrl+C reaches `stty` too: a failed one is run once more.
    fn restore(&mut self) -> Result<(), Failure> {
        let state = [self.state.as_str()];
        (self.stty)(&state)
            .or_else(|_| (self.stty)(&state))
            .map(drop)
    }
}

impl<S: FnMut(&[&str]) -> Result<String, Failure>> Drop for Saved<S> {
    fn drop(&mut self) {
        // Nothing left to do if it fails twice.
        let _ = self.restore();
    }
}

type Stty = Saved<fn(&[&str]) -> Result<String, Failure>>;

/// `None` without a terminal: nothing to change, nothing to type.
struct Tty(Option<Stty>);

impl Tty {
    fn new() -> Result<Self, Failure> {
        let terminal = std::io::stdin().is_terminal();
        Ok(Self(
            terminal
                .then(|| Saved::new(stty as fn(&[&str]) -> _))
                .transpose()?,
        ))
    }
}

impl Terminal for Tty {
    fn discard(&mut self) -> Result<(), Failure> {
        let Some(saved) = &mut self.0 else {
            return Ok(());
        };
        // Out of line mode, what is waiting can be read without blocking.
        saved.set(&["-icanon", "min", "0", "time", "0"])?;
        let mut keys = [0; 256];
        let drained = loop {
            match std::io::stdin().lock().read(&mut keys) {
                Ok(0) => break Ok(()),
                Ok(_) => {}
                Err(error) => break Err(error),
            }
        };
        keys.fill(0);
        saved.restore()?;
        Ok(drained?)
    }

    async fn line(&mut self, prompt: &str) -> Result<String, Failure> {
        let Some(saved) = &mut self.0 else {
            return Err("hãy tự chạy lệnh này trong terminal".into());
        };
        hidden(saved, prompt).await
    }

    fn colour(&self) -> bool {
        std::io::stdout().is_terminal()
            && std::env::var_os("NO_COLOR").is_none()
            && std::env::var_os("TERM").is_some_and(|term| term != "dumb")
    }

    fn say(&mut self, text: &str) {
        print(&format!("{text}\n"));
    }
}

/// A line typed without showing it.
async fn hidden(saved: &mut Stty, prompt: &str) -> Result<String, Failure> {
    print(&format!("{prompt}: "));
    let echo = |on| match on {
        true => saved.restore(),
        false => saved.set(&["-echo"]),
    };
    let typed = unseen(echo, async {
        // Its own thread: a blocked read must not keep Ctrl+C waiting.
        let (send, receive) = oneshot::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            let read = std::io::stdin().lock().read_line(&mut line);
            if let Err(Ok((_, mut line))) = send.send(read.map(|read| (read, line))) {
                wipe(&mut line);
            }
        });
        match receive.await {
            Ok(Ok((0, _))) | Err(_) => Err("không đọc được bàn phím".into()),
            Ok(Ok((_, mut line))) => {
                let typed = without_newline(&line).to_owned();
                wipe(&mut line);
                Ok(typed)
            }
            Ok(Err(error)) => Err(error.into()),
        }
    })
    .await;
    print("\n");
    typed
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_terminal_gets_its_saved_state_back_even_if_stty_fails_once() {
        for (failures, restores) in [(0, 1), (1, 2), (5, 2)] {
            let mut left = failures;
            let mut calls = Vec::new();
            let fake = |args: &[&str]| {
                calls.push(args.join(" "));
                match args {
                    ["-g"] => Ok("as-it-was".into()),
                    ["as-it-was"] if left > 0 => {
                        left -= 1;
                        Err("broken".into())
                    }
                    _ => Ok(String::new()),
                }
            };
            let mut saved = Saved::new(fake).unwrap();
            saved.set(&["-echo"]).unwrap();
            drop(saved);
            assert_eq!(calls[..2], ["-g", "-echo"]);
            assert_eq!(calls[2..], vec!["as-it-was"; restores], "{failures}");
        }
    }

    const ON_A_TERMINAL: &str = "login::tests::on_a_terminal";

    /// Run by the test below, inside a terminal of its own.
    #[test]
    #[ignore = "needs a terminal"]
    fn on_a_terminal() {
        let before = stty(&["-g"]).unwrap();
        let mut broken = true;
        let mut saved = Saved::new(|args: &[&str]| {
            if args == [before.as_str()] && std::mem::take(&mut broken) {
                return Err("broken".into());
            }
            stty(args)
        })
        .unwrap();
        saved.set(&["-echo", "-icanon", "min", "0"]).unwrap();
        assert_ne!(stty(&["-g"]).unwrap(), before);
        drop(saved);
        assert_eq!(stty(&["-g"]).unwrap(), before);
    }

    #[tokio::test]
    async fn closing_the_window_stops_like_ctrl_c() {
        let stop = stopped().unwrap();
        // Uncaught, this ends the test run itself.
        let id = std::process::id().to_string();
        let sent = Command::new("kill").args(["-HUP", &id]).status().unwrap();
        assert!(sent.success());
        let waited = tokio::time::timeout(std::time::Duration::from_secs(5), stop).await;
        assert!(waited.is_ok());
    }

    const TO_A_CLOSED_SCREEN: &str = "login::tests::to_a_closed_screen";

    /// Run by the test below: says something once its screen is gone.
    #[test]
    #[ignore = "needs its output closed"]
    fn to_a_closed_screen() {
        let folder = PathBuf::from(std::env::var_os("TG_CLOSED_SCREEN").unwrap());
        while !folder.join("closed").exists() {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        Tty(None).say("nobody reads this");
        std::fs::write(folder.join("said"), "").unwrap();
    }

    #[test]
    fn a_closed_screen_does_not_stop_the_command() {
        let folder = std::env::temp_dir().join(format!("tg-probe-screen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir(&folder).unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", TO_A_CLOSED_SCREEN, "--ignored", "--nocapture"])
            .env("TG_CLOSED_SCREEN", &folder)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        // The harness has said what it says before the test: then hang up.
        let mut out = std::io::BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        while !line.starts_with("running") {
            line.clear();
            assert_ne!(out.read_line(&mut line).unwrap(), 0);
        }
        drop(out);
        std::fs::write(folder.join("closed"), "").unwrap();
        child.wait().unwrap();
        let said = folder.join("said").exists();
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(said);
    }

    #[test]
    fn a_real_terminal_is_left_as_it_was() {
        let exe = std::env::current_exe().unwrap();
        let inner = format!("'{}' --exact {ON_A_TERMINAL} --ignored", exe.display());
        let output = Command::new("script")
            .args(["-qec", &inner, "/dev/null"])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{text}");
        assert!(text.contains("1 passed"), "{text}");
    }

    #[test]
    fn only_test_numbers_pass_as_arguments() {
        assert_eq!(test_number("9996621234"), Some((2, "1234")));
        for other in [
            "9996641234",
            "999662123",
            "99966212345",
            "84901234567",
            "99966",
        ] {
            assert_eq!(test_number(other), None, "{other}");
        }
    }
}
