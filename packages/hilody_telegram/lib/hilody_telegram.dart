/// The kinds of the two Telegram sources. The app stores them with every
/// account, so they never change.
abstract final class TelegramKind {
  static const bot = 'telegram_bot';
  static const account = 'telegram';
}
