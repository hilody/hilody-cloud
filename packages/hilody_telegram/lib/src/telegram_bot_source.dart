import 'telegram_kind.dart';
import 'telegram_source.dart';

/// A bot of the user.
final class TelegramBotSource extends TelegramCloudSource {
  TelegramBotSource(super.clientFactory, {super.schedule});

  @override
  String get kind => TelegramKind.bot;
}
