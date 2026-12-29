#![allow(clippy::unwrap_used)]

use grammers_tl_types as tl;
use telegram_core::download::{Download, FileSource, BLOCK};
use telegram_core::error::TgError;

/// A file in memory that refuses what Telegram refuses.
#[derive(Default)]
struct Server {
    data: Vec<u8>,
    /// Errors handed out before serving.
    errors: Vec<TgError>,
    /// How many answers come back with half of what was asked.
    short: u32,
    refreshed: u32,
    authorized: Vec<i32>,
    /// What the next sign-ins there fail with.
    lost: Vec<TgError>,
    asked: Vec<(Option<i32>, u64, u64)>,
}

impl FileSource for Server {
    async fn get(
        &mut self,
        dc: Option<i32>,
        offset: u64,
        limit: u64,
    ) -> Result<tl::enums::upload::File, TgError> {
        self.asked.push((dc, offset, limit));
        assert!(offset.is_multiple_of(1024), "offset");
        assert!(
            limit > 0 && limit.is_multiple_of(1024) && limit <= BLOCK,
            "{limit}"
        );
        assert_eq!(offset / BLOCK, (offset + limit - 1) / BLOCK, "crosses");
        if !self.errors.is_empty() {
            return Err(self.errors.remove(0));
        }
        let from = (offset as usize).min(self.data.len());
        let mut to = (from + limit as usize).min(self.data.len());
        if self.short > 0 {
            self.short -= 1;
            to = from + (to - from) / 2;
        }
        Ok(tl::types::upload::File {
            r#type: tl::enums::storage::FileType::FileUnknown,
            mtime: 0,
            bytes: self.data[from..to].to_vec(),
        }
        .into())
    }

    async fn refresh(&mut self) -> Result<(), TgError> {
        self.refreshed += 1;
        Ok(())
    }

    async fn authorize(&mut self, dc: i32) -> Result<(), TgError> {
        self.authorized.push(dc);
        if self.lost.is_empty() {
            Ok(())
        } else {
            Err(self.lost.remove(0))
        }
    }
}

fn server(size: usize) -> Server {
    Server {
        data: (0..size).map(|i| (i % 251) as u8).collect(),
        ..Server::default()
    }
}

async fn read(download: &mut Download<Server>, start: u64, len: u64) -> Result<Vec<u8>, TgError> {
    let mut out = Vec::new();
    download
        .read(start, len, |bytes| {
            out.extend_from_slice(bytes);
            Ok(())
        })
        .await?;
    Ok(out)
}

#[tokio::test]
async fn any_range_comes_back_byte_for_byte() {
    let size = 2 * BLOCK as usize + 5000;
    let mut download = Download::new(server(size), None);
    let edges = [0, 1, 1023, 1024, 1025, BLOCK - 1, BLOCK, BLOCK + 1];
    let tail = [size as u64 - 1025, size as u64 - 1];
    for start in edges.into_iter().chain(tail) {
        for len in [1, 1023, 1024, 1025, BLOCK - 1, BLOCK, BLOCK + 1] {
            let len = len.min(size as u64 - start);
            let got = read(&mut download, start, len).await.unwrap();
            let from = start as usize;
            let expected = &download.source.data[from..from + len as usize];
            assert!(got == expected, "{start}+{len}");
        }
    }
}

#[tokio::test]
async fn a_range_past_the_end_is_an_error() {
    let mut download = Download::new(server(3000), None);
    assert_eq!(
        read(&mut download, 2000, 2000).await,
        Err(TgError::Protocol)
    );
}

#[tokio::test]
async fn it_follows_the_file_and_signs_in_there() {
    let mut fake = server(3000);
    fake.errors = vec![TgError::FileMigrate { dc: 4 }, TgError::NotAuthorizedInDc];
    let mut download = Download::new(fake, Some(2));
    assert_eq!(read(&mut download, 0, 3000).await.unwrap().len(), 3000);
    assert_eq!(download.source.authorized, [4]);
    assert_eq!(download.dc, Some(4));
}

#[tokio::test]
async fn an_expired_reference_is_read_again_only_once() {
    let mut fake = server(3000);
    fake.errors = vec![TgError::FileReferenceExpired];
    let mut download = Download::new(fake, None);
    read(&mut download, 0, 10).await.unwrap();
    assert_eq!(download.source.refreshed, 1);

    download.source.errors = vec![TgError::FileReferenceExpired; 2];
    let error = read(&mut download, 0, 10).await;
    assert_eq!(error, Err(TgError::FileReferenceExpired));
    assert_eq!(download.source.refreshed, 2);
}

#[tokio::test]
async fn a_cdn_redirect_is_an_error() {
    struct Redirect;
    impl FileSource for Redirect {
        async fn get(
            &mut self,
            _: Option<i32>,
            _: u64,
            _: u64,
        ) -> Result<tl::enums::upload::File, TgError> {
            Ok(tl::types::upload::FileCdnRedirect {
                dc_id: 203,
                file_token: Vec::new(),
                encryption_key: Vec::new(),
                encryption_iv: Vec::new(),
                file_hashes: Vec::new(),
            }
            .into())
        }
        async fn refresh(&mut self) -> Result<(), TgError> {
            Ok(())
        }
        async fn authorize(&mut self, _: i32) -> Result<(), TgError> {
            Ok(())
        }
    }
    let result = Download::new(Redirect, None).read(0, 1, |_| Ok(())).await;
    assert_eq!(result, Err(TgError::Protocol));
}

#[tokio::test]
async fn a_short_answer_in_the_middle_loses_nothing() {
    let mut fake = server(600_000);
    fake.short = 2;
    let mut download = Download::new(fake, None);
    let got = read(&mut download, 100, 599_000).await.unwrap();
    assert!(got == download.source.data[100..599_100]);
}

#[tokio::test]
async fn a_second_move_or_sign_in_is_an_error() {
    let moved = TgError::FileMigrate { dc: 5 };
    for errors in [
        vec![TgError::FileMigrate { dc: 4 }, moved],
        vec![TgError::NotAuthorizedInDc; 2],
    ] {
        let mut fake = server(3000);
        let last = errors[1].clone();
        fake.errors = errors;
        let mut download = Download::new(fake, Some(2));
        assert_eq!(read(&mut download, 0, 10).await, Err(last));
        assert_eq!(download.source.asked.len(), 2);
    }
}

#[tokio::test]
async fn a_lost_sign_in_is_done_again_as_a_whole_only_once() {
    for (lost, tries, answer) in [
        (vec![TgError::Timeout], 2, Ok(10)),
        (vec![TgError::Unanswered], 2, Ok(10)),
        (vec![TgError::Network], 2, Ok(10)),
        (vec![TgError::Timeout; 2], 2, Err(TgError::Timeout)),
        (vec![TgError::Frozen], 1, Err(TgError::Frozen)),
    ] {
        let mut fake = server(3000);
        fake.errors = vec![TgError::NotAuthorizedInDc];
        fake.lost = lost;
        let mut download = Download::new(fake, Some(4));
        let read = read(&mut download, 0, 10).await;
        assert_eq!(read.map(|bytes| bytes.len()), answer);
        assert_eq!(download.source.authorized.len(), tries);
    }
}
