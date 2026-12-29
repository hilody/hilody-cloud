import 'dart:typed_data';

import 'package:hilody_source_api/hilody_source_api.dart';

import 'connection_pool.dart';
import 'failure_mapping.dart';
import 'locator.dart';
import 'range_reader.dart';
import 'telegram_client.dart';

const _gone = SourceError(SourceErrorKind.notFound, trackGone: true);

/// One opening of an account, of either source. It takes its connection at the
/// first call and gives it back at [close].
abstract base class TelegramProvider
    implements
        ThumbnailProvider,
        ClosableProvider,
        SignOutProvider,
        KeepPolicyProvider {
  TelegramProvider(this._pool, this._request);

  final ConnectionPool _pool;
  final CloudOpenRequest _request;
  Future<TelegramConnection>? _held;
  bool _isClosed = false;

  /// Its connection, open.
  Future<TelegramConnection> connection() async {
    if (_isClosed) throw const TelegramFailure(TelegramFailureKind.closed);
    final held = _held ??= _pool.acquire(_request);
    TelegramConnection? connection;
    try {
      connection = await held;
      await connection.ready;
      return connection;
    } catch (_) {
      // The next call tries again.
      if (identical(_held, held)) {
        _held = null;
        if (connection != null) await _pool.release(connection);
      }
      rethrow;
    }
  }

  Future<T> call<T>(
    SourcePriority priority,
    CancelToken cancel,
    Future<T> Function(TelegramClient client) request,
  ) async {
    final held = await abortable(cancel, connection());
    return held.call(priority, cancel, request);
  }

  /// A request about one chat.
  Future<T> onChat<T>(
    TelegramConnection held,
    SourcePriority priority,
    CancelToken cancel,
    Future<T> Function(TelegramClient client) request, {
    bool paced = false,
  }) => held.call(priority, cancel, request, paced: paced);

  /// The file of [locator], or null when its message is gone. Remembered, as a
  /// locator holds no file id.
  Future<TgFile?> _file(
    String locator,
    SourcePriority priority,
    CancelToken cancel, {
    bool again = false,
  }) async {
    final at = parseLocator(locator);
    if (at == null) throw const SourceError(SourceErrorKind.protocol);
    final held = await abortable(cancel, connection());
    if (!again) {
      final known = held.files[at];
      if (known != null) return known;
    }
    final file = again
        ? await onChat(held, priority, cancel, (c) => c.file(at.$1, at.$2))
        : await readMessage(held, at, priority, cancel);
    file == null ? held.files.remove(at) : held.files[at] = file;
    return file;
  }

  /// A message not in memory yet.
  Future<TgFile?> readMessage(
    TelegramConnection held,
    (TgChatId, int) at,
    SourcePriority priority,
    CancelToken cancel,
  ) => onChat(held, priority, cancel, (c) => c.file(at.$1, at.$2));

  /// [_file] for reading: throws when it is gone or must not be shown.
  Future<TgFile> _readable(
    String locator,
    SourcePriority priority,
    CancelToken cancel, {
    bool again = false,
  }) async {
    final file = await _file(locator, priority, cancel, again: again);
    if (file == null) throw _gone;
    if (file.restricted) throw const SourceError(SourceErrorKind.notFound);
    return file;
  }

  /// Runs [request] on [file], and once more on a fresh read of the message
  /// when the file reference has expired.
  Future<T> _onFile<T>(
    String locator,
    TgFile file,
    SourcePriority priority,
    CancelToken cancel,
    Future<T> Function(TelegramClient client, TgFile file) request,
  ) async {
    try {
      return await call(priority, cancel, (c) => request(c, file));
    } on TelegramFailure catch (failure) {
      if (failure.kind != TelegramFailureKind.fileReferenceExpired) rethrow;
      final fresh = await _readable(locator, priority, cancel, again: true);
      // The message holds another file now: the bytes would not fit.
      if (fresh.documentId != file.documentId) {
        throw const TelegramFailure(TelegramFailureKind.protocol);
      }
      return call(priority, cancel, (c) => request(c, fresh));
    }
  }

  /// Completes once the keyring holds what is kept beside the session as it is
  /// now: the list of chats of a bot, the chats of the Library of an account,
  /// after a folder was removed or a chat added to a bot. An error: the keyring
  /// did not take it and it is only in memory; call again to retry. Not to be
  /// awaited while the app holds the login of this account, which the write
  /// needs.
  Future<Result<void, SourceError>> saved({required CancelToken cancel}) =>
      result(() async {
        final held = await abortable(cancel, connection());
        await abortable(cancel, held.saved());
      });

  static Future<Result<T, SourceError>> result<T>(
    Future<T> Function() run,
  ) async {
    try {
      return Ok(await run());
    } on TelegramFailure catch (failure) {
      return Err(toSourceError(failure));
    } on SourceError catch (error) {
      return Err(error);
    }
  }

  @override
  Future<Result<ConnectionResult, SourceError>> connect({
    required CancelToken cancel,
  }) => result(() async {
    final held = await abortable(cancel, connection());
    final user = await held.call(
      SourcePriority.interactive,
      cancel,
      (client) => client.me(),
    );
    held.self = user;
    return ConnectionResult(
      auth: held.auth,
      account: '${user.id}',
      serverName: user.name,
    );
  });

  @override
  Future<Result<SourceStreamResponse, SourceError>> openRange(
    String locator, {
    required int start,
    int? endInclusive,
    SourcePriority priority = SourcePriority.playback,
    required CancelToken cancel,
  }) => result(() async {
    if (start < 0 || endInclusive != null && endInclusive < start) {
      throw const SourceError(SourceErrorKind.protocol);
    }
    var file = await _readable(locator, priority, cancel);
    if (start >= file.size) {
      throw const SourceError(SourceErrorKind.protocol, statusCode: 416);
    }
    return readRange(
      file,
      start: start,
      end: endInclusive == null || endInclusive >= file.size
          ? file.size
          : endInclusive + 1,
      cancel: cancel,
      fetch: (offset, limit) =>
          _onFile(locator, file, priority, cancel, (client, current) {
            file = current;
            return client.part(current, offset, limit);
          }),
    );
  });

  @override
  Future<Result<Uint8List?, SourceError>> fetchCover(
    String locator, {
    SourcePriority priority = SourcePriority.interactive,
    required CancelToken cancel,
  }) => result(() async {
    // A list asks for many covers. As a scan the messages not in memory
    // any more are read a hundred at a time, not each on its own.
    final file = await _readable(locator, SourcePriority.scan, cancel);
    return _onFile(
      locator,
      file,
      priority,
      cancel,
      (client, current) => client.thumbnail(current),
    );
  });

  /// Telegram messages carry no lyrics.
  @override
  Future<Result<String?, SourceError>> fetchLyrics(
    String locator, {
    required CancelToken cancel,
  }) async => const Ok(null);

  @override
  Future<Result<bool, SourceError>> mayKeep(
    String locator, {
    required CancelToken cancel,
  }) => result(() async {
    final file = await _file(locator, SourcePriority.interactive, cancel);
    if (file == null) throw _gone;
    return !file.restricted &&
        !file.noForwards &&
        !file.ttlPeriod &&
        !file.ttlSeconds;
  });

  @override
  Future<Result<void, SourceError>> signOut({required CancelToken cancel}) =>
      result(() async {
        TelegramConnection? held;
        try {
          final used = await abortable(cancel, connection());
          held = used;
          await used.call(
            SourcePriority.interactive,
            cancel,
            (client) => client.logOut(),
          );
        } on TelegramFailure catch (failure) {
          // A session that has already ended is signed out.
          if (failure.kind != TelegramFailureKind.loginRequired) rethrow;
        }
        held?.revoked();
        _pool.forget(_request);
      });

  @override
  Future<void> close() async {
    _isClosed = true;
    final held = _held;
    _held = null;
    if (held == null) return;
    final TelegramConnection used;
    try {
      used = await held;
    } catch (_) {
      return;
    }
    await _pool.release(used);
  }
}
