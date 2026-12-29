//! Byte ranges of a file through `upload.getFile`.

use grammers_tl_types as tl;

use crate::error::TgError;

/// A request may not cross a multiple of this.
pub const BLOCK: u64 = 1024 * 1024;
/// Offsets and limits are multiples of this (`precise`).
const ALIGN: u64 = 1024;
const FIRST_SIZE: u64 = 128 * 1024;
const MAX_SIZE: u64 = 512 * 1024;

/// Offset and limit of the request that starts serving `pos`.
pub fn plan(pos: u64, end: u64, size: u64) -> (u64, u64) {
    let offset = pos - pos % ALIGN;
    let want = (end - offset).min(size).next_multiple_of(ALIGN);
    let block_end = offset - offset % BLOCK + BLOCK;
    (offset, want.min(block_end - offset))
}

#[allow(async_fn_in_trait)]
pub trait FileSource {
    /// Where the bytes of the current file are and how to name it.
    async fn get(
        &mut self,
        dc: Option<i32>,
        offset: u64,
        limit: u64,
    ) -> Result<tl::enums::upload::File, TgError>;
    /// Reads the message again for a fresh file reference.
    async fn refresh(&mut self) -> Result<(), TgError>;
    /// Makes this login known to another datacenter.
    async fn authorize(&mut self, dc: i32) -> Result<(), TgError>;
}

pub struct Download<S> {
    pub source: S,
    /// Where the file lives; `None` is the home datacenter.
    pub dc: Option<i32>,
}

impl<S: FileSource> Download<S> {
    pub fn new(source: S, dc: Option<i32>) -> Self {
        Self { source, dc }
    }

    /// One request, going where the server says the file is.
    pub(crate) async fn request(&mut self, offset: u64, limit: u64) -> Result<Vec<u8>, TgError> {
        let (mut moved, mut refreshed, mut authorized) = (false, false, false);
        loop {
            match self.source.get(self.dc, offset, limit).await {
                Ok(tl::enums::upload::File::File(file)) => return Ok(file.bytes),
                // `cdn_supported` is off, so this is a server we do not follow.
                Ok(tl::enums::upload::File::CdnRedirect(_)) => return Err(TgError::Protocol),
                Err(TgError::FileMigrate { dc }) if !moved => {
                    moved = true;
                    self.dc = Some(dc);
                }
                Err(TgError::FileReferenceExpired) if !refreshed => {
                    refreshed = true;
                    self.source.refresh().await?;
                }
                Err(TgError::NotAuthorizedInDc) if !authorized => {
                    authorized = true;
                    let dc = self.dc.ok_or(TgError::NotAuthorizedInDc)?;
                    // The import is sent once and its export is spent with
                    // it: after a lost one, do both again.
                    match self.source.authorize(dc).await {
                        Err(
                            TgError::Timeout
                            | TgError::Unanswered
                            | TgError::Network
                            | TgError::Transport { .. },
                        ) => {
                            self.source.authorize(dc).await?;
                        }
                        done => done?,
                    }
                }
                Err(error) => return Err(error),
            }
        }
    }

    /// Hands `len` bytes from `start` to `sink`, growing the requests.
    /// A file that ends early is an error.
    pub async fn read(
        &mut self,
        start: u64,
        len: u64,
        mut sink: impl FnMut(&[u8]) -> Result<(), TgError>,
    ) -> Result<(), TgError> {
        let end = start.checked_add(len).ok_or(TgError::Protocol)?;
        let mut pos = start;
        let mut size = FIRST_SIZE;
        while pos < end {
            let (offset, limit) = plan(pos, end, size);
            let bytes = self.request(offset, limit).await?;
            let skip = (pos - offset) as usize;
            let take = bytes.len().saturating_sub(skip).min((end - pos) as usize);
            if take == 0 {
                return Err(TgError::Protocol);
            }
            sink(&bytes[skip..skip + take])?;
            pos += take as u64;
            size = (size * 2).min(MAX_SIZE);
        }
        Ok(())
    }
}
