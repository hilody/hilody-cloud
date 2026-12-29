//! The bytes of a file.

use grammers_tl_types as tl;
use grammers_tl_types::functions as f;

use super::types::{Handle, TgFile, Thumb};
use super::{Client, Failure, FailureKind};
use crate::connection::Connection;
use crate::download::{Download, FileSource, BLOCK};
use crate::error::TgError;

struct Source<'a> {
    connection: &'a Connection,
    handle: &'a Handle,
    size_type: &'a str,
}

impl FileSource for Source<'_> {
    async fn get(
        &mut self,
        dc: Option<i32>,
        offset: u64,
        limit: u64,
    ) -> Result<tl::enums::upload::File, TgError> {
        let handle = self.handle;
        let location = if handle.photo {
            tl::types::InputPhotoFileLocation {
                id: handle.id,
                access_hash: handle.access_hash,
                file_reference: handle.file_reference.clone(),
                thumb_size: self.size_type.to_owned(),
            }
            .into()
        } else {
            tl::types::InputDocumentFileLocation {
                id: handle.id,
                access_hash: handle.access_hash,
                file_reference: handle.file_reference.clone(),
                thumb_size: self.size_type.to_owned(),
            }
            .into()
        };
        let request = f::upload::GetFile {
            precise: true,
            cdn_supported: false,
            location,
            offset: i64::try_from(offset).map_err(|_| TgError::Protocol)?,
            limit: i32::try_from(limit).map_err(|_| TgError::Protocol)?,
        };
        self.connection.invoke(dc, &request).await
    }

    /// The caller reads the message again.
    async fn refresh(&mut self) -> Result<(), TgError> {
        Err(TgError::FileReferenceExpired)
    }

    async fn authorize(&mut self, dc: i32) -> Result<(), TgError> {
        let export = f::auth::ExportAuthorization { dc_id: dc };
        let tl::enums::auth::ExportedAuthorization::Authorization(exported) =
            self.connection.invoke(None, &export).await?;
        let import = f::auth::ImportAuthorization {
            id: exported.id,
            bytes: exported.bytes,
        };
        self.connection.invoke(Some(dc), &import).await?;
        Ok(())
    }
}

impl Client {
    /// One `upload.getFile`: `offset` and `limit` are multiples of 1 KB and the
    /// bytes asked stay inside one block of 1 MB.
    pub async fn part(&self, file: &TgFile, offset: u64, limit: u64) -> Result<Vec<u8>, Failure> {
        self.run(async {
            let whole = offset.is_multiple_of(1024)
                && limit.is_multiple_of(1024)
                && limit > 0
                && limit <= BLOCK - offset % BLOCK;
            if !whole {
                return Err(TgError::Protocol.into());
            }
            let link = self.signed_in()?;
            let source = Source {
                connection: &link.connection,
                handle: &file.handle,
                size_type: &file.handle.size_type,
            };
            let mut download = Download::new(source, Some(file.handle.dc));
            download.request(offset, limit).await.map_err(|error| {
                // Refused by a name not known here: about this file, not the account.
                let refused = matches!(error, TgError::Rpc { code: 400, .. });
                let failure = Failure::from(error);
                match failure.kind {
                    FailureKind::Network if refused => Failure {
                        kind: FailureKind::Protocol,
                        ..failure
                    },
                    _ => failure,
                }
            })
        })
        .await
    }

    /// The preview of a file, or the picture itself.
    pub async fn thumbnail(&self, file: &TgFile) -> Result<Option<Vec<u8>>, Failure> {
        self.run(async {
            let (size_type, size) = match &file.handle.thumb {
                None => return Ok(None),
                Some(Thumb::Bytes(bytes)) => return Ok(Some(bytes.clone())),
                Some(Thumb::Stored { size_type, size }) => (size_type, *size),
            };
            let link = self.signed_in()?;
            let source = Source {
                connection: &link.connection,
                handle: &file.handle,
                size_type,
            };
            let mut bytes = Vec::new();
            Download::new(source, Some(file.handle.dc))
                .read(0, size, |part| {
                    bytes.extend_from_slice(part);
                    Ok(())
                })
                .await?;
            Ok(Some(bytes))
        })
        .await
    }
}
