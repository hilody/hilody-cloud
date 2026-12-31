/// Links to one message, as people copy them from Telegram.
library;

/// One message of a channel: [username] or [channel] names it, never both.
final class TgPostLink {
  const TgPostLink({
    this.username,
    this.channel,
    this.topic,
    required this.message,
  });
  final String? username;
  final int? channel;

  /// The forum topic, when the link names one.
  final int? topic;
  final int message;

  /// A link names a channel: nothing of it is shown.
  @override
  String toString() => 'TgPostLink($message)';
}

sealed class PostLink {
  const PostLink();
}

final class PostLinkRead extends PostLink {
  const PostLinkRead(this.link);
  final TgPostLink link;
}

/// Joins a chat instead of naming a message.
final class PostLinkInvite extends PostLink {
  const PostLinkInvite();
}

final class PostLinkInvalid extends PostLink {
  const PostLinkInvalid();
}

const _invalid = PostLinkInvalid();
const _hosts = {'t.me', 'telegram.me', 'www.t.me', 'www.telegram.me'};
final _username = RegExp(r'^[A-Za-z][A-Za-z0-9_]{3,31}$');
final _digits = RegExp(r'^[0-9]{1,18}$');

int? _number(String? text, [int max = 0x7fffffff]) {
  if (text == null || !_digits.hasMatch(text)) return null;
  final value = int.parse(text);
  return value > 0 && value <= max ? value : null;
}

PostLink parsePostLink(String text) {
  var pasted = text.trim();
  if (!pasted.contains('://')) pasted = 'https://$pasted';
  final uri = Uri.tryParse(pasted);
  if (uri == null) return _invalid;
  try {
    return switch (uri.scheme) {
      'http' || 'https' => _web(uri),
      'tg' => _app(uri),
      _ => _invalid,
    };
  } on FormatException {
    // A broken percent escape is only found when the parts are read.
    return _invalid;
  }
}

PostLink _web(Uri uri) {
  // The parsed host: `t.me.example.com` and `t.me@example.com` are others.
  if (!_hosts.contains(uri.host)) return _invalid;
  final parts = [
    for (final part in uri.pathSegments)
      if (part.isNotEmpty) part,
  ];
  if (parts.isEmpty) return _invalid;
  if (parts.first.startsWith('+') || parts.first == 'joinchat') {
    return const PostLinkInvite();
  }
  final private = parts.first == 'c';
  final rest = private ? parts.sublist(1) : parts;
  // A topic id may sit between the chat and the message.
  if (rest.length != 2 && rest.length != 3) return _invalid;
  return _read(
    channel: private ? rest.first : null,
    username: private ? null : rest.first,
    topic: rest.length == 3 ? rest[1] : null,
    message: rest.last,
  );
}

PostLink _app(Uri uri) {
  final query = uri.queryParameters;
  return switch (uri.host) {
    'join' => const PostLinkInvite(),
    'privatepost' => _read(
      channel: query['channel'] ?? '',
      topic: query['topic'] ?? query['thread'],
      message: query['post'],
    ),
    'resolve' => _read(
      username: query['domain'] ?? '',
      topic: query['topic'] ?? query['thread'],
      message: query['post'],
    ),
    _ => _invalid,
  };
}

PostLink _read({
  String? channel,
  String? username,
  String? topic,
  String? message,
}) {
  final post = _number(message);
  final id = _number(channel, 999999999999999999);
  final thread = _number(topic);
  if (post == null ||
      (channel != null && id == null) ||
      (username != null && !_username.hasMatch(username)) ||
      (topic != null && thread == null)) {
    return _invalid;
  }
  return PostLinkRead(
    TgPostLink(username: username, channel: id, topic: thread, message: post),
  );
}
