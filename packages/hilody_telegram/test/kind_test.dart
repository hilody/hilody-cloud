import 'package:hilody_telegram/hilody_telegram.dart';
import 'package:test/test.dart';

void main() {
  test('the stored kinds of the two sources stay as they are', () {
    expect(TelegramKind.bot, 'telegram_bot');
    expect(TelegramKind.account, 'telegram');
  });
}
