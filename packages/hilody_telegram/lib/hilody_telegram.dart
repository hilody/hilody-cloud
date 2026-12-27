/// The two Telegram sources. The connection library comes in through
/// [TelegramClient], so nothing here needs it.
library;

export 'src/connection_pool.dart' show TelegramSchedule;
export 'src/telegram_bot_source.dart';
export 'src/telegram_client.dart';
export 'src/telegram_kind.dart';
export 'src/telegram_source.dart';
