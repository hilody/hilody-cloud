/// Between the DTOs of the bindings and the types of `telegram_client.dart`.
/// Enums go by name; a test holds the names of both sides together.
library;

import 'package:hilody_telegram_native/telegram_client.dart';

import 'rust/api/types.dart';

/// Anything that is not an answer of the library — a panic, a wrong type, a
/// library that does not load — is `network`: every other kind could blame a chat.
TelegramFailure failureOf(Object error) => switch (error) {
  TelegramFailure() => error,
  FailureDto(:final kind, :final seconds, :final code) => TelegramFailure(
    TelegramFailureKind.values.byName(kind.name),
    seconds: seconds,
    code: code,
  ),
  _ => const TelegramFailure(TelegramFailureKind.network),
};

TgChatId chatIdOf(ChatIdDto dto) =>
    (kind: TgChatKind.values.byName(dto.kind.name), id: dto.id);

ChatIdDto chatIdDto(TgChatId chat) =>
    ChatIdDto(kind: ChatKindDto.values.byName(chat.kind.name), id: chat.id);

List<ChatIdDto> chatIdDtos(List<TgChatId> chats) => [
  for (final chat in chats) chatIdDto(chat),
];

List<(ChatIdDto, int)> hashesOf(Map<TgChatId, int> hashes) => [
  for (final MapEntry(:key, :value) in hashes.entries) (chatIdDto(key), value),
];

FilterDto filterDto(TgFilter filter) => FilterDto.values.byName(filter.name);

TgAdMediaKind adMediaKindOf(AdMediaKindDto kind) =>
    TgAdMediaKind.values.byName(kind.name);

TgUser userOf(UserDto dto) =>
    TgUser(id: dto.id, name: dto.name, username: dto.username);

SignInStep stepOf(SignInStepDto dto) => switch (dto) {
  SignInStepDto(:final code?) => SignInCode(
    via: CodeVia.values.byName(code.via.name),
    kind: CodeKind.values.byName(code.kind.name),
    length: code.length,
    wait: code.wait,
    canResend: code.canResend,
    target: code.target,
  ),
  SignInStepDto(:final password?) => SignInPassword(hint: password.hint),
  SignInStepDto(:final qrLink?, :final qrLeft) => SignInQr(
    qrLink,
    left: qrLeft == null ? null : Duration(seconds: qrLeft),
  ),
  SignInStepDto(:final done?) => SignInDone(userOf(done)),
  _ => throw const TelegramFailure(TelegramFailureKind.network),
};

TgChat chatFrom(ChatDto dto) => TgChat(
  id: chatIdOf(dto.id),
  title: dto.title,
  forum: dto.forum,
  accessHash: dto.accessHash,
  restriction: dto.restriction,
  supergroup: dto.supergroup,
  bot: dto.bot,
);

DateTime timeOf(int seconds) =>
    DateTime.fromMillisecondsSinceEpoch(seconds * 1000, isUtc: true);

TgFile fileOf(FileDto dto) {
  final duration = dto.duration;
  final date = dto.date;
  return TgFile(
    chat: chatIdOf(dto.chat),
    message: dto.message,
    documentId: dto.documentId,
    size: dto.size,
    mimeType: dto.mimeType,
    restricted: dto.restricted,
    noForwards: dto.noForwards,
    ttlPeriod: dto.ttlPeriod,
    ttlSeconds: dto.ttlSeconds,
    name: dto.name,
    title: dto.title,
    performer: dto.performer,
    duration: duration == null ? null : Duration(seconds: duration),
    date: date == null ? null : timeOf(date),
    music: dto.music,
    voice: dto.voice,
    topic: dto.topic,
  );
}

TgMark markOf(MarkDto dto) => TgMark(dto.pts, qts: dto.qts, date: dto.date);

MarkDto markDto(TgMark mark) =>
    MarkDto(pts: mark.pts, qts: mark.qts, date: mark.date);

/// [photo] and [media] are converted by the client, which keeps their handles.
TgSponsored sponsoredOf(
  SponsoredDto dto, {
  required TgFile? photo,
  required TgAdMedia? media,
}) => TgSponsored(
  randomId: dto.randomId,
  url: dto.url,
  title: dto.title,
  message: dto.message,
  buttonText: dto.buttonText,
  links: [
    for (final link in dto.links)
      TgTextLink(link.offset, link.length, link.url),
  ],
  photo: photo,
  media: media,
  color: dto.color,
  accent: dto.accent,
  accentDark: dto.accentDark,
  recommended: dto.recommended,
  canReport: dto.canReport,
  sponsorInfo: dto.sponsorInfo,
  additionalInfo: dto.additionalInfo,
);

TgReportStep reportStepOf(ReportStepDto dto) {
  final done = dto.done;
  if (done != null) {
    return TgReportDone(TgReportOutcome.values.byName(done.name));
  }
  return TgReportChoose(dto.title, [
    for (final option in dto.options)
      TgReportOption(option.text, option.option),
  ]);
}

TgBot botOf(BotDto dto) => TgBot(
  id: dto.id,
  accessHash: dto.accessHash,
  name: dto.name,
  username: dto.username,
);

/// [file] is converted by the client, which keeps its handle.
TgBotMessage botMessageOf(BotMessageDto dto, {required TgFile? file}) {
  final edited = dto.editDate;
  return TgBotMessage(
    id: dto.id,
    fromBot: dto.fromBot,
    text: dto.text,
    date: timeOf(dto.date),
    editDate: edited == null ? null : timeOf(edited),
    file: file,
    buttons: [
      for (final row in dto.buttons)
        [
          for (final button in row)
            TgButton(
              button.text,
              TgButtonKind.values.byName(button.kind.name),
              data: button.data,
            ),
        ],
    ],
  );
}

TgInlinePage inlinePageOf(InlinePageDto dto) => TgInlinePage([
  for (final result in dto.results)
    TgInlineResult(
      id: result.id,
      title: result.title,
      description: result.description,
      text: result.text,
      photo: result.photo,
    ),
], next: dto.next);
