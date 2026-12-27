//! A chat read from its change log, one page at a time: the caller keeps the
//! pages and the mark to go on from.

use std::collections::BTreeMap;

use grammers_tl_types as tl;
use grammers_tl_types::functions as f;

use crate::bot::{self, Channel};
use crate::connection::Connection;
use crate::error::TgError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Ask again from the page's mark.
    More,
    /// The log was read to its end.
    End,
    /// Part of the log is gone, or the server stopped moving: what was read is
    /// not the whole chat.
    Lost,
}

pub struct Page {
    pub added: Vec<tl::enums::Message>,
    pub edited: Vec<tl::enums::Message>,
    pub deleted: Vec<i32>,
    /// The chats the answer named.
    pub chats: Vec<tl::enums::Chat>,
    /// Where the next page starts.
    pub pts: i32,
    pub state: State,
}

impl Page {
    /// Brings `table`, the chat by message id, up to this page. Pages go in the
    /// order they were read; ids are never reused.
    pub fn apply(self, table: &mut BTreeMap<i32, tl::enums::Message>) {
        for message in self.added.into_iter().chain(self.edited) {
            table.insert(message.id(), message);
        }
        for id in self.deleted {
            table.remove(&id);
        }
    }
}

/// What the answer to a request from `asked` holds.
pub fn page(difference: tl::enums::updates::ChannelDifference, asked: i32) -> Page {
    use tl::enums::updates::ChannelDifference;
    let after = |last: bool, pts: i32| match (last, pts > asked) {
        (true, _) => State::End,
        (false, true) => State::More,
        (false, false) => State::Lost,
    };
    match difference {
        ChannelDifference::Empty(e) => Page {
            added: Vec::new(),
            edited: Vec::new(),
            deleted: Vec::new(),
            chats: Vec::new(),
            pts: e.pts,
            state: after(e.r#final, e.pts),
        },
        ChannelDifference::Difference(d) => {
            let (mut added, mut edited, mut deleted) = (d.new_messages, Vec::new(), Vec::new());
            for update in d.other_updates {
                match update {
                    tl::enums::Update::NewChannelMessage(u) => added.push(u.message),
                    tl::enums::Update::EditChannelMessage(u) => edited.push(u.message),
                    tl::enums::Update::DeleteChannelMessages(u) => deleted.extend(u.messages),
                    _ => {}
                }
            }
            Page {
                added,
                edited,
                deleted,
                chats: d.chats,
                pts: d.pts,
                state: after(d.r#final, d.pts),
            }
        }
        ChannelDifference::TooLong(d) => Page {
            added: d.messages,
            edited: Vec::new(),
            deleted: Vec::new(),
            chats: d.chats,
            pts: match d.dialog {
                tl::enums::Dialog::Dialog(dialog) => dialog.pts.unwrap_or(asked),
                _ => asked,
            },
            state: State::Lost,
        },
    }
}

/// `force` lets the server skip updates it finds unneeded.
pub async fn read_page(
    connection: &Connection,
    channel: Channel,
    pts: i32,
    force: bool,
) -> Result<Page, TgError> {
    let request = f::updates::GetChannelDifference {
        force,
        channel: bot::input(channel),
        filter: tl::enums::ChannelMessagesFilter::Empty,
        pts,
        limit: 100_000,
    };
    Ok(page(connection.invoke(None, &request).await?, pts))
}
