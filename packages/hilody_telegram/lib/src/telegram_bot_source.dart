import 'bot_sign_in.dart';
import 'telegram_kind.dart';
import 'telegram_source.dart';

/// A bot of the user.
final class TelegramBotSource extends TelegramCloudSource {
  TelegramBotSource(super.clientFactory, {super.schedule});

  @override
  String get kind => TelegramKind.bot;

  /// A new sign-in. [account] is the one being signed in again, if any.
  TelegramBotSignIn signIn({String? account}) =>
      TelegramBotSignIn(pool, account: account);
}
