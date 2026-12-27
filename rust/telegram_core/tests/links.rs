#![allow(clippy::unwrap_used)]

use telegram_core::links::{parse, Chat, Link, LinkError};

fn id(message: i32) -> Link {
    Link {
        chat: Chat::Id(1234567890),
        message,
    }
}

fn name(message: i32) -> Link {
    Link {
        chat: Chat::Username("some_channel".into()),
        message,
    }
}

#[test]
fn every_kind_of_post_link_is_read() {
    for (text, link) in [
        ("https://t.me/c/1234567890/42", id(42)),
        ("t.me/c/1234567890/7/42?single", id(42)),
        ("https://telegram.me/c/1234567890/42", id(42)),
        ("www.t.me/some_channel/42", name(42)),
        (" http://t.me/c/1234567890/42/ \n", id(42)),
        ("tg://privatepost?channel=1234567890&post=42", id(42)),
        ("https://t.me/some_channel/42", name(42)),
        ("https://t.me/some_channel/7/42?comment=9", name(42)),
        ("tg://resolve?domain=some_channel&post=42&single", name(42)),
    ] {
        assert_eq!(parse(text), Ok(link), "{text}");
    }
}

#[test]
fn invites_are_refused_as_invites() {
    for text in [
        "https://t.me/+AbCdEf123",
        "t.me/joinchat/AbCdEf123",
        "tg://join?invite=AbCdEf123",
    ] {
        assert_eq!(parse(text), Err(LinkError::Invite), "{text}");
    }
}

#[test]
fn broken_links_are_refused() {
    for text in [
        "",
        "hello",
        "https://example.com/c/1/2",
        "https://t.me/some_channel",
        "https://t.me/c/1234567890",
        "https://t.me/c/abc/42",
        "https://t.me/c/-5/42",
        "https://t.me/c/1234567890/0",
        "https://t.me/c/1234567890/99999999999",
        "https://t.me/ab/42",
        "tg://resolve?domain=some_channel",
        "tg://settings?x=1",
    ] {
        assert_eq!(parse(text), Err(LinkError::Invalid), "{text}");
    }
}
