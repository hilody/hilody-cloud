import 'telegram_client.dart';

/// `<chat>/<message>/<name>.<extension>`. The chat is `u`, `g` or `c` and its
/// number, and `.<topic>` for a topic of a group.
final _shape = RegExp(
  r'^([ugc])([0-9]{1,18})(?:\.[0-9]+)?/([0-9]{1,10})/[^/]+$',
);

final _folder = RegExp(r'^([ugc])([0-9]{1,18})(?:\.([0-9]{1,10}))?$');

TgChatKind _kind(String letter) => switch (letter) {
  'u' => TgChatKind.user,
  'g' => TgChatKind.group,
  _ => TgChatKind.channel,
};

/// The message a locator names, or null when it has another shape.
(TgChatId, int)? parseLocator(String locator) {
  final match = _shape.firstMatch(locator);
  if (match == null) return null;
  return (
    (kind: _kind(match[1]!), id: int.parse(match[2]!)),
    int.parse(match[3]!),
  );
}

/// The first part of a locator: the key of a library folder.
String folderKey(TgChatId chat, [int? topic]) {
  final letter = switch (chat.kind) {
    TgChatKind.user => 'u',
    TgChatKind.group => 'g',
    TgChatKind.channel => 'c',
  };
  return '$letter${chat.id}${topic == null ? '' : '.$topic'}';
}

/// What [folderKey] was made of, or null when it has another shape.
(TgChatId, int?)? parseFolderKey(String key) {
  final match = _folder.firstMatch(key);
  if (match == null) return null;
  return (
    (kind: _kind(match[1]!), id: int.parse(match[2]!)),
    match[3] == null ? null : int.parse(match[3]!),
  );
}

/// [name] comes from `songName`.
String buildLocator(String folder, int message, String name) =>
    '$folder/$message/$name';
