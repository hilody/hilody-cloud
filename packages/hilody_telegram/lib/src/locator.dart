import 'telegram_client.dart';

/// `<chat>/<message>/<name>.<extension>`. The chat is `u`, `g` or `c` and its
/// number, and `.<topic>` for a topic of a group.
final _shape = RegExp(
  r'^([ugc])([0-9]{1,18})(?:\.[0-9]+)?/([0-9]{1,10})/[^/]+$',
);

/// The message a locator names, or null when it has another shape.
(TgChatId, int)? parseLocator(String locator) {
  final match = _shape.firstMatch(locator);
  if (match == null) return null;
  final kind = switch (match[1]) {
    'u' => TgChatKind.user,
    'g' => TgChatKind.group,
    _ => TgChatKind.channel,
  };
  return ((kind: kind, id: int.parse(match[2]!)), int.parse(match[3]!));
}
