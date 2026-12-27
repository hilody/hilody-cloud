//! Downloads a whole file, then checks that ranges of it come back identical.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::PathBuf;
use std::time::Instant;

use sha2::{Digest, Sha256};
use telegram_core::bot::{BotFile, Source};
use telegram_core::connection::Connection;
use telegram_core::download::{Download, FileSource, BLOCK};
use telegram_core::error::TgError;

use crate::{hex, random, Failure};

const RANDOM_RANGES: usize = 20;

/// The first bytes of the SHA-256.
pub fn digest(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes)[..8])
}

/// Removed when dropped, on failure too.
struct Temporary(PathBuf);

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Every range that must be compared, as start and length: both ends, each
/// block boundary, and some at random.
pub fn ranges(size: u64, random: &[(u64, u64)]) -> Vec<(u64, u64)> {
    let around = |middle: u64| {
        let start = middle.saturating_sub(1500);
        (start, (middle + 1500).min(size) - start)
    };
    let mut ranges = vec![(0, size.min(4096))];
    ranges.push((size.saturating_sub(4096), size.min(4096)));
    ranges.extend(
        (1..)
            .map(|n| n * BLOCK)
            .take_while(|&b| b < size)
            .map(around),
    );
    ranges.extend(random.iter().map(|&(a, b)| {
        let start = a % size;
        (start, 1 + b % (size - start).min(BLOCK * 3 / 2))
    }));
    ranges
}

/// A failure to write is reported as itself, not as a fault of the download.
pub async fn save<S: FileSource>(
    download: &mut Download<S>,
    size: u64,
    out: &mut impl Write,
) -> Result<(), Failure> {
    let mut disk = None;
    let read = download
        .read(0, size, |part| {
            out.write_all(part).map_err(|error| {
                disk = Some(error);
                TgError::Closed
            })
        })
        .await;
    match disk {
        Some(error) => Err(format!("could not write the file: {error}").into()),
        None => read.map_err(|e| format!("download: {e}").into()),
    }
}

pub async fn run(
    connection: &Connection,
    source: Source,
    n: u32,
    message: i32,
) -> Result<(), Failure> {
    let started = Instant::now();
    let (song, file) = BotFile::open(connection, source, message).await?;
    if song.size == 0 {
        return Err("the file is empty".into());
    }
    let dc = file.dc();
    let mut download = Download::new(file, Some(dc));

    match DirBuilder::new().mode(0o700).create("out") {
        Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => return Err(error.into()),
        _ => {}
    }
    let temporary = Temporary(PathBuf::from(format!("out/verify-{n}-{message}.part")));
    let mut output: File = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&temporary.0)?;
    save(&mut download, song.size, &mut output).await?;
    let took = started.elapsed();
    let whole = fs::read(&temporary.0)?;
    println!(
        "downloaded {} bytes, sha256 {}, {:.1} s",
        whole.len(),
        digest(&whole),
        took.as_secs_f32()
    );

    let bytes = random::<{ RANDOM_RANGES * 16 }>()?;
    let pairs: Vec<(u64, u64)> = bytes
        .as_chunks::<16>()
        .0
        .iter()
        .map(|c| {
            let (a, b) = c.split_at(8);
            let number = |s: &[u8]| s.iter().fold(0, |n, &b| (n << 8) | u64::from(b));
            (number(a), number(b))
        })
        .collect();
    let ranges = ranges(song.size, &pairs);
    let mut wrong = 0;
    for &(start, length) in &ranges {
        let mut part = Vec::new();
        download
            .read(start, length, |bytes| {
                part.extend_from_slice(bytes);
                Ok(())
            })
            .await?;
        if whole.get(start as usize..(start + length) as usize) != Some(part.as_slice()) {
            println!("MISMATCH at {start}+{length}");
            wrong += 1;
        }
    }
    println!(
        "ranges: {} compared, {wrong} wrong, {:.1} s in all",
        ranges.len(),
        started.elapsed().as_secs_f32()
    );
    if wrong == 0 {
        Ok(())
    } else {
        Err("ranges differ".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_cross_every_block_boundary_and_stay_inside() {
        let size = 3 * BLOCK + 10;
        let ranges = ranges(size, &[(u64::MAX, u64::MAX), (5, 0)]);
        for boundary in [BLOCK, 2 * BLOCK, 3 * BLOCK] {
            assert!(ranges
                .iter()
                .any(|&(s, l)| s < boundary && boundary < s + l));
        }
        assert!(ranges.iter().all(|&(s, l)| l > 0 && s + l <= size));
        assert!(ranges.iter().any(|&(s, l)| s + l == size));
    }
}
