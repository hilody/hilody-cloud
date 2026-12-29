//! A stand-in Telegram server for one preset key: enough of MTProto 2.0 to
//! answer the requests of a test.

use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, SocketAddrV4, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use grammers_crypto::{aes, AuthKey};
use grammers_tl_types::{self as tl, Identifiable, Serializable};
use sha2::{Digest, Sha256};

pub enum Act {
    Answer(Vec<u8>),
    /// An answer, then an update nobody asked for.
    AnswerThenPush(Vec<u8>, Vec<u8>),
    /// No answer, on a connection that still answers pings.
    Silent,
    /// No answer, and none to any later ping on this connection: a dead link.
    Mute,
    /// Sent as it is, not as the result of a call.
    Raw(Vec<u8>),
    HangUp,
    /// An answer of another session: the network library panics on it.
    Panic,
}

/// Gets the method id and the request without its wrapper.
type Reply = dyn Fn(u32, &[u8]) -> Act + Send + Sync;

const CONTAINER: u32 = 0x73f1_f8dc;
const RPC_RESULT: u32 = 0xf35c_6d01;

pub fn serve(
    key: [u8; 256],
    reply: impl Fn(u32, &[u8]) -> Act + Send + Sync + 'static,
) -> SocketAddrV4 {
    serve_counted(key, reply).0
}

/// [`serve`], also counting the connections taken.
pub fn serve_counted(
    key: [u8; 256],
    reply: impl Fn(u32, &[u8]) -> Act + Send + Sync + 'static,
) -> (SocketAddrV4, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let SocketAddr::V4(address) = listener.local_addr().unwrap() else {
        unreachable!("bound to IPv4")
    };
    let reply: Arc<Reply> = Arc::new(reply);
    let taken = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&taken);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            count.fetch_add(1, Ordering::SeqCst);
            let reply = Arc::clone(&reply);
            std::thread::spawn(move || client(stream.unwrap(), key, &*reply));
        }
    });
    (address, taken)
}

pub fn config() -> Vec<u8> {
    let config: tl::enums::Config = tl::types::Config {
        default_p2p_contacts: false,
        preload_featured_stickers: false,
        revoke_pm_inbox: false,
        blocked_mode: false,
        force_try_ipv6: false,
        date: 0,
        expires: 0,
        test_mode: true,
        this_dc: 2,
        dc_options: Vec::new(),
        dc_txt_domain_name: String::new(),
        chat_size_max: 0,
        megagroup_size_max: 0,
        forwarded_count_max: 0,
        online_update_period_ms: 0,
        offline_blur_timeout_ms: 0,
        offline_idle_timeout_ms: 0,
        online_cloud_timeout_ms: 0,
        notify_cloud_delay_ms: 0,
        notify_default_delay_ms: 0,
        push_chat_period_ms: 0,
        push_chat_limit: 0,
        edit_time_limit: 0,
        revoke_time_limit: 0,
        revoke_pm_time_limit: 0,
        rating_e_decay: 0,
        stickers_recent_limit: 0,
        channels_read_media_period: 0,
        tmp_sessions: None,
        call_receive_timeout_ms: 0,
        call_ring_timeout_ms: 0,
        call_connect_timeout_ms: 0,
        call_packet_timeout_ms: 0,
        me_url_prefix: String::new(),
        autoupdate_url_prefix: None,
        gif_search_username: None,
        venue_search_username: None,
        img_search_username: None,
        static_maps_provider: None,
        caption_length_max: 0,
        message_length_max: 0,
        webfile_dc_id: 0,
        suggested_lang_code: None,
        lang_pack_version: None,
        base_lang_pack_version: None,
        reactions_default: None,
        autologin_token: None,
    }
    .into();
    config.to_bytes()
}

fn word(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes[..4].try_into().unwrap())
}

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0, |crc, &byte| {
        (0..8).fold(crc ^ u32::from(byte), |c, _| {
            (c >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(c & 1))
        })
    })
}

/// Key and vector of one message; `x` is 0 from the client, 8 to it.
fn keys(key: &[u8; 256], msg_key: &[u8], x: usize) -> ([u8; 32], [u8; 32]) {
    let a = Sha256::digest([msg_key, &key[x..x + 36]].concat());
    let b = Sha256::digest([&key[40 + x..76 + x], msg_key].concat());
    let mix = |a: &[u8], b: &[u8]| {
        let mut out = [0; 32];
        out[..8].copy_from_slice(&a[..8]);
        out[8..24].copy_from_slice(&b[8..24]);
        out[24..].copy_from_slice(&a[24..]);
        out
    };
    (mix(&a, &b), mix(&b, &a))
}

fn frame(stream: &mut TcpStream) -> std::io::Result<Vec<u8>> {
    let mut length = [0; 4];
    stream.read_exact(&mut length)?;
    let mut rest = vec![0; u32::from_le_bytes(length) as usize - 4];
    stream.read_exact(&mut rest)?;
    // Sequence number, payload, checksum.
    Ok(rest[4..rest.len() - 4].to_vec())
}

fn client(mut stream: TcpStream, key: [u8; 256], reply: &Reply) {
    let key_id = AuthKey::from_bytes(key).key_id();
    let mut sent = 0u32;
    let mut muted = false;
    while let Ok(packet) = frame(&mut stream) {
        let (key_part, iv) = keys(&key, &packet[8..24], 0);
        let mut plain = packet[24..].to_vec();
        aes::ige_decrypt(&mut plain, &key_part, &iv);
        // salt, session, then one message or a container of them
        let session = plain[..16].to_vec();
        let message = |at: usize| {
            let length = word(&plain[at + 12..]) as usize;
            (&plain[at..at + 8], &plain[at + 16..at + 16 + length])
        };
        let mut messages = vec![message(16)];
        if word(messages[0].1) == CONTAINER {
            let count = word(&messages[0].1[4..]);
            let mut at = 16 + 16 + 8;
            messages = (0..count)
                .map(|_| {
                    let found = message(at);
                    at += 16 + found.1.len();
                    found
                })
                .collect();
        }
        for (id, mut body) in messages {
            let act = if word(body)
                == tl::functions::InvokeWithLayer::<tl::functions::help::GetConfig>::CONSTRUCTOR_ID
            {
                Act::Answer(config())
            } else {
                if word(body)
                    == tl::functions::InvokeWithoutUpdates::<tl::functions::help::GetConfig>::CONSTRUCTOR_ID
                {
                    body = &body[4..];
                }
                match word(body) {
                    // `ping`, answered by `pong`: its message id and the ping's.
                    0x7abe_77ec if !muted => {
                        let pong = 0x3477_73c5_u32.to_le_bytes();
                        Act::Raw([&pong[..], id, &body[4..12]].concat())
                    }
                    // Acknowledgements and the library's own pings are not
                    // requests.
                    0x62d6_b459 | 0xf342_7b8c | 0x7abe_77ec => continue,
                    method => reply(method, body),
                }
            };
            let mut wrong = false;
            let rpc = |result: Vec<u8>| [&RPC_RESULT.to_le_bytes(), id, &result].concat();
            let (answer, pushed) = match act {
                Act::Panic => {
                    wrong = true;
                    (rpc(config()), None)
                }
                Act::Answer(result) => (rpc(result), None),
                Act::AnswerThenPush(result, update) => (rpc(result), Some(update)),
                Act::Raw(answer) => (answer, None),
                Act::Silent => continue,
                Act::Mute => {
                    muted = true;
                    continue;
                }
                Act::HangUp => {
                    let _ = stream.shutdown(Shutdown::Both);
                    return;
                }
            };
            // The last number of an answer is 1, of an update 3.
            for (body, kind) in std::iter::once((answer, 1)).chain(pushed.map(|p| (p, 3))) {
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_secs();
                let msg_id = (now << 32) | (u64::from(sent) * 4 + kind);
                let mut out = session.clone();
                if wrong {
                    out[8] ^= 1;
                }
                out.extend(msg_id.to_le_bytes());
                out.extend((sent * 2 + 1).to_le_bytes());
                out.extend((body.len() as u32).to_le_bytes());
                out.extend(body);
                out.resize((out.len() + 12).next_multiple_of(16), 0);
                let large = Sha256::digest([&key[96..128], &out[..]].concat());
                let msg_key = &large[8..24];
                let (key_part, iv) = keys(&key, msg_key, 8);
                aes::ige_encrypt(&mut out, &key_part, &iv);
                let payload = [&key_id[..], msg_key, &out].concat();
                let mut packet = (payload.len() as u32 + 12).to_le_bytes().to_vec();
                packet.extend(sent.to_le_bytes());
                packet.extend(payload);
                packet.extend(crc32(&packet).to_le_bytes());
                sent += 1;
                if stream.write_all(&packet).is_err() {
                    return;
                }
            }
        }
    }
}
