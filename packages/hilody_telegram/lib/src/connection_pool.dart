import 'dart:async';
import 'dart:convert';

import 'package:hilody_source_api/hilody_source_api.dart';

import 'account_state.dart';
import 'bot_state.dart';
import 'failure_mapping.dart';
import 'kept_state.dart';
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

/// A stored login in its two parts: the session, which only the client reads
/// and writes, and what the source keeps beside it.
(TelegramLogin, KeptState?) _split(Map<String, Object?> auth) => (
  TelegramLogin(
    {...auth}
      ..remove(BotState.key)
      ..remove(AccountState.key),
  ),
  BotState.fromJson(auth[BotState.key]) ??
      AccountState.fromJson(auth[AccountState.key]),
);

/// The one place where the two parts are put together again.
Map<String, Object?> _merge(TelegramLogin session, KeptState? kept) => {
  ...session.auth,
  if (kept != null) kept.field: kept.toJson(),
};

/// The newest login of a key, and the writes of it to the keyring.
final class _Saved {
  _Saved(this.session, this.kept);
  TelegramLogin session;
  KeptState? kept;

  /// Goes up at every change; [written] is the last one the keyring took.
  int version = 0;
  int written = 0;
  Future<void> writes = Future.value();
}

/// The sponsored messages asked for one channel.
final class SponsoredEntry {
  late final Future<TgSponsoredPage> page;

  /// When the answer came; null while it is waited for.
  DateTime? at;

  /// The random ids of its messages reported as viewed.
  final viewed = <String>{};
}

/// What the scans and pages of one sign-in learnt about chats, by id. It
/// outlives a connection, not the app.
final class ScanMemory {
  final sponsored = <TgChatId, SponsoredEntry>{};

  /// Their mark could not be had the last time: asked alone.
  final alone = <TgChatId>{};

  /// When the chat list was last read for a chat and did not open it.
  final unopened = <TgChatId, DateTime>{};

  /// The answer to every file read of a scan until the wait Telegram asked for
  /// is over. Listing has limits of its own, and tags are read after one.
  TelegramFailure? limit;

  /// One scan request at a time: Telegram limited a scan not long ago.
  bool slow = false;
  Timer? _limited, _slowed;
}

/// One connection per account and sign-in, shared and counted. The key of a
/// login is never on two connections: the next one opens only after the last
/// has fully closed, and fails when that does not happen in [closeLimit].
final class ConnectionPool {
  ConnectionPool(
    this._factory, {
    TelegramSchedule? schedule,
    int Function()? readsAtOnce,
  }) : _schedule = schedule ?? Timer.new,
       _readsAtOnce = readsAtOnce ?? _twoReads;

  static int _twoReads() => 2;

  static const linger = Duration(seconds: 60);
  static const saveDelay = Duration(seconds: 1);
  static const closeLimit = Duration(seconds: 15);

  /// Between two listing requests of a scan, twice that after [scanBurst] in a row; a
  /// row ends once no scan asked for [scanRest].
  static const scanGap = Duration(milliseconds: 500);
  static const scanBurst = 30;
  static const scanRest = Duration(minutes: 1);

  /// How long a scan goes one request at a time after a rate limit. The next
  /// pass often has a new connection, so the connection cannot keep it.
  static const slowFor = Duration(hours: 1);

  final TelegramClientFactory _factory;
  final TelegramSchedule _schedule;
  final int Function() _readsAtOnce;

  /// The connections that take new users.
  final _shared = <_Key, TelegramConnection>{};

  /// Every connection not yet fully closed, oldest first.
  final _open = <TelegramConnection>{};

  /// Logins that changed here, until their account signs out: the keyring may
  /// not have taken them yet, or an opening may have read it before it did.
  final _logins = <_Key, _Saved>{};
  final _memories = <_Key, ScanMemory>{};

  static _Key? _keyOf(CloudOpenRequest request) {
    final uid = request.accountUid;
    return uid == null ? null : (uid, request.loginGeneration);
  }

  /// A user of the connection of [request]. Give it back with [release].
  Future<TelegramConnection> acquire(CloudOpenRequest request) async {
    final key = _keyOf(request);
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
    final (session, kept) = _split(auth);
    final saved = key == null
        ? null
        : _logins.putIfAbsent(key, () => _Saved(session, kept));
    final connection = TelegramConnection._(
      this,
      key,
      store,
      saved?.session ?? session,
    ).._take();
    connection._kept = kept;
    // A check opened from what the keyring holds has this key too.
    connection._see(session);
    if (key != null) _shared[key] = connection;
    _open.add(connection);
    connection._start();
    return connection;
  }

  /// A connection of its own for a sign-in, to give back with [release] or
  /// [shut]. [login] is null until it has signed in.
  TelegramConnection own([TelegramLogin? login]) {
    final connection = TelegramConnection._(this, null, null, login).._take();
    _open.add(connection);
    connection._start();
    return connection;
  }

  /// [release] that tells whether the client has closed. One that threw is
  /// asked once more; when false the key stays taken here.
  Future<bool> shut(TelegramConnection connection) async {
    await release(connection);
    // No attempt left means it threw rather than hung.
    if (!connection._closed.isCompleted && connection._attempt == null) {
      await _limited(connection._close(), null);
    }
    return connection._closed.isCompleted;
  }

  /// Completes at once for a shared connection: it stays for [linger]. One of
  /// its own is closed by then, unless its client takes over [closeLimit].
  Future<void> release(TelegramConnection connection) async {
    if (--connection._users > 0) return;
    if (connection._key == null) {
      await _limited(connection._close(), null);
      return;
    }
    // The app may be about to exit.
    connection._write();
    if (connection._closing) return;
    connection._idle = _schedule(linger, () => unawaited(connection._close()));
  }

  /// The account of [request] has signed out.
  void forget(CloudOpenRequest request) {
    _logins.remove(_keyOf(request));
    _memories.remove(_keyOf(request));
  }

  /// [future], or [late] after [closeLimit]. [future] must not fail.
  Future<T> _limited<T>(Future<T> future, T late) {
    final done = Completer<T>();
    final timer = _schedule(closeLimit, () {
      if (!done.isCompleted) done.complete(late);
    });
    unawaited(
      future.then((value) {
        timer.cancel();
        if (!done.isCompleted) done.complete(value);
      }),
    );
    return done.future;
  }
}

/// A connection held by [ConnectionPool].
final class TelegramConnection {
  TelegramConnection._(this._pool, this._key, this._store, this._login)
    : client = _pool._factory() {
    _see(_login);
  }

  final ConnectionPool _pool;
  final _Key? _key;
  final StoredLogin? _store;
  final TelegramClient client;
  late final _gate = RequestGate(() => memory.slow ? 1 : _pool._readsAtOnce());
  final _closed = Completer<void>();

  /// Every form the login had here: tells that two connections have one key.
  final _seen = <String>{};

  /// Files already read, by message.
  // shortcut: grows until the connection closes; bound it if a scan of a very
  // large library shows in memory.
  final files = <(TgChatId, int), TgFile>{};

  late final ScanMemory memory = _key == null
      ? ScanMemory()
      : _pool._memories.putIfAbsent(_key, ScanMemory.new);

  TelegramLogin? _login;

  /// Null only for a sign-in that has not signed in.
  TelegramLogin? get login => _login;

  /// The part of the login of a connection without a key.
  KeptState? _kept;

  KeptState? get _beside => _pool._logins[_key]?.kept ?? _kept;

  BotState get bot => switch (_beside) {
    final BotState bot => bot,
    _ => const BotState(),
  };

  AccountState get account => switch (_beside) {
    final AccountState account => account,
    _ => const AccountState(),
  };

  /// The whole login, as the keyring keeps it.
  Map<String, Object?> get auth => _merge(_login!, _beside);

  /// The access hashes of the chat lists read on this connection, and the
  /// running read of one.
  final hashes = <TgChatId, int>{};
  Future<void>? listing;

  /// The groups among the chats of [hashes] that have the kind of a channel.
  final supergroups = <TgChatId>{};

  /// What Telegram says of the chats it forbids, by folder key.
  final restricted = <String, String>{};

  /// Who the login is, once asked on this connection.
  TgUser? self;

  /// The names of the folders asked for on this connection, by folder key.
  final names = <String, String>{};

  /// The newest id found for the first page of a folder, until that page is
  /// read.
  final tops = <String, int>{};

  /// Reads of a block of messages still running, by chat and highest id.
  final loading = <(TgChatId, int), Future<void>>{};

  int _scanRow = 0;
  Timer? _rest;

  int _users = 0;

  /// No new user; says nothing about the client, see [_closed].
  bool _closing = false;
  bool _opened = false;
  bool _signedOut = false;
  Future<TelegramFailure?>? _attempt;
  TelegramFailure? _dead;
  Timer? _idle;
  Timer? _save;
  StreamSubscription<TelegramLogin>? _changes;

  /// Completes when the client is open.
  late final Future<void> ready;

  void _see(TelegramLogin? login) {
    if (login != null) _seen.add(jsonEncode(login.auth));
  }

  void _take() {
    _users++;
    _idle?.cancel();
    _idle = null;
  }

  void _start() {
    ready = () async {
      try {
        final refused = await _olderClosed();
        if (refused != null) throw refused;
        if (_closing) {
          throw const TelegramFailure(TelegramFailureKind.closed);
        }
        // It may have changed while this one waited.
        _login = _pool._logins[_key]?.session ?? _login;
        _see(_login);
        _changes = client.loginChanges.listen(_changed);
        _opened = true;
        await client.open(_login);
        final hashes = account.hashes;
        if (hashes.isNotEmpty) client.remember(hashes);
      } catch (error) {
        final failure = asFailure(error);
        _fail(failure);
        throw failure;
      }
    }();
    ready.ignore();
  }

  /// Null once no older connection holds this key; else why one still does.
  Future<TelegramFailure?> _olderClosed() {
    // Only older ones, so that two never wait for each other. One given up
    // before it opened holds no key and never will.
    final older = [
      for (final other in _pool._open.takeWhile((c) => c != this))
        if ((other._opened || !other._closing) &&
            ((_key != null && other._key == _key) ||
                other._seen.any(_seen.contains)))
          other,
    ];
    if (older.isEmpty) return Future.value();
    Future<TelegramFailure?> wait() async {
      for (final other in older) {
        if (_closing) break;
        final refused = other._users == 0 || other._closing
            ? await other._close()
            : await other._closed.future.then<TelegramFailure?>((_) => null);
        if (refused != null) return refused;
      }
      return null;
    }

    return _pool._limited(
      wait(),
      const TelegramFailure(TelegramFailureKind.timeout),
    );
  }

  void _changed(TelegramLogin changed) {
    final (login, _) = _split(changed.auth);
    _login = login;
    final form = jsonEncode(login.auth);
    // One still waiting has this key too: a later opening must see that.
    for (final other in _pool._open) {
      if (other._seen.any(_seen.contains)) other._seen.add(form);
    }
    // A sign-in had none to match itself by.
    _seen.add(form);
    final key = _key;
    if (key == null || _store == null || _signedOut) return;
    final saved = _pool._logins[key] ??= _Saved(login, _kept);
    saved.session = login;
    _later(saved);
  }

  /// Changes what a source keeps beside its session. Nothing waits for the
  /// keyring.
  void editBot(BotState Function(BotState bot) edit) => _edit(bot, edit);

  void editAccount(AccountState Function(AccountState account) edit) =>
      _edit(account, edit);

  void _edit<S extends KeptState>(S before, S Function(S) edit) {
    if (_signedOut) return;
    final after = edit(before);
    if (identical(after, before)) return;
    _kept = after;
    final saved = _pool._logins[_key];
    if (saved == null) return;
    saved.kept = after;
    _later(saved);
  }

  void _later(_Saved saved) {
    saved.version++;
    if (_store != null) {
      _save ??= _pool._schedule(ConnectionPool.saveDelay, _write);
    }
  }

  /// Nothing waits for the keyring: the app may be waiting for this source
  /// while it changes the login.
  void _write() {
    _save?.cancel();
    _save = null;
    final key = _key;
    final store = _store;
    final saved = _pool._logins[key];
    if (key == null || store == null || saved == null) return;
    final version = saved.version;
    if (saved.written == version) return;
    final auth = _merge(saved.session, saved.kept);
    saved.writes = saved.writes.then((_) async {
      // A newer one, or a sign-out, came while this one waited its turn.
      if (_pool._logins[key] != saved ||
          saved.version != version ||
          saved.written == version) {
        return;
      }
      try {
        await store.write(auth);
        saved.written = version;
      } catch (_) {
        // Kept in memory and written again after the next change.
      }
    });
  }

  /// Writes what the keyring lacks now, and completes once it has taken every
  /// change made before this call. Fails when it refuses; the next call tries
  /// again.
  Future<void> saved() async {
    final saved = _pool._logins[_key];
    if (saved == null || _store == null) return;
    final version = saved.version;
    // Signed out meanwhile: there is nothing left to keep.
    while (saved.written < version && _pool._logins[_key] == saved) {
      final tried = saved.version;
      _write();
      await saved.writes;
      // A change made meanwhile takes the turn of the write: go again.
      if (saved.written < version && saved.version == tried) {
        throw const SourceError(
          SourceErrorKind.unreachable,
          loginStoreUnavailable: true,
        );
      }
    }
  }

  /// No new user gets this connection; the ones it has get [failure].
  void _fail(TelegramFailure failure) {
    _dead ??= failure;
    unawaited(_close());
  }

  /// Null once the client has closed. A failure when it refused to: its key is
  /// still in use, and the next call asks it again.
  Future<TelegramFailure?> _close() {
    if (!_closing) {
      _closing = true;
      // What still waits for its turn must not reach the client.
      _dead ??= const TelegramFailure(TelegramFailureKind.closed);
      _idle?.cancel();
      _rest?.cancel();
      if (_pool._shared[_key] == this) _pool._shared.remove(_key);
    }
    if (_closed.isCompleted) return Future.value();
    return _attempt ??= _shut();
  }

  Future<TelegramFailure?> _shut() async {
    try {
      await ready;
    } catch (_) {}
    try {
      await client.close();
    } catch (_) {
      if (_opened) {
        _write();
        _attempt = null;
        return const TelegramFailure(TelegramFailureKind.network);
      }
    }
    unawaited(_changes?.cancel());
    _write();
    _pool._open.remove(this);
    _closed.complete();
    return null;
  }

  /// One request to Telegram, in its turn. A rate limit of 5 s or less is
  /// waited out once, unless a scan asked.
  Future<T> call<T>(
    SourcePriority priority,
    CancelToken cancel,
    Future<T> Function(TelegramClient client) request, {
    bool paced = false,
  }) => abortable(
    cancel,
    _gate.run(priority, () async {
      if (paced) {
        await _pace(cancel);
        await _gate.clear();
      }
      var waited = false;
      while (true) {
        final dead = _dead;
        if (dead != null) throw dead;
        if (cancel.isCancelled) {
          throw const TelegramFailure(TelegramFailureKind.closed);
        }
        // The other reads of a pass were asked for before the limit came.
        final limit = memory.limit;
        if (limit != null && priority == SourcePriority.scan && !paced) {
          throw limit;
        }
        try {
          return await request(client);
        } catch (error) {
          final failure = asFailure(error);
          if (failure.kind == TelegramFailureKind.loginRequired) _fail(failure);
          if (failure.kind == TelegramFailureKind.rateLimited &&
              priority == SourcePriority.scan) {
            _slowScans(failure, hold: !paced);
          }
          if (failure.kind != TelegramFailureKind.rateLimited ||
              priority == SourcePriority.scan ||
              waited ||
              failure.seconds > 5) {
            throw failure;
          }
          waited = true;
          await pause(Duration(seconds: failure.seconds), cancel);
        }
      }
    }, paced: paced),
  );

  void _slowScans(TelegramFailure limit, {required bool hold}) {
    final memory = this.memory..slow = true;
    if (hold) {
      memory.limit = limit;
      memory._limited?.cancel();
      memory._limited = _pool._schedule(
        Duration(seconds: limit.seconds),
        () => memory.limit = null,
      );
    }
    memory._slowed?.cancel();
    memory._slowed = _pool._schedule(
      ConnectionPool.slowFor,
      () => memory.slow = false,
    );
  }

  /// A scan lists slowly, for the whole session. The bytes of a file are not
  /// paced.
  Future<void> _pace(CancelToken cancel) async {
    if (_scanRow > 0) {
      await pause(
        _scanRow < ConnectionPool.scanBurst
            ? ConnectionPool.scanGap
            : ConnectionPool.scanGap * 2,
        cancel,
      );
    }
    _scanRow++;
    _rest?.cancel();
    _rest = _pool._schedule(ConnectionPool.scanRest, () => _scanRow = 0);
  }

  /// Waits [delay] by the clock of the pool.
  Future<void> pause(Duration delay, CancelToken cancel) async {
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
    _signedOut = true;
    _fail(const TelegramFailure(TelegramFailureKind.loginRequired));
  }
}
