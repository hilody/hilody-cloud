import 'dart:typed_data';

/// The only door to the connection library. One object is one connection.
/// Every failed call throws a [TelegramFailure].
abstract interface class TelegramClient {
  /// Two connections with the key of one login make Telegram revoke it.
  Future<void> open(TelegramLogin login);

  /// A key or the home datacenter changed: what [open] takes next time. Every
  /// change must be delivered before [close] completes.
  Stream<TelegramLogin> get loginChanges;

  Future<TgUser> me();
  Future<void> logOut();

  /// The file of a message; null when the message is gone.
  Future<TgFile?> file(TgChatId chat, int message);

  /// One `upload.getFile`: [offset] and [limit] are multiples of 1 KB and the
  /// bytes asked stay inside one block of 1 MB.
  Future<Uint8List> part(TgFile file, int offset, int limit);
  Future<Uint8List?> thumbnail(TgFile file);

  /// Completes once the connection is fully closed; pending calls fail as
  /// `closed`. No call follows. When it throws, the key counts as still in use
  /// and it is called again.
  Future<void> close();
}

typedef TelegramClientFactory = TelegramClient Function();

/// The session of one account: whoever holds it acts as that account.
final class TelegramLogin {
  const TelegramLogin(this.auth);

  /// Written by the client and read by it; kept in the device keyring.
  final Map<String, Object?> auth;

  @override
  String toString() => 'TelegramLogin(hidden)';
}

final class TgUser {
  const TgUser({required this.id, required this.name});
  final int id;
  final String name;
}

enum TgChatKind { user, group, channel }

/// Each kind numbers its chats on its own.
typedef TgChatId = ({TgChatKind kind, int id});

final class TgFile {
  const TgFile({
    required this.chat,
    required this.message,
    required this.documentId,
    required this.size,
    required this.mimeType,
    this.restricted = false,
    this.noForwards = false,
    this.ttlPeriod = false,
    this.ttlSeconds = false,
  });

  final TgChatId chat;
  final int message;
  final int documentId;
  final int size;
  final String mimeType;

  /// Telegram forbids showing the message or its chat on this platform.
  final bool restricted;

  /// The message or its chat forbids saving.
  final bool noForwards;

  /// The message deletes itself.
  final bool ttlPeriod;

  /// The media can only be opened for a while.
  final bool ttlSeconds;
}

enum TelegramFailureKind {
  /// The session is gone: sign in again.
  loginRequired,
  rateLimited,
  timeout,
  network,

  /// The chat cannot be seen.
  notFound,
  fileReferenceExpired,
  protocol,

  /// The connection was closed, or the request given up.
  closed,
}

/// Carries no text of the server.
final class TelegramFailure implements Exception {
  const TelegramFailure(this.kind, {this.seconds = 0});
  final TelegramFailureKind kind;

  /// How long to wait, with [TelegramFailureKind.rateLimited].
  final int seconds;

  @override
  String toString() => 'TelegramFailure(${kind.name}, $seconds s)';
}
