//! What only an account can do: list its chats, their songs, change marks and
//! sponsored messages. Chats are numbered as `chats` last listed them.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs::DirBuilder;
use std::io::ErrorKind;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use telegram_core::account::{self, Mark, Tally, Walked};
use telegram_core::bot::format_label;
use telegram_core::chats::{self, Listing, Place, PlaceKind};
use telegram_core::error::TgError;
use telegram_core::files::{read_private, write_private};
use telegram_core::sponsored::{self, Ads};
use telegram_core::walk::SongKind;

use crate::config::Folder;
use crate::{clean, connect, sample, yes, Failure, PACE};

const CHATS: &str = "account-chats.json";

type Numbered = BTreeMap<u32, Place>;

fn numbered(folder: &Folder) -> Result<Numbered, Failure> {
    folder.load(CHATS)?.ok_or_else(|| "run chats first".into())
}

pub fn place(folder: &Folder, n: u32) -> Result<Place, Failure> {
    numbered(folder)?
        .remove(&n)
        .ok_or_else(|| "no chat with this number".into())
}

/// The message ids of one chat's songs, for a later process.
#[derive(Serialize, Deserialize)]
struct Listed {
    /// Groups and channels are numbered apart, so an id alone names two chats.
    kind: PlaceKind,
    chat: i64,
    /// Newest first.
    ids: Vec<i32>,
    /// Where the next run goes on.
    tallies: [Tally; 2],
    complete: bool,
}

fn same_chat(listed: &Listed, place: &Place) -> bool {
    (listed.kind, listed.chat) == (place.kind, place.id)
}

/// What an earlier run left unfinished for this chat.
fn unfinished(kept: Option<Listed>, place: &Place) -> Option<Listed> {
    kept.filter(|k| same_chat(k, place) && !k.tallies.iter().all(|t| t.done))
}

/// The list with what one more run read.
fn merged(earlier: Option<Listed>, place: &Place, walked: &Walked) -> Listed {
    let mut ids: BTreeSet<i32> = earlier.into_iter().flat_map(|e| e.ids).collect();
    ids.extend(walked.songs.iter().map(|s| s.id));
    Listed {
        kind: place.kind,
        chat: place.id,
        ids: ids.into_iter().rev().collect(),
        tallies: walked.tallies.clone(),
        complete: walked.complete(),
    }
}

const OUT: &str = "out";

fn list_file(n: u32) -> PathBuf {
    Path::new(OUT).join(format!("songs-{n}.json"))
}

fn read_list(path: &Path) -> Result<Option<Listed>, Failure> {
    if !path.exists() {
        return Ok(None);
    }
    let Some(bytes) = read_private(path)? else {
        return Ok(None);
    };
    // A list of another shape is read again from the start.
    Ok(serde_json::from_slice(&bytes).ok())
}

/// Removes what an account left behind: its chat list and its song lists.
pub fn forget(folder: &Folder) -> Result<(), Failure> {
    forget_in(folder, Path::new(OUT))
}

fn forget_in(folder: &Folder, out: &Path) -> Result<(), Failure> {
    let remove = |path: PathBuf| match std::fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(Failure::from(error)),
        _ => Ok(()),
    };
    remove(folder.path(CHATS))?;
    let entries = match std::fs::read_dir(out) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    for entry in entries {
        let entry = entry?;
        if entry.file_name().to_string_lossy().starts_with("songs-") {
            remove(entry.path())?;
        }
    }
    Ok(())
}

pub fn listed(folder: &Folder, n: u32) -> Result<Vec<i32>, Failure> {
    let missing = "run songs for this chat first";
    let listed = read_list(&list_file(n))?.ok_or(missing)?;
    // `chats` may have numbered another chat like this since.
    if !same_chat(&listed, &place(folder, n)?) {
        return Err(missing.into());
    }
    if !listed.complete {
        println!("the song list is not complete");
    }
    Ok(listed.ids)
}

fn keep_list(path: &Path, listed: &Listed) -> Result<(), Failure> {
    if let Some(out) = path.parent() {
        match DirBuilder::new().mode(0o700).create(out) {
            Err(error) if error.kind() != ErrorKind::AlreadyExists => return Err(error.into()),
            _ => {}
        }
    }
    let bytes = serde_json::to_vec(listed).map_err(|_| "could not encode")?;
    Ok(write_private(path, &bytes)?)
}

fn kind(place: &Place) -> &'static str {
    match place.kind {
        PlaceKind::Saved => "saved messages",
        PlaceKind::Channel => "channel",
        PlaceKind::Supergroup => "supergroup",
        PlaceKind::Group if place.migrated => "group, moved to a supergroup",
        PlaceKind::Group => "group",
    }
}

fn chats_text(places: &[Place], show: bool) -> String {
    let mut text = String::new();
    for (n, place) in (1..).zip(places) {
        let title = if show {
            clean(&place.title)
        } else {
            String::new()
        };
        _ = writeln!(text, "{n}: {} {title}", kind(place));
    }
    text
}

/// What the list leaves out, so that a short one is not a surprise.
fn left_out_text(listing: &Listing) -> String {
    let skipped = &listing.skipped;
    format!(
        "skipped: {} left, {} forbidden, {} without access hash, {} min\ndialogs: {} in the main list, {} in the archive\n",
        skipped.left,
        skipped.forbidden,
        skipped.no_access_hash,
        skipped.min,
        listing.counts[0],
        listing.counts[1]
    )
}

pub async fn chats(folder: &Folder, show: bool) -> Result<(), Failure> {
    let connection = connect(folder)?;
    let found = chats::list(&connection, PACE).await;
    connection.close().await;
    let found = found?;
    let numbered: Numbered = (1..).zip(found.places.iter().cloned()).collect();
    folder.store(CHATS, &numbered)?;
    print!(
        "{}{}",
        chats_text(&found.places, show),
        left_out_text(&found)
    );
    Ok(())
}

fn songs_text(walked: &Walked, show: bool) -> String {
    let mut text = String::new();
    for (name, tally) in ["music", "documents"].iter().zip(&walked.tallies) {
        _ = writeln!(
            text,
            "{name}: messages {}, count {:?}, inexact {}, pages {:?}",
            tally.raw,
            tally.count,
            yes(tally.inexact),
            tally.pages
        );
    }
    let count = |kind| walked.songs.iter().filter(|s| s.kind == kind).count();
    _ = writeln!(
        text,
        "songs: {} music, {} audio files",
        count(SongKind::Music),
        count(SongKind::File)
    );
    let mut formats = BTreeMap::<&str, u32>::new();
    for song in &walked.songs {
        *formats.entry(format_label(&song.extension)).or_default() += 1;
    }
    _ = writeln!(text, "formats: {formats:?}");
    _ = writeln!(text, "complete: {}", yes(walked.complete()));
    text + &sample(&walked.songs, show)
}

/// Goes on with the walk a limit cut; a finished one starts over.
pub async fn songs(folder: &Folder, n: u32, show: bool) -> Result<(), Failure> {
    let place = place(folder, n)?;
    let earlier = unfinished(read_list(&list_file(n))?, &place);
    let from = earlier
        .as_ref()
        .map(|e| e.tallies.clone())
        .unwrap_or_default();
    let connection = connect(folder)?;
    let walked = account::walk(&connection, &place, from, PACE).await;
    connection.close().await;
    print!("{}", songs_text(&walked, show));
    // Nothing was answered: the list of before stays.
    if walked.tallies.iter().any(|t| !t.pages.is_empty()) {
        let listed = merged(earlier, &place, &walked);
        println!("listed in all: {}", listed.ids.len());
        if !listed.complete {
            println!("the song list is not complete");
        }
        keep_list(&list_file(n), &listed)?;
    }
    walked.error.map_or(Ok(()), |error| Err(error.into()))
}

fn marks_text(numbers: &[u32], places: &[Place], marks: &[Result<Mark, TgError>]) -> String {
    let mut text = String::new();
    for ((n, place), mark) in numbers.iter().zip(places).zip(marks) {
        let mark = match mark {
            Ok(Mark::Pts(pts)) => format!("pts {pts}"),
            Ok(Mark::Totals { top, music, files }) => {
                format!("newest {top}, totals {music} + {files}")
            }
            Err(error) => error.to_string(),
        };
        _ = writeln!(text, "{n}: {}, {mark}", kind(place));
    }
    text
}

/// The chats asked for, all of them when none is named.
fn chosen(numbered: Numbered, wanted: &[u32]) -> Result<(Vec<u32>, Vec<Place>), Failure> {
    if wanted.is_empty() {
        return Ok(numbered.into_iter().unzip());
    }
    let found = wanted.iter().map(|n| {
        let place = numbered.get(n).ok_or("no chat with this number")?;
        Ok((*n, place.clone()))
    });
    let found: Result<Vec<_>, Failure> = found.collect();
    Ok(found?.into_iter().unzip())
}

pub async fn marks(folder: &Folder, wanted: &[u32]) -> Result<(), Failure> {
    let (numbers, places) = chosen(numbered(folder)?, wanted)?;
    let connection = connect(folder)?;
    let marks = account::marks(&connection, &places, PACE).await;
    connection.close().await;
    print!("{}", marks_text(&numbers, &places, &marks?));
    Ok(())
}

/// Kinds, numbers and which fields are filled; never a word or a link of one.
fn ads_text(ads: &Ads) -> String {
    let mut text = format!(
        "sponsored: {}, posts_between {:?}, start_delay {:?}, between_delay {:?}\n",
        ads.messages.len(),
        ads.posts_between,
        ads.start_delay,
        ads.between_delay
    );
    for (n, ad) in (1..).zip(&ads.messages) {
        _ = writeln!(
            text,
            "  {n}: recommended {}, report {}, photo {}, media {:?}, color {}, sponsor info {}, more info {}",
            yes(ad.recommended),
            yes(ad.can_report),
            yes(ad.photo.is_some()),
            ad.media,
            yes(ad.color.is_some()),
            yes(ad.sponsor_info.is_some()),
            yes(ad.additional_info.is_some()),
        );
    }
    text
}

/// Asks once. No view or click is reported.
pub async fn sponsored(folder: &Folder, n: u32) -> Result<(), Failure> {
    let place = place(folder, n)?;
    if place.kind != PlaceKind::Channel {
        return Err("only for channels".into());
    }
    let connection = connect(folder)?;
    let ads = sponsored::sponsored(&connection, &place).await;
    connection.close().await;
    print!("{}", ads_text(&ads?));
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::fs::Permissions;
    use std::os::unix::fs::PermissionsExt;
    use telegram_core::sponsored::Ad;
    use telegram_core::walk::Song;

    fn chat(kind: PlaceKind) -> Place {
        Place {
            kind,
            id: 1_357_924_680,
            access_hash: 8_642_097_531,
            title: "Secret chat".into(),
            migrated: kind == PlaceKind::Group,
            top_message: 0,
        }
    }

    fn assert_clean(text: &str) {
        for secret in ["Secret", "1357924680", "8642097531"] {
            assert!(!text.contains(secret), "{text}");
        }
    }

    #[test]
    fn a_later_run_adds_to_an_unfinished_list_of_the_same_chat() {
        let place = chat(PlaceKind::Channel);
        let walked = |id, done| Walked {
            songs: vec![Song {
                id,
                kind: SongKind::File,
                size: 1,
                extension: String::new(),
                name: String::new(),
            }],
            tallies: [0, 1].map(|_| Tally {
                done,
                ..Tally::default()
            }),
            error: None,
        };
        let first = merged(None, &place, &walked(9, false));
        let second = merged(unfinished(Some(first), &place), &place, &walked(5, true));
        assert_eq!(second.ids, [9, 5]);
        // A finished one starts over.
        assert!(unfinished(Some(second), &place).is_none());
        let other = Place {
            id: 2,
            ..place.clone()
        };
        assert!(unfinished(Some(merged(None, &place, &walked(9, false))), &other).is_none());
        let group = Place {
            kind: PlaceKind::Group,
            ..place.clone()
        };
        assert!(unfinished(Some(merged(None, &place, &walked(9, false))), &group).is_none());
    }

    #[test]
    fn what_an_account_leaves_is_private_and_can_be_forgotten() {
        let root = std::env::temp_dir().join(format!("tg-probe-forget-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        DirBuilder::new().mode(0o700).create(&root).unwrap();
        let folder = Folder::at(root.clone());
        folder.store(CHATS, &Numbered::new()).ok().unwrap();
        let (out, list) = (root.join("out"), root.join("out/songs-1.json"));
        let listed = merged(None, &chat(PlaceKind::Channel), &Walked::default());
        keep_list(&list, &listed).ok().unwrap();
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o7777;
        assert_eq!((mode(&out), mode(&list)), (0o700, 0o600));
        // One that others can read is not trusted.
        std::fs::set_permissions(&list, Permissions::from_mode(0o644)).unwrap();
        assert!(read_list(&list).is_err());
        std::fs::set_permissions(&out, Permissions::from_mode(0o755)).unwrap();
        assert!(keep_list(&list, &listed).is_err());
        std::fs::write(out.join("other"), "").unwrap();

        forget_in(&folder, &out).ok().unwrap();
        assert!(!list.exists() && !folder.path(CHATS).exists());
        assert!(out.join("other").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn marks_asks_only_the_chats_named() {
        let all: Numbered = (1..=7).map(|n| (n, chat(PlaceKind::Channel))).collect();
        let numbers = |wanted: &[u32]| chosen(all.clone(), wanted).map(|c| c.0).ok();
        assert_eq!(numbers(&[3, 7]), Some(vec![3, 7]));
        assert_eq!(numbers(&[]).map(|n| n.len()), Some(7));
        assert_eq!(numbers(&[8]), None);
    }

    #[test]
    fn no_list_shows_a_name_a_hash_or_a_link() {
        let places = [chat(PlaceKind::Channel), chat(PlaceKind::Group)];
        let text = chats_text(&places, false);
        assert_clean(&text);
        assert_eq!(text, "1: channel \n2: group, moved to a supergroup \n");
        assert!(chats_text(&places, true).contains("Secret chat"));
        let steering = Place {
            title: "a\u{1b}\u{202e}b".into(),
            ..chat(PlaceKind::Channel)
        };
        assert!(chats_text(&[steering], true).ends_with(" ab\n"));

        let walked = Walked {
            songs: vec![Song {
                id: 7,
                kind: SongKind::File,
                size: 1,
                extension: "secret".into(),
                name: "Secret song.secret".into(),
            }],
            ..Walked::default()
        };
        let text = songs_text(&walked, false);
        assert_clean(&text);
        assert!(!text.contains("secret"), "{text}");
        assert!(text.contains("complete: no"), "{text}");

        let marks = [Ok(Mark::Pts(5)), Err(TgError::NotFound)];
        let text = marks_text(&[1, 2], &places, &marks);
        assert_clean(&text);
        assert!(
            text.contains("pts 5") && text.contains("not found"),
            "{text}"
        );

        let ads = Ads {
            messages: vec![Ad {
                recommended: false,
                can_report: true,
                random_id: vec![1],
                url: "https://t.me/SecretLink".into(),
                title: "Secret title".into(),
                message: "Secret text".into(),
                entities: Vec::new(),
                photo: None,
                media: None,
                color: None,
                button_text: "Secret button".into(),
                sponsor_info: Some("Secret sponsor".into()),
                additional_info: None,
            }],
            ..Ads::default()
        };
        let text = ads_text(&ads);
        assert_clean(&text);
        assert!(text.contains("sponsor info yes"), "{text}");
    }
}
