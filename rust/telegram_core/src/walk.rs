//! Reading a whole chat by message id: bots may not ask for history or search.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::time::Duration;

use crate::error::TgError;

/// Ids in one request.
pub const BATCH: i32 = 100;
/// Looking above the highest known id: this many ids, `BATCH` apart.
const PROBE_STEP: i32 = 100;
/// Then every id right above it, before giving up.
const SWEEP: i32 = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SongKind {
    /// Sent as music.
    Music,
    /// An audio file sent as a document.
    File,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Song {
    pub id: i32,
    pub kind: SongKind,
    pub size: u64,
    /// The file extension, lower case, empty if unknown.
    pub extension: String,
    pub name: String,
}

/// The name and the extension cut from it stay out of logs.
impl fmt::Debug for Song {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Song")
            .field("kind", &self.kind)
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// `messageEmpty`, with or without a chat.
    Empty {
        with_chat: bool,
    },
    /// A message of this chat without a song.
    Other,
    Song(Song),
    /// A message of another chat sharing the same ids.
    Foreign,
}

#[allow(async_fn_in_trait)]
pub trait Chat {
    /// Answers for some of `ids`; an id may be left out.
    async fn ask(&mut self, ids: &[i32]) -> Result<Vec<(i32, Answer)>, TgError>;
}

#[derive(Debug, Default)]
pub struct Walk {
    /// The highest id found, or the hint if nothing is higher.
    pub top: i32,
    /// The highest id that holds a message.
    pub last: i32,
    pub requests: u32,
    /// Of those, spent looking for the top.
    pub top_requests: u32,
    pub messages: u32,
    pub foreign: u32,
    /// How ids without a message were answered.
    pub empty: BTreeMap<&'static str, u32>,
    pub songs: Vec<Song>,
    /// Ids from 1 to `top` that got no answer.
    pub unanswered: u32,
}

impl Walk {
    /// Every id was answered and the chat is not blank. The caller still has to
    /// check that the bot is a member.
    pub fn complete(&self) -> bool {
        self.unanswered == 0 && self.messages > 0
    }
}

struct Asker<'a, C> {
    chat: &'a mut C,
    pace: Duration,
    requests: u32,
}

impl<C: Chat> Asker<'_, C> {
    async fn ask(&mut self, ids: &[i32]) -> Result<Vec<(i32, Answer)>, TgError> {
        if self.requests > 0 {
            tokio::time::sleep(self.pace).await;
        }
        self.requests += 1;
        let mut answers = self.chat.ask(ids).await?;
        // Only one answer per id that was asked counts.
        let mut wanted: BTreeSet<i32> = ids.iter().copied().collect();
        answers.retain(|(id, _)| wanted.remove(id));
        Ok(answers)
    }

    /// The highest id among `ids` that holds any message.
    async fn highest(&mut self, ids: &[i32]) -> Result<Option<i32>, TgError> {
        let answers = self.ask(ids).await?;
        Ok(answers
            .into_iter()
            .filter(|(_, answer)| !matches!(answer, Answer::Empty { .. }))
            .map(|(id, _)| id)
            .max())
    }

    /// Climbs from `top` until neither a spaced look nor a full sweep above it
    /// finds anything.
    async fn top(&mut self, mut top: i32) -> Result<i32, TgError> {
        'climb: loop {
            let spaced: Vec<i32> = (1..=BATCH)
                .filter_map(|step| top.checked_add(step * PROBE_STEP))
                .collect();
            if let Some(found) = self.highest(&spaced).await? {
                top = found;
                continue;
            }
            for start in (0..SWEEP).step_by(BATCH as usize) {
                let ids: Vec<i32> = (1..=BATCH)
                    .filter_map(|n| top.checked_add(start + n))
                    .collect();
                if let Some(found) = self.highest(&ids).await? {
                    top = found;
                    continue 'climb;
                }
            }
            return Ok(top);
        }
    }
}

/// Whether there is a message with this id. A walk trusts its hint, so a link
/// is checked with this before its id is kept: a made-up one costs millions of
/// requests.
pub async fn holds<C: Chat>(chat: &mut C, id: i32) -> Result<bool, TgError> {
    let answers = chat.ask(&[id]).await?;
    Ok(answers
        .iter()
        .any(|(found, answer)| *found == id && !matches!(answer, Answer::Empty { .. })))
}

/// Asks for every id from the top down to 1. Any failed request ends the walk
/// with its error.
pub async fn walk<C: Chat>(chat: &mut C, hint: i32, pace: Duration) -> Result<Walk, TgError> {
    let mut asker = Asker {
        chat,
        pace,
        requests: 0,
    };
    let top = asker.top(hint.max(0)).await?;
    let mut walk = Walk {
        top,
        top_requests: asker.requests,
        ..Walk::default()
    };
    let mut high = top;
    while high > 0 {
        let low = (high - BATCH).max(0) + 1;
        let ids: Vec<i32> = (low..=high).rev().collect();
        let answers = asker.ask(&ids).await?;
        walk.unanswered += (ids.len() - answers.len()) as u32;
        for (id, answer) in answers {
            if !matches!(answer, Answer::Empty { .. }) {
                walk.last = walk.last.max(id);
            }
            match answer {
                Answer::Empty { with_chat } => {
                    let form = if with_chat {
                        "messageEmpty with chat"
                    } else {
                        "messageEmpty"
                    };
                    *walk.empty.entry(form).or_default() += 1;
                }
                Answer::Foreign => walk.foreign += 1,
                Answer::Other => walk.messages += 1,
                Answer::Song(song) => {
                    walk.messages += 1;
                    walk.songs.push(song);
                }
            }
        }
        high = low - 1;
    }
    walk.requests = asker.requests;
    Ok(walk)
}
