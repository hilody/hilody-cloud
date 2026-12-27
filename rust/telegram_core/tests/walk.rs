#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::time::Duration;

use telegram_core::error::TgError;
use telegram_core::walk::{holds, walk, Answer, Chat, Song, SongKind, Walk};

fn song(id: i32) -> Answer {
    Answer::Song(Song {
        id,
        kind: SongKind::Music,
        size: 1,
        extension: "mp3".into(),
        name: String::new(),
    })
}

#[derive(Default)]
struct Fake {
    messages: BTreeMap<i32, Answer>,
    /// Ids left out of answers.
    silent: Vec<i32>,
    fail_after: Option<u32>,
    asked: Vec<usize>,
}

impl Fake {
    fn with(ids: impl IntoIterator<Item = i32>) -> Self {
        Self {
            messages: ids.into_iter().map(|id| (id, song(id))).collect(),
            ..Self::default()
        }
    }
}

impl Chat for Fake {
    async fn ask(&mut self, ids: &[i32]) -> Result<Vec<(i32, Answer)>, TgError> {
        if self.fail_after == Some(self.asked.len() as u32) {
            return Err(TgError::RateLimited { seconds: 9 });
        }
        self.asked.push(ids.len());
        Ok(ids
            .iter()
            .filter(|id| !self.silent.contains(id))
            .map(|&id| {
                let empty = Answer::Empty { with_chat: false };
                (id, self.messages.get(&id).cloned().unwrap_or(empty))
            })
            .collect())
    }
}

async fn run(fake: &mut Fake, hint: i32) -> Walk {
    walk(fake, hint, Duration::ZERO).await.unwrap()
}

fn ids(walk: &Walk) -> Vec<i32> {
    let mut ids: Vec<i32> = walk.songs.iter().map(|song| song.id).collect();
    ids.sort_unstable();
    ids
}

#[tokio::test]
async fn a_gap_in_the_middle_hides_nothing() {
    let expected: Vec<i32> = (1..=50).chain(1000..=1040).collect();
    let mut fake = Fake::with(expected.clone());
    let walk = run(&mut fake, 1040).await;
    assert_eq!(walk.top, 1040);
    assert_eq!(ids(&walk), expected);
    assert_eq!(walk.empty["messageEmpty"], 949);
    assert!(walk.complete());
    assert!(fake.asked.iter().all(|&n| n <= 100));
    // One spaced look, five of the sweep, eleven going down.
    assert_eq!((walk.top_requests, walk.requests), (6, 17));
}

#[tokio::test]
async fn an_old_hint_finds_newer_posts_past_gaps() {
    // A gap of 350 above the hint, and posts that the spaced look misses.
    let expected: Vec<i32> = (1..=10).chain(361..=362).chain(700..=701).collect();
    let mut fake = Fake::with(expected.clone());
    let walk = run(&mut fake, 10).await;
    assert_eq!(walk.top, 701);
    assert_eq!(ids(&walk), expected);
}

#[tokio::test]
async fn a_deleted_tail_below_the_hint_is_only_empty() {
    let mut fake = Fake::with(1..=20);
    let walk = run(&mut fake, 300).await;
    assert_eq!((walk.top, walk.last), (300, 20));
    assert_eq!(ids(&walk), (1..=20).collect::<Vec<_>>());
    assert!(walk.complete());
}

#[tokio::test]
async fn a_blank_chat_is_not_complete() {
    let walk = run(&mut Fake::default(), 150).await;
    assert!(walk.songs.is_empty());
    assert!(!walk.complete());
}

#[tokio::test]
async fn a_missing_answer_is_not_complete() {
    let mut fake = Fake::with(1..=200);
    fake.silent = vec![5];
    let walk = run(&mut fake, 200).await;
    assert_eq!(walk.unanswered, 1);
    assert!(!walk.complete());
}

#[tokio::test]
async fn a_failed_request_ends_the_walk_with_its_error() {
    let mut fake = Fake::with(1..=500);
    fake.fail_after = Some(8);
    let result = walk(&mut fake, 500, Duration::ZERO).await;
    assert_eq!(result.err(), Some(TgError::RateLimited { seconds: 9 }));
    assert_eq!(fake.asked.len(), 8);
}

#[tokio::test]
async fn other_chats_count_for_the_top_but_not_as_posts() {
    let mut fake = Fake::with([3]);
    fake.messages.insert(400, Answer::Foreign);
    fake.messages.insert(2, Answer::Other);
    let walk = run(&mut fake, 3).await;
    assert_eq!((walk.top, walk.foreign, walk.messages), (400, 1, 2));
    assert_eq!(ids(&walk), [3]);
}

#[tokio::test(start_paused = true)]
async fn requests_are_spaced() {
    let started = tokio::time::Instant::now();
    let mut fake = Fake::with(1..=100);
    let walk = walk(&mut fake, 100, Duration::from_millis(500))
        .await
        .unwrap();
    let gaps = walk.requests - 1;
    assert_eq!(started.elapsed(), Duration::from_millis(500) * gaps);
}

#[tokio::test]
async fn only_an_id_with_a_message_is_a_start() {
    let mut fake = Fake::with([5]);
    assert_eq!(holds(&mut fake, 5).await, Ok(true));
    assert_eq!(holds(&mut fake, 2_000_000_000).await, Ok(false));
    assert_eq!(fake.asked, [1, 1]);
}
