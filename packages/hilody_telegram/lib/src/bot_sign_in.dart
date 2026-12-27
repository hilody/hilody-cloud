import 'connection_pool.dart';
import 'sign_in.dart';
import 'telegram_client.dart';

/// The sign-in of a bot: its token, then [SignInDone] or [SignInFailed]. The
/// token is not kept.
final class TelegramBotSignIn {
  TelegramBotSignIn(ConnectionPool pool, {String? account})
    : _attempt = SignInAttempt(pool, account);

  /// As @BotFather hands it out.
  static final _shape = RegExp(r'^[0-9]+:[A-Za-z0-9_-]{30,}$');

  final SignInAttempt _attempt;

  Future<SignInStep> submit(String token) {
    final pasted = token.trim();
    if (!_shape.hasMatch(pasted)) {
      // Nothing is sent.
      return Future.value(
        const SignInFailed(TelegramFailure(TelegramFailureKind.badToken)),
      );
    }
    return _attempt.run(pasted, (client) => client.signInBot(pasted));
  }

  /// As [TelegramSignIn.cancel].
  Future<bool> cancel() => _attempt.cancel();
}
