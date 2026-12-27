import 'dart:async';
import 'dart:math';
import 'dart:typed_data';

import '../telegram_client.dart';

/// Telegram in memory, as strict as the real one about what the sources do.
/// A login is `{'key': <text>}`; the client of a second connection with a key
/// in use revokes that key, as `AUTH_KEY_DUPLICATED` does.
final class FakeTelegram {
  final _files = <(TgChatId, int), (TgFile, Uint8List)>{};
  final _inUse = <String, FakeTelegramClient>{};
  final revoked = <String>{};
  final _stale = Set<TgFile>.identity();
  final clients = <FakeTelegramClient>[];

  /// The name of each call, in order.
  final calls = <String>[];
  final parts = <({int offset, int limit})>[];

  /// What the next calls of a method throw, in order. A `close` that throws
  /// leaves the connection open.
  final failures = <String, List<Object>>{};

  /// A call of a method, `close` included, waits for its future.
  final holds = <String, Future<void>>{};

  Uint8List? cover;
  bool duplicated = false;

  FakeTelegramClient client() {
    final client = FakeTelegramClient._(this);
    clients.add(client);
    return client;
  }

  void post(TgFile file, List<int> bytes) =>
      _files[(file.chat, file.message)] = (file, Uint8List.fromList(bytes));

  void delete(TgChatId chat, int message) => _files.remove((chat, message));

  int count(String method) => calls.where((c) => c == method).length;
}

final class FakeTelegramClient implements TelegramClient {
  FakeTelegramClient._(this._server);

  final FakeTelegram _server;
  final _changes = StreamController<TelegramLogin>.broadcast(sync: true);
  final _shutting = Completer<void>();
  String? _key;
  bool closed = false;

  /// What [open] was given.
  TelegramLogin? openedWith;

  Future<void> _call(String method) async {
    if (closed || _key == null) throw StateError('$method: not connected');
    _server.calls.add(method);
    final hold = _server.holds[method];
    if (hold != null) await Future.any([hold, _shutting.future]);
    if (_shutting.isCompleted) {
      throw const TelegramFailure(TelegramFailureKind.closed);
    }
    if (_server.revoked.contains(_key)) {
      throw const TelegramFailure(TelegramFailureKind.loginRequired);
    }
    final failures = _server.failures[method];
    if (failures != null && failures.isNotEmpty) throw failures.removeAt(0);
  }

  @override
  Future<void> open(TelegramLogin login) async {
    if (closed || _key != null) throw StateError('open: used client');
    final key = login.auth['key']! as String;
    _key = key;
    openedWith = login;
    if (_server._inUse.containsKey(key)) {
      _server.duplicated = true;
      _server.revoked.add(key);
    } else {
      _server._inUse[key] = this;
    }
    await _call('open');
  }

  @override
  Stream<TelegramLogin> get loginChanges => _changes.stream;

  void changeLogin(Map<String, Object?> auth) =>
      _changes.add(TelegramLogin(auth));

  @override
  Future<TgUser> me() async {
    await _call('me');
    return const TgUser(id: 1111, name: 'Fake user');
  }

  @override
  Future<void> logOut() async {
    await _call('logOut');
    _server.revoked.add(_key!);
  }

  @override
  Future<TgFile?> file(TgChatId chat, int message) async {
    await _call('file');
    final f = _server._files[(chat, message)]?.$1;
    if (f == null) return null;
    // A new object each time: a new file reference.
    return TgFile(
      chat: f.chat,
      message: f.message,
      documentId: f.documentId,
      size: f.size,
      mimeType: f.mimeType,
      restricted: f.restricted,
      noForwards: f.noForwards,
      ttlPeriod: f.ttlPeriod,
      ttlSeconds: f.ttlSeconds,
    );
  }

  @override
  Future<Uint8List> part(TgFile file, int offset, int limit) async {
    const expired = TelegramFailure(TelegramFailureKind.fileReferenceExpired);
    if (_server._stale.contains(file)) throw expired;
    try {
      await _call('part');
    } on TelegramFailure catch (failure) {
      if (failure.kind == expired.kind) _server._stale.add(file);
      rethrow;
    }
    _server.parts.add((offset: offset, limit: limit));
    const block = 1024 * 1024;
    if (offset < 0 ||
        offset % 1024 != 0 ||
        limit <= 0 ||
        limit % 1024 != 0 ||
        offset % block + limit > block) {
      throw const TelegramFailure(TelegramFailureKind.protocol);
    }
    final current = _server._files[(file.chat, file.message)];
    if (current == null || current.$1.documentId != file.documentId) {
      throw expired;
    }
    final bytes = current.$2;
    final from = min(offset, bytes.length);
    return bytes.sublist(from, min(offset + limit, bytes.length));
  }

  @override
  Future<Uint8List?> thumbnail(TgFile file) async {
    await _call('thumbnail');
    return _server.cover;
  }

  @override
  Future<void> close() async {
    if (closed) throw StateError('close: already closed');
    closed = true;
    _server.calls.add('close');
    if (!_shutting.isCompleted) _shutting.complete();
    await _server.holds['close'];
    final failures = _server.failures['close'];
    if (failures != null && failures.isNotEmpty) {
      closed = false;
      throw failures.removeAt(0);
    }
    if (_server._inUse[_key] == this) _server._inUse.remove(_key);
  }
}
