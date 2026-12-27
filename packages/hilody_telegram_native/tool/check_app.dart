// The `main.dart` of the app that `tool/check_app.sh` makes: it loads the real
// library, makes a call that goes through it without the network, and exits.
import 'dart:io';

import 'package:flutter/widgets.dart';
import 'package:hilody_telegram/hilody_telegram.dart';
import 'package:hilody_telegram_native/hilody_telegram_native.dart';

Future<void> _fails(
  Future<Object?> call,
  TelegramFailureKind kind,
) async {
  try {
    await call;
  } on TelegramFailure catch (failure) {
    if (failure.kind == kind) return;
    rethrow;
  }
  throw StateError('expected ${kind.name}');
}

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  try {
    stdout.writeln('library ${await telegramNativeVersion()}');
    final client = NativeTelegramClient(apiId: 1, apiHash: 'none');
    // No session, so nothing is sent.
    await client.open(null);
    await _fails(client.me(), TelegramFailureKind.loginRequired);
    await client.close();
    await _fails(client.me(), TelegramFailureKind.closed);
    stdout.writeln('OK');
    await stdout.flush();
    exit(0);
  } catch (error, stack) {
    stderr.writeln('$error\n$stack');
    await stderr.flush();
    exit(1);
  }
}
