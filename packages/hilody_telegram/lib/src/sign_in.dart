import 'dart:async';

import 'connection_pool.dart';
import 'failure_mapping.dart';
import 'telegram_client.dart';

/// The sign-in of a Telegram account, on a connection of its own. Each call
/// answers with the step that follows. The same call while it runs joins it, so
/// a button pressed twice sends once; any other is not sent and fails as `busy`.
/// To change the number, or to go between QR and number, [cancel] and start a
/// new one.
final class TelegramSignIn {
  TelegramSignIn(ConnectionPool pool, {String? account})
    : _attempt = SignInAttempt(pool, account);

  final SignInAttempt _attempt;

  Future<SignInStep> sendCode(String phone) =>
      _attempt.run(('sendCode', phone), (client) => client.sendCode(phone));

  Future<SignInStep> resendCode() =>
      _attempt.run('resendCode', (client) => client.resendCode());

  Future<SignInStep> submitCode(String code) =>
      _attempt.run(('submitCode', code), (client) => client.submitCode(code));

  Future<SignInStep> submitPassword(String password) => _attempt.run((
    'submitPassword',
    password,
  ), (client) => client.submitPassword(password));

  /// A [SignInQr] for each new link; the stream ends with the step after them.
  /// Once nobody listens the sign-in is given up: a scan would sign in unseen.
  Stream<SignInStep> qr() => _attempt.qr();

  /// Gives the sign-in up: nothing of it stays. After [SignInDone] the session
  /// belongs to the caller and this does nothing. True: a session may be left
  /// at Telegram, under Devices, for the user to end.
  Future<bool> cancel() => _attempt.cancel();
}

/// What the two kinds of sign-in share. [SignInDone] is answered only once the
/// connection has fully closed, so that the app may open the session.
final class SignInAttempt {
  SignInAttempt(this._pool, this._account);

  static const _givenUp = SignInFailed(
    TelegramFailure(TelegramFailureKind.closed),
  );

  final ConnectionPool _pool;

  /// Whom it has to be, when signing in again.
  final String? _account;

  TelegramConnection? _connection;
  Future<SignInStep>? _pending;

  /// What [_pending] was asked, with its argument.
  Object? _asked;
  Future<bool>? _cancelling;

  /// A session nobody keeps may still be open at Telegram.
  bool _left = false;
  StreamController<SignInStep>? _qr;
  bool _signedIn = false;

  bool get _over => _signedIn || _cancelling != null;

  /// [call] tells the same call from another one.
  Future<SignInStep> run(
    Object call,
    Future<SignInStep> Function(TelegramClient client) command,
  ) {
    final pending = _pending;
    if (pending != null) {
      return _asked == call
          ? pending
          : Future.value(
              const SignInFailed(TelegramFailure(TelegramFailureKind.busy)),
            );
    }
    _asked = call;
    return _pending = _run(command).whenComplete(() {
      _pending = null;
      _asked = null;
    });
  }

  Future<SignInStep> _run(
    Future<SignInStep> Function(TelegramClient client) command,
  ) async {
    if (_over) return _givenUp;
    try {
      final connection = await _open();
      if (_over) return _givenUp;
      final step = await command(connection.client);
      if (step is SignInDone) return await _finish(connection, step.user);
      return _cancelling == null ? step : _givenUp;
    } catch (error) {
      return SignInFailed(asFailure(error));
    }
  }

  Future<TelegramConnection> _open() async {
    final connection = _connection ??= _pool.own();
    try {
      await connection.ready;
      return connection;
    } catch (_) {
      // The next call takes a new client.
      if (identical(_connection, connection)) {
        _connection = null;
        await _pool.release(connection);
      }
      rethrow;
    }
  }

  Future<SignInStep> _finish(TelegramConnection connection, TgUser user) async {
    if (_cancelling != null) {
      // [cancel] closes it.
      await _logOut(connection);
      return _givenUp;
    }
    final other = _account != null && _account != '${user.id}';
    if (other) await _logOut(connection);
    // No call follows the close, the one of [cancel] included.
    _connection = null;
    final closed = await _pool.shut(connection);
    if (other) {
      return const SignInFailed(
        TelegramFailure(TelegramFailureKind.otherAccount),
      );
    }
    // Read after the close: the last change may come during it.
    final login = connection.login;
    if (!closed || login == null) {
      _left = true;
      return const SignInFailed(TelegramFailure(TelegramFailureKind.notKept));
    }
    if (_cancelling != null) {
      final again = _pool.own(login);
      try {
        await again.ready;
        await _logOut(again);
      } catch (_) {
        // As in [_logOut].
        _left = true;
      }
      await _pool.release(again);
      return _givenUp;
    }
    _signedIn = true;
    return SignInDone(user, login);
  }

  /// Signs out a session nobody will keep.
  Future<void> _logOut(TelegramConnection connection) async {
    try {
      await connection.client.logOut();
    } catch (_) {
      // Nothing can be done here: the user ends it under Telegram › Devices.
      _left = true;
    }
  }

  Stream<SignInStep> qr() {
    final running = _qr;
    if (running != null) return running.stream;
    final out = _qr = StreamController<SignInStep>.broadcast();
    out.onCancel = () {
      if (_qr == out) unawaited(cancel());
    };
    unawaited(
      run('qr', (client) async {
        await for (final step in client.qr()) {
          if (step is! SignInQr) return step;
          if (_cancelling == null) out.add(step);
        }
        throw const TelegramFailure(TelegramFailureKind.closed);
      }).then((step) {
        _qr = null;
        out.add(step);
        return out.close();
      }),
    );
    return out.stream;
  }

  Future<bool> cancel() => _cancelling ??= _cancel();

  Future<bool> _cancel() async {
    final connection = _connection;
    if (connection != null) {
      try {
        await connection.ready;
        if (identical(_connection, connection)) {
          try {
            if (await connection.client.cancelSignIn()) _left = true;
          } catch (_) {
            // Closing ends the connection, but not a session it may have.
            _left = true;
          }
        }
      } catch (_) {
        // Never opened: nothing was sent.
      }
    }
    // A [SignInDone] on its way is signed out before the close.
    await _pending;
    final left = _connection;
    if (left != null) {
      _connection = null;
      await _pool.release(left);
    }
    return _left;
  }
}
