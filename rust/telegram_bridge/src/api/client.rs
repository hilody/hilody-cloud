//! One `telegram_core` client behind one opaque object. Each call runs as a task
//! of its own, so that a panic fails it alone.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use flutter_rust_bridge::frb;
use telegram_core::client::types::ChatId;
use telegram_core::client::{Changes, Client, Config};
use telegram_core::connection::Limits;
use telegram_core::Env;

use super::runtime::guard;
use super::types::*;
use crate::frb_generated::StreamSink;

/// The version of this library. Calling it proves it is loaded.
#[frb(sync)]
pub fn bridge_version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

/// Where session changes go: nowhere until Dart listens, and after the close.
type Slot = Arc<Mutex<Option<StreamSink<Vec<u8>>>>>;

fn locked(slot: &Slot) -> MutexGuard<'_, Option<StreamSink<Vec<u8>>>> {
    slot.lock().unwrap_or_else(PoisonError::into_inner)
}

#[frb(opaque)]
pub struct BridgeClient {
    client: Arc<Client>,
    sink: Slot,
}

impl BridgeClient {
    /// A client of the real servers. Nothing is sent before the first request.
    #[frb(sync)]
    pub fn new(api_id: i32, api_hash: String) -> BridgeClient {
        Self::with(Config {
            env: Env::Prod,
            api_id,
            api_hash,
            limits: Limits::default(),
            dcs: Vec::new(),
        })
    }

    #[frb(ignore)]
    fn with(config: Config) -> Self {
        let sink = Slot::default();
        let out = Arc::clone(&sink);
        // Called inside a request: adding to a stream only posts a message.
        let changes: Changes = Arc::new(move |bytes| {
            if let Some(sink) = locked(&out).as_ref() {
                // Fails only once Dart no longer listens.
                let _ = sink.add(bytes.to_vec());
            }
        });
        Self {
            client: Arc::new(Client::new(config, changes)),
            sink,
        }
    }

    /// The whole session, each time it changes. Ends once the client is closed,
    /// after its last change. Call it before any other call.
    #[frb(sync)]
    pub fn changes(&self, sink: StreamSink<Vec<u8>>) {
        *locked(&self.sink) = Some(sink);
    }

    pub async fn open(&self, mut login: Option<Vec<u8>>) -> Result<(), FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move {
            let answer = client.open(login.as_deref()).await;
            // The session is the account: no copy is left behind.
            if let Some(login) = login.as_mut() {
                login.fill(0);
            }
            answer
        })
        .await
        .map_err(FailureDto::from)
    }

    pub async fn me(&self) -> Result<UserDto, FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move { client.me().await.map(Into::into) })
            .await
            .map_err(FailureDto::from)
    }

    pub async fn log_out(&self) -> Result<(), FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move { client.log_out().await })
            .await
            .map_err(FailureDto::from)
    }

    pub async fn sign_in_bot(&self, token: String) -> Result<SignInStepDto, FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move { client.sign_in_bot(token).await.map(Into::into) })
            .await
            .map_err(FailureDto::from)
    }

    pub async fn send_code(&self, phone: String) -> Result<SignInStepDto, FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move { client.send_code(phone).await.map(Into::into) })
            .await
            .map_err(FailureDto::from)
    }

    pub async fn resend_code(&self) -> Result<SignInStepDto, FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move { client.resend_code().await.map(Into::into) })
            .await
            .map_err(FailureDto::from)
    }

    pub async fn submit_code(&self, code: String) -> Result<SignInStepDto, FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move { client.submit_code(code).await.map(Into::into) })
            .await
            .map_err(FailureDto::from)
    }

    pub async fn submit_password(&self, password: String) -> Result<SignInStepDto, FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move { client.submit_password(password).await.map(Into::into) })
            .await
            .map_err(FailureDto::from)
    }

    pub async fn qr_next(&self) -> Result<SignInStepDto, FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move { client.qr_next().await.map(Into::into) })
            .await
            .map_err(FailureDto::from)
    }

    pub async fn cancel_sign_in(&self) -> Result<bool, FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move { client.cancel_sign_in().await })
            .await
            .map_err(FailureDto::from)
    }

    pub async fn file(&self, chat: ChatIdDto, message: i32) -> Result<Option<FileDto>, FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move {
            let file = client.file(chat.into(), message).await?;
            Ok(file.map(FileDto::from))
        })
        .await
        .map_err(FailureDto::from)
    }

    pub async fn read_part(
        &self,
        handle: HandleDto,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<u8>, FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move {
            // A negative number is no part of a file: the core refuses a zero limit.
            let offset = u64::try_from(offset).unwrap_or(0);
            let limit = u64::try_from(limit).unwrap_or(0);
            client.part(&file_of(handle), offset, limit).await
        })
        .await
        .map_err(FailureDto::from)
    }

    pub async fn thumbnail(&self, handle: HandleDto) -> Result<Option<Vec<u8>>, FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move { client.thumbnail(&file_of(handle)).await })
            .await
            .map_err(FailureDto::from)
    }

    pub async fn chat_of(
        &self,
        username: Option<String>,
        channel: Option<i64>,
    ) -> Result<ChatDto, FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move {
            let chat = client.chat_of(username.as_deref(), channel).await?;
            Ok(chat.into())
        })
        .await
        .map_err(FailureDto::from)
    }

    pub async fn channels(&self, chats: Vec<ChatIdDto>) -> Result<Vec<ChatDto>, FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move {
            let chats: Vec<ChatId> = all(chats);
            Ok(all(client.channels(&chats).await?))
        })
        .await
        .map_err(FailureDto::from)
    }

    pub async fn messages_by_id(
        &self,
        chat: ChatIdDto,
        ids: Vec<i32>,
    ) -> Result<IdPageDto, FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move {
            let page = client.messages_by_id(chat.into(), &ids).await?;
            Ok(page.into())
        })
        .await
        .map_err(FailureDto::from)
    }

    pub async fn mark(&self, channel: Option<ChatIdDto>) -> Result<MarkDto, FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move {
            let mark = client.mark(channel.map(ChatId::from)).await?;
            Ok(mark.into())
        })
        .await
        .map_err(FailureDto::from)
    }

    pub async fn changes_since(
        &self,
        chat: ChatIdDto,
        since: MarkDto,
    ) -> Result<ChangesDto, FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move {
            let changes = client.changes(chat.into(), since.into()).await?;
            Ok(changes.into())
        })
        .await
        .map_err(FailureDto::from)
    }

    pub async fn started_by(&self, code: String, since: MarkDto) -> Result<WritersDto, FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move {
            let found = client.started_by(&code, since.into()).await?;
            Ok(found.into())
        })
        .await
        .map_err(FailureDto::from)
    }

    pub async fn topic_titles(
        &self,
        chat: ChatIdDto,
        topics: Vec<i32>,
    ) -> Result<HashMap<i32, String>, FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move {
            let titles = client.topic_titles(chat.into(), topics).await?;
            Ok(titles.into_iter().collect())
        })
        .await
        .map_err(FailureDto::from)
    }

    pub async fn chats(&self, token: Option<String>) -> Result<ChatPageDto, FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move {
            let page = client.chats(token.as_deref()).await?;
            Ok(page.into())
        })
        .await
        .map_err(FailureDto::from)
    }

    #[frb(sync)]
    pub fn remember(&self, hashes: Vec<(ChatIdDto, i64)>) {
        self.client
            .remember(hashes.into_iter().map(|(chat, hash)| (chat.into(), hash)));
    }

    pub async fn marks(&self, chats: Vec<ChatIdDto>) -> Result<Vec<(ChatIdDto, i32)>, FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move {
            let chats: Vec<ChatId> = all(chats);
            let marks = client.marks(&chats).await?;
            Ok(marks
                .into_iter()
                .map(|(chat, number)| (chat.into(), number))
                .collect())
        })
        .await
        .map_err(FailureDto::from)
    }

    pub async fn files(
        &self,
        chat: ChatIdDto,
        filter: FilterDto,
        before: Option<i32>,
        limit: i32,
        query: String,
    ) -> Result<FilterPageDto, FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move {
            let page = client
                .files(chat.into(), filter.into(), before, limit, &query)
                .await?;
            Ok(page.into())
        })
        .await
        .map_err(FailureDto::from)
    }

    pub async fn search_files(
        &self,
        query: String,
        filter: FilterDto,
        token: Option<String>,
        limit: i32,
    ) -> Result<SearchPageDto, FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move {
            let page = client
                .search_files(&query, filter.into(), token.as_deref(), limit)
                .await?;
            Ok(page.into())
        })
        .await
        .map_err(FailureDto::from)
    }

    pub async fn files_before(
        &self,
        chat: ChatIdDto,
        message: i32,
    ) -> Result<Vec<FileDto>, FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move { Ok(all(client.files_before(chat.into(), message).await?)) })
            .await
            .map_err(FailureDto::from)
    }

    pub async fn sponsored(&self, chat: ChatIdDto) -> Result<SponsoredPageDto, FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move {
            let page = client.sponsored(chat.into()).await?;
            Ok(page.into())
        })
        .await
        .map_err(FailureDto::from)
    }

    pub async fn sponsored_viewed(&self, random_id: Vec<u8>) -> Result<(), FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move { client.sponsored_viewed(&random_id).await })
            .await
            .map_err(FailureDto::from)
    }

    pub async fn sponsored_clicked(
        &self,
        random_id: Vec<u8>,
        media: bool,
        fullscreen: bool,
    ) -> Result<(), FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move {
            client
                .sponsored_clicked(&random_id, media, fullscreen)
                .await
        })
        .await
        .map_err(FailureDto::from)
    }

    pub async fn report_sponsored(
        &self,
        random_id: Vec<u8>,
        option: Vec<u8>,
    ) -> Result<ReportStepDto, FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move {
            let step = client.report_sponsored(&random_id, &option).await?;
            Ok(step.into())
        })
        .await
        .map_err(FailureDto::from)
    }

    pub async fn find_bot(&self, username: String) -> Result<BotDto, FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move { client.find_bot(&username).await.map(Into::into) })
            .await
            .map_err(FailureDto::from)
    }

    pub async fn open_bot(&self, id: i64, access_hash: i64) -> Result<BotDto, FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move { client.open_bot(id, access_hash).await.map(Into::into) })
            .await
            .map_err(FailureDto::from)
    }

    /// `bot`, here and below, is the id of one `find_bot` or `open_bot`
    /// returned.
    /// True: cut short of `after`.
    pub async fn bot_messages(
        &self,
        bot: i64,
        after: i32,
    ) -> Result<(Vec<BotMessageDto>, bool), FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move {
            let bot = client.bot(bot)?;
            let (messages, cut) = client.bot_messages(&bot, after).await?;
            Ok((all(messages), cut))
        })
        .await
        .map_err(FailureDto::from)
    }

    pub async fn bot_message(
        &self,
        bot: i64,
        id: i32,
    ) -> Result<Option<BotMessageDto>, FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move {
            let bot = client.bot(bot)?;
            let found = client.bot_message(&bot, id).await?;
            Ok(found.map(BotMessageDto::from))
        })
        .await
        .map_err(FailureDto::from)
    }

    pub async fn ask_inline(
        &self,
        bot: i64,
        text: String,
        offset: String,
    ) -> Result<Option<InlinePageDto>, FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move {
            let bot = client.bot(bot)?;
            let page = client.ask_inline(&bot, &text, &offset).await?;
            Ok(page.map(InlinePageDto::from))
        })
        .await
        .map_err(FailureDto::from)
    }

    pub async fn send_text(&self, bot: i64, text: String) -> Result<SentDto, FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move {
            let bot = client.bot(bot)?;
            Ok(client.send_text(&bot, &text).await?.into())
        })
        .await
        .map_err(FailureDto::from)
    }

    pub async fn press(
        &self,
        bot: i64,
        message: i32,
        data: Vec<u8>,
    ) -> Result<Option<String>, FailureDto> {
        let client = Arc::clone(&self.client);
        guard(async move {
            let bot = client.bot(bot)?;
            client.press(&bot, message, &data).await
        })
        .await
        .map_err(FailureDto::from)
    }

    pub async fn close(&self) -> Result<(), FailureDto> {
        let (client, slot) = (Arc::clone(&self.client), Arc::clone(&self.sink));
        guard(async move {
            client.close().await;
            // Dropping the sink ends the stream, behind what it still holds.
            locked(&slot).take();
            Ok(())
        })
        .await
        .map_err(FailureDto::from)
    }
}

#[cfg(test)]
#[path = "client_tests.rs"]
mod tests;
