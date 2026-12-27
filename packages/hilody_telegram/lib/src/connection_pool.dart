import 'dart:async';
import 'dart:convert';

import 'package:hilody_source_api/hilody_source_api.dart';

import 'request_gate.dart';
import 'telegram_client.dart';

/// `Timer.new`, or a test's own clock.
typedef TelegramSchedule = Timer Function(Duration delay, void Function() run);

/// An account and the sign-in it is on.
typedef _Key = (String, String?);

/// Completes like [future], or as `closed` as soon as [cancel] is called.
Future<T> abortable<T>(CancelToken cancel, Future<T> future) {
  final done = Completer<T>();
  final unlisten = cancel.listen(() {
    if (!done.isCompleted) {
      done.completeError(const TelegramFailure(TelegramFailureKind.closed));
    }
  });
  future.then(
    (value) {
      unlisten();
      if (!done.isCompleted) done.complete(value);
    },
    onError: (Object error, StackTrace stack) {
      unlisten();
      if (!done.isCompleted) done.completeError(error, stack);
    },
  );
  return done.future;
}

/// One connection per account and sign-in, shared and counted. The key of a
/// login is never on two connections: the next one opens only after the last
/// has fully closed.
final class ConnectionPool {
  ConnectionPool(this._factory, {TelegramSchedule? schedule})
    : _schedule = schedule ?? Timer.new;

  static const linger = Duration(seconds: 60);
  static const saveDelay = Duration(seconds: 1);

  final TelegramClientFactory _factory;
  final TelegramSchedule _schedule;

  /// The connections that take new users.
  final _shared = <_Key, TelegramConnection>{};

  /// Every connection not yet fully closed, oldest first.
  final _open = <TelegramConnection>{};

  /// Logins the keyring has not taken yet: newer than what it holds.
  final _unsaved = <_Key, TelegramLogin>{};

  /// A user of the connection of [request]. Give it back with [release].
  Future<TelegramConnection> acquire(CloudOpenRequest request) async {
    final uid = request.accountUid;
    final _Key? key = uid == null ? null : (uid, request.loginGeneration);
    var found = _shared[key];
    if (found != null) return found.._take();
    final store = request.login;
    final auth = store != null ? await store.read() : request.storedAuth;
    if (auth == null) {
      throw const TelegramFailure(TelegramFailureKind.loginRequired);
    }
    // Another opening may have made it while this one read.
    found = _shared[key];
    if (found != null) return found.._take();
    final connection = TelegramConnection._(
      this,
      key,
      store,
      _unsaved[key] ?? TelegramLogin(auth),
    ).._take();
    if (key != null) _shared[key] = connection;
    _open.add(connection);
    connection._start();
    return connection;
  }

  /// Completes at once for a shared connection: it stays for [linger]. One of
  /// its own is closed by then.
  Future<void> release(TelegramConnection connection) async {
    if (--connection._users > 0) return;
    if (connection._key == null) return connection._close();
    if (connection._closing) return;
    connection._idle = _schedule(linger, () => unawaited(connection._close()));
  }
}

/// A connection held by [ConnectionPool].
final class TelegramConnection {
  TelegramConnection._(this._pool, this._key, this._store, this._login)
    : _client = _pool._factory() {
    _seen.add(jsonEncode(_login.auth));
  }

  final ConnectionPool _pool;
  final _Key? _key;
  final StoredLogin? _store;
  final TelegramClient _client;
  final _gate = RequestGate();
  final _closed = Completer<void>();

  /// Every form the login had here: tells that two connections have one key.
  final _seen = <String>{};

  /// Files already read, by message.
  // shortcut: grows until the connection closes; bound it if a scan of a very
  // large library shows in memory.
  final files = <(TgChatId, int), TgFile>{};

  TelegramLogin _login;
  TelegramLogin get login => _login;
  int _users = 0;
  bool _closing = false;
  TelegramFailure? _dead;
  Timer? _idle;
  Timer? _save;
  Future<void> _writes = Future.value();
  StreamSubscription<TelegramLogin>? _changes;

  /// Completes when the client is open.
  late final Future<void> ready;

  void _take() {
    _users++;
    _idle?.cancel();
    _idle = null;
  }

  void _start() {
    ready = () async {
      try {
        // Only older ones, so that two never wait for each other.
        for (final other in _pool._open.takeWhile((c) => c != this).toList()) {
          final same =
              (_key != null && other._key == _key) ||
              other._seen.any(_seen.contains);
          if (!same) continue;
          if (other._users == 0) unawaited(other._close());
          await other._closed.future;
        }
        if (_closing) {
          throw const TelegramFailure(TelegramFailureKind.closed);
        }
        _changes = _client.loginChanges.listen(_changed);
        await _client.open(_login);
      } catch (error) {
        _fail(
          error is TelegramFailure
              ? error
              : const TelegramFailure(TelegramFailureKind.protocol),
        );
        rethrow;
      }
    }();
    ready.ignore();
  }

  void _changed(TelegramLogin login) {
    _login = login;
    _seen.add(jsonEncode(login.auth));
    final key = _key;
    if (key == null || _store == null) return;
    _pool._unsaved[key] = login;
    _save ??= _pool._schedule(ConnectionPool.saveDelay, _write);
  }

  /// Nothing waits for the keyring: the app may be waiting for this source
  /// while it changes the login.
  void _write() {
    _save?.cancel();
    _save = null;
    final key = _key;
    final store = _store;
    final login = _pool._unsaved[key];
    if (key == null || store == null || login == null) return;
    _writes = _writes.then((_) async {
      try {
        await store.write(login.auth);
        if (identical(_pool._unsaved[key], login)) _pool._unsaved.remove(key);
      } catch (_) {
        // Kept in memory and written again after the next change.
      }
    });
  }

  /// No new user gets this connection; the ones it has get [failure].
  void _fail(TelegramFailure failure) {
    _dead ??= failure;
    unawaited(_close());
  }

  Future<void> _close() {
    if (_closing) return _closed.future;
    _closing = true;
    _idle?.cancel();
    if (_pool._shared[_key] == this) _pool._shared.remove(_key);
    unawaited(() async {
      try {
        await ready;
      } catch (_) {}
      try {
        await _client.close();
      } catch (_) {
        // Closing is all that was wanted.
      } finally {
        unawaited(_changes?.cancel());
        _write();
        _pool._open.remove(this);
        _closed.complete();
      }
    }());
    return _closed.future;
  }

  /// One request to Telegram, in its turn. A rate limit of 5 s or less is
  /// waited out once, unless a scan asked.
  Future<T> call<T>(
    SourcePriority priority,
    CancelToken cancel,
    Future<T> Function(TelegramClient client) request,
  ) => abortable(
    cancel,
    _gate.run(priority, () async {
      var waited = false;
      while (true) {
        final dead = _dead;
        if (dead != null) throw dead;
        if (cancel.isCancelled) {
          throw const TelegramFailure(TelegramFailureKind.closed);
        }
        try {
          return await request(_client);
        } on TelegramFailure catch (failure) {
          if (failure.kind == TelegramFailureKind.loginRequired) _fail(failure);
          if (failure.kind != TelegramFailureKind.rateLimited ||
              priority == SourcePriority.scan ||
              waited ||
              failure.seconds > 5) {
            rethrow;
          }
          waited = true;
          await _pause(Duration(seconds: failure.seconds), cancel);
        }
      }
    }),
  );

  Future<void> _pause(Duration delay, CancelToken cancel) async {
    final over = Completer<void>();
    final timer = _pool._schedule(delay, over.complete);
    try {
      await abortable(cancel, over.future);
    } finally {
      timer.cancel();
    }
  }

  /// The session has ended at the server.
  void revoked() {
    _pool._unsaved.remove(_key);
    _fail(const TelegramFailure(TelegramFailureKind.loginRequired));
  }
}
