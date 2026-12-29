//! Three stand-in datacenters, each with its own key, answering from a script.
#![allow(dead_code, clippy::unwrap_used)]

use std::collections::HashMap;
use std::net::SocketAddrV4;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use grammers_session::types::DcOption;
use grammers_tl_types::{self as tl, functions as f, Identifiable, Serializable};
use telegram_core::connection::Limits;
use telegram_core::login::Login;
use telegram_core::Env;

use super::server::{config, serve, Act};
use super::TempDir;

pub const HASH: &str = "feedfacefeedface";

#[derive(Clone)]
enum Reply {
    Answer(Vec<u8>),
    Push(Vec<u8>, Vec<u8>),
    Silent,
    Held,
    HangUp,
    Panic,
}

/// The calls seen, and what answers each method: the last answer repeats.
#[derive(Default)]
struct Script {
    /// Datacenter and method.
    calls: Vec<(i32, u32)>,
    /// The newest request of each method.
    sent: HashMap<u32, Vec<u8>>,
    answers: HashMap<u32, Vec<Reply>>,
}

pub struct Server {
    script: Arc<Mutex<Script>>,
    dcs: Vec<(i32, SocketAddrV4, [u8; 256])>,
}

impl Server {
    pub fn new() -> Self {
        let script: Arc<Mutex<Script>> = Arc::default();
        let dcs = (1..=3)
            .map(|dc| {
                let key = [dc as u8 + 6; 256];
                let seen = Arc::clone(&script);
                let address = serve(key, move |method, body| {
                    let mut script = seen.lock().unwrap();
                    script.calls.push((dc, method));
                    script.sent.insert(method, body.to_vec());
                    if refused_for_zero(method, body) {
                        return Act::Answer(rpc_error("CHANNEL_INVALID").unwrap());
                    }
                    let Some(queue) = script.answers.get_mut(&method) else {
                        // Asked before the first request of a datacenter.
                        if method == f::help::GetConfig::CONSTRUCTOR_ID {
                            return Act::Answer(config());
                        }
                        return Act::Mute;
                    };
                    let reply = if queue.len() > 1 {
                        queue.remove(0)
                    } else {
                        queue[0].clone()
                    };
                    match reply {
                        Reply::Answer(bytes) => Act::Answer(bytes),
                        Reply::Push(bytes, update) => Act::AnswerThenPush(bytes, update),
                        Reply::Silent => Act::Mute,
                        Reply::Held => Act::Silent,
                        Reply::HangUp => Act::HangUp,
                        Reply::Panic => Act::Panic,
                    }
                });
                (dc, address, key)
            })
            .collect();
        Self { script, dcs }
    }

    fn push(&self, method: u32, reply: Reply) {
        let mut script = self.script.lock().unwrap();
        script.answers.entry(method).or_default().push(reply);
    }

    /// Leaves the request unanswered on a connection that still answers pings.
    pub fn hold(&self, method: u32) {
        self.push(method, Reply::Held);
    }

    /// `None` leaves the request unanswered, as on a dead link.
    pub fn on(&self, method: u32, answer: Option<Vec<u8>>) {
        self.push(method, answer.map_or(Reply::Silent, Reply::Answer));
    }

    /// Answers, then pushes `update`.
    pub fn on_then_push(&self, method: u32, answer: Vec<u8>, update: Vec<u8>) {
        self.push(method, Reply::Push(answer, update));
    }

    pub fn hang_up(&self, method: u32) {
        self.push(method, Reply::HangUp);
    }

    pub fn panic(&self, method: u32) {
        self.push(method, Reply::Panic);
    }

    pub fn count(&self, method: u32) -> usize {
        let script = self.script.lock().unwrap();
        script.calls.iter().filter(|c| c.1 == method).count()
    }

    /// The newest request of `method`, as it was sent.
    pub fn sent(&self, method: u32) -> Vec<u8> {
        self.script.lock().unwrap().sent[&method].clone()
    }

    /// The datacenter and method of every request, in order.
    pub fn calls(&self) -> Vec<(i32, u32)> {
        self.script.lock().unwrap().calls.clone()
    }

    /// The three datacenters, keys preset.
    pub fn dcs(&self) -> Vec<DcOption> {
        self.dcs
            .iter()
            .map(|&(id, ipv4, key)| DcOption {
                id,
                ipv4,
                ipv6: "[::1]:1".parse().unwrap(),
                auth_key: Some(key),
            })
            .collect()
    }

    pub async fn login(&self, dir: &TempDir) -> Login {
        let limits = Limits {
            request: Duration::from_millis(500),
            total: Duration::from_millis(1500),
            ..Limits::default()
        };
        self.login_with(dir, limits).await
    }

    pub async fn login_with(&self, dir: &TempDir, limits: Limits) -> Login {
        let dcs = self.dcs();
        let path = dir.join("session.json");
        Login::new(&path, Env::Test, 1, HASH.into(), limits, dcs)
            .await
            .unwrap()
    }
}

/// As measured on Telegram: of a channel named with a hash of zero, only
/// `getChannels` for that one channel is answered.
fn refused_for_zero(method: u32, body: &[u8]) -> bool {
    // `inputChannel`: its constructor, the id, the hash.
    let input = 0xf35a_ec28_u32.to_le_bytes();
    let hashes: Vec<&[u8]> = body
        .windows(20)
        .filter(|w| w.starts_with(&input))
        .map(|w| &w[12..])
        .collect();
    let zero = hashes.iter().any(|hash| *hash == [0; 8]);
    match method {
        f::channels::GetChannels::CONSTRUCTOR_ID => zero && hashes.len() > 1,
        f::channels::GetFullChannel::CONSTRUCTOR_ID
        | f::channels::GetMessages::CONSTRUCTOR_ID
        | f::updates::GetChannelDifference::CONSTRUCTOR_ID => zero,
        _ => false,
    }
}

pub fn rpc_error(name: &str) -> Option<Vec<u8>> {
    rpc_error_of(400, name)
}

pub fn rpc_error_of(code: i32, name: &str) -> Option<Vec<u8>> {
    let mut bytes = 0x2144_ca19u32.to_le_bytes().to_vec();
    bytes.extend(code.to_le_bytes());
    bytes.extend(name.to_owned().to_bytes());
    Some(bytes)
}

fn sent(kind: tl::enums::auth::SentCodeType, wait: i32) -> tl::types::auth::SentCode {
    tl::types::auth::SentCode {
        r#type: kind,
        phone_code_hash: "codehash".into(),
        next_type: Some(tl::enums::auth::CodeType::Sms),
        timeout: Some(wait),
    }
}

/// A code sent to the app, another one allowed after `wait` seconds.
pub fn code_sent_after(wait: i32) -> Option<Vec<u8>> {
    let code = sent(tl::types::auth::SentCodeTypeApp { length: 5 }.into(), wait);
    Some(tl::enums::auth::SentCode::Code(code).to_bytes())
}

pub fn signed_in() -> Option<Vec<u8>> {
    use grammers_tl_types::Deserializable;
    // flags, flags2, id
    let mut bytes = [0u32.to_le_bytes(), 0u32.to_le_bytes()].concat();
    bytes.extend(77i64.to_le_bytes());
    let user = tl::types::User::from_bytes(&bytes).unwrap();
    let done: tl::enums::auth::Authorization = tl::types::auth::Authorization {
        setup_password_required: false,
        otherwise_relogin_days: None,
        tmp_sessions: None,
        future_auth_token: None,
        user: user.into(),
    }
    .into();
    Some(done.to_bytes())
}
