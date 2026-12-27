//! The private folder: secrets in, session and ids out. Nothing here prints.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use telegram_core::bot::wipe;
use telegram_core::files::{read_private, write_private};
use telegram_core::Kind;

use crate::Failure;

#[derive(Serialize, Deserialize, Clone, Copy)]
pub struct StoredChannel {
    pub id: i64,
    pub access_hash: i64,
    /// The message the link pointed at: where a walk starts looking.
    pub message: i32,
}

/// Channels by the number of their line in the links file.
pub type Channels = BTreeMap<u32, StoredChannel>;

#[derive(Serialize, Deserialize, Clone, Copy)]
pub struct Owner {
    pub user: i64,
    pub message: i32,
}

pub struct Folder {
    dir: PathBuf,
    /// Whose session the read commands use.
    pub kind: Kind,
}

impl Folder {
    pub fn find() -> Result<Self, Failure> {
        let home = std::env::var_os("HOME").ok_or("HOME is not set")?;
        Ok(Self {
            dir: PathBuf::from(home).join(".config/hilody-telegram"),
            kind: Kind::Bot,
        })
    }

    #[cfg(test)]
    pub fn at(dir: PathBuf) -> Self {
        Self {
            dir,
            kind: Kind::Account,
        }
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    /// The text of a private file.
    pub fn text(&self, name: &str) -> Result<String, Failure> {
        let bytes = read_private(&self.path(name))
            .map_err(|error| format!("{name}: {error}"))?
            .ok_or_else(|| format!("{name} is missing"))?;
        // The error of a failed conversion holds the bytes: drop it.
        String::from_utf8(bytes).map_err(|_| format!("{name} is not text").into())
    }

    /// The values of `names` in `dev.env`, in that order.
    pub fn secrets<const N: usize>(&self, names: [&str; N]) -> Result<[String; N], Failure> {
        let mut text = self.text("dev.env")?;
        let mut found: [String; N] = std::array::from_fn(|_| String::new());
        for line in text.lines() {
            let line = line.trim();
            let line = line.strip_prefix("export ").unwrap_or(line);
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            if let Some(at) = names.iter().position(|name| *name == key.trim()) {
                found[at] = value.trim().trim_matches(['"', '\'']).to_owned();
            }
        }
        wipe(&mut text);
        match found.iter().position(String::is_empty) {
            Some(at) => Err(format!("dev.env has no {}", names[at]).into()),
            None => Ok(found),
        }
    }

    pub fn load<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>, Failure> {
        let stored = read_private(&self.path(name)).map_err(|e| format!("{name}: {e}"))?;
        stored
            .map(|bytes| {
                serde_json::from_slice(&bytes).map_err(|_| format!("{name} is damaged").into())
            })
            .transpose()
    }

    pub fn store<T: Serialize>(&self, name: &str, value: &T) -> Result<(), Failure> {
        let bytes = serde_json::to_vec(value).map_err(|_| "could not encode")?;
        write_private(&self.path(name), &bytes).map_err(|e| format!("{name}: {e}").into())
    }
}
