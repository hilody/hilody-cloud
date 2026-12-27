import 'package:flutter_test/flutter_test.dart';
import 'package:hilody_telegram_native/hilody_telegram_native.dart';

void main() {
  test('the library does not take the name of the app bridge', () {
    expect(telegramBridgeLibrary, 'hilody_telegram_bridge');
    expect(telegramBridgeLibrary, isNot('hilody_bridge'));
  });
}
