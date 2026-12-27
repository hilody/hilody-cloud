//! Links to one message, as people copy them from Telegram.

use std::fmt;

#[derive(Clone, PartialEq, Eq)]
pub enum Chat {
    /// A private channel: the link carries its id, never an access hash.
    Id(i64),
    Username(String),
}

/// A link names a channel: only its form is printed.
impl fmt::Debug for Chat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Id(_) => "Id",
            Self::Username(_) => "Username",
        })
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Link {
    pub chat: Chat,
    pub message: i32,
}

impl fmt::Debug for Link {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Link")
            .field("chat", &self.chat)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkError {
    /// Joins a chat instead of naming a message.
    Invite,
    Invalid,
}

fn number<T: std::str::FromStr + PartialOrd + Default>(text: &str) -> Result<T, LinkError> {
    if !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(LinkError::Invalid);
    }
    let value: T = text.parse().map_err(|_| LinkError::Invalid)?;
    if value > T::default() {
        Ok(value)
    } else {
        Err(LinkError::Invalid)
    }
}

fn username(name: &str) -> Result<Chat, LinkError> {
    let ok = (4..=32).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && name.starts_with(|c: char| c.is_ascii_alphabetic());
    if ok {
        Ok(Chat::Username(name.into()))
    } else {
        Err(LinkError::Invalid)
    }
}

pub fn parse(text: &str) -> Result<Link, LinkError> {
    let text = text.trim();
    if let Some(rest) = text.strip_prefix("tg://") {
        return parse_app_link(rest);
    }
    let rest = text
        .strip_prefix("https://")
        .or_else(|| text.strip_prefix("http://"))
        .unwrap_or(text);
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    let rest = ["t.me/", "telegram.me/"]
        .iter()
        .find_map(|host| rest.strip_prefix(host))
        .ok_or(LinkError::Invalid)?;
    let path = rest.split(['?', '#']).next().unwrap_or_default();
    let parts: Vec<&str> = path.trim_end_matches('/').split('/').collect();
    match parts.as_slice() {
        [first, ..] if first.starts_with('+') || *first == "joinchat" => Err(LinkError::Invite),
        // A topic id may sit between the chat and the message.
        ["c", id, message] | ["c", id, _, message] => Ok(Link {
            chat: Chat::Id(number(id)?),
            message: number(message)?,
        }),
        ["c", ..] => Err(LinkError::Invalid),
        [name, message] | [name, _, message] => Ok(Link {
            chat: username(name)?,
            message: number(message)?,
        }),
        _ => Err(LinkError::Invalid),
    }
}

fn parse_app_link(rest: &str) -> Result<Link, LinkError> {
    let (action, query) = rest.split_once('?').ok_or(LinkError::Invalid)?;
    let value = |key: &str| {
        query
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .find_map(|(name, value)| (name == key).then_some(value))
            .ok_or(LinkError::Invalid)
    };
    match action.trim_end_matches('/') {
        "join" => Err(LinkError::Invite),
        "privatepost" => Ok(Link {
            chat: Chat::Id(number(value("channel")?)?),
            message: number(value("post")?)?,
        }),
        "resolve" => Ok(Link {
            chat: username(value("domain")?)?,
            message: number(value("post")?)?,
        }),
        _ => Err(LinkError::Invalid),
    }
}
