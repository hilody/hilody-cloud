import 'package:flutter_test/flutter_test.dart';
import 'package:hilody_telegram_native/telegram_client.dart';

void main() {
  test('a login shows nothing of its session', () {
    const login = TelegramLogin({'key': 'SECRET', 'dc': 4});
    expect('$login', 'TelegramLogin(hidden)');
  });

  test('a link to a message shows neither the channel nor the message', () {
    const named = TgPostLink(username: 'channel', topic: 7, message: 42);
    const numbered = TgPostLink(channel: 1234567, message: 42);
    expect('$named', 'TgPostLink(hidden)');
    expect('$numbered', 'TgPostLink(hidden)');
  });

  test('a failure shows only its kind, the wait and the number', () {
    for (final kind in TelegramFailureKind.values) {
      expect(
        '${TelegramFailure(kind, seconds: 30, code: 420)}',
        'TelegramFailure(${kind.name}, 30 s, 420)',
      );
    }
  });
}
