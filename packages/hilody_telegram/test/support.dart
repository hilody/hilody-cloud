import 'dart:async';

import 'package:hilody_source_api/hilody_source_api.dart';
import 'package:hilody_source_api/net.dart';
import 'package:hilody_telegram/hilody_telegram.dart';
import 'package:hilody_telegram/testing.dart';

const channel = (kind: TgChatKind.channel, id: 7);
const locator = 'c7/5/fake.mp3';

/// Lets everything that is ready run.
Future<void> pump() async {
  for (var i = 0; i < 5; i++) {
    await Future<void>.delayed(Duration.zero);
  }
}

T unwrap<T>(Result<T, SourceError> result) => switch (result) {
  Ok(:final value) => value,
  Err(:final error) => throw error,
};

SourceError errorOf(Result<Object?, SourceError> result) => switch (result) {
  Ok() => throw StateError('expected an error'),
  Err(:final error) => error,
};

/// Time that moves only when the test says so.
class ManualTime {
  Duration now = Duration.zero;
  final _timers = <_ManualTimer>[];

  Timer schedule(Duration delay, void Function() run) {
    final timer = _ManualTimer(now + delay, run);
    _timers.add(timer);
    return timer;
  }

  Future<void> pass(Duration duration) async {
    await pump();
    now += duration;
    for (final timer in [..._timers]) {
      if (timer.isActive && timer.due <= now) {
        timer.cancel();
        timer.run();
      }
    }
    await pump();
  }
}

class _ManualTimer implements Timer {
  _ManualTimer(this.due, this.run);
  final Duration due;
  final void Function() run;

  @override
  bool isActive = true;

  @override
  int get tick => 0;

  @override
  void cancel() => isActive = false;
}

class FakeStoredLogin implements StoredLogin {
  FakeStoredLogin([this.value = const {'key': 'fake-key'}]);
  Map<String, Object?>? value;
  final written = <Map<String, Object?>>[];
  bool revoked = false;
  bool broken = false;
  Future<void>? hold;

  @override
  Future<Map<String, Object?>?> read() async {
    if (broken) {
      throw const SourceError(
        SourceErrorKind.unreachable,
        loginStoreUnavailable: true,
      );
    }
    return value;
  }

  @override
  Future<void> write(Map<String, Object?> auth) async {
    await hold;
    if (broken) throw StateError('keyring');
    if (revoked) return;
    written.add(auth);
    value = auth;
  }
}

/// A source over a fake Telegram, with its own time.
class Rig {
  Rig({int Function()? readsAtOnce}) {
    source = TelegramBotSource(
      telegram.client,
      ownerFolderName: () => ownerName,
      schedule: time.schedule,
      readsAtOnce: readsAtOnce,
    );
  }

  static const ownerName = 'Sent to the fake bot';
  static const savedName = 'Fake saved messages';

  final time = ManualTime();
  late final telegram = FakeTelegram(schedule: time.schedule);
  final login = FakeStoredLogin();
  final http = SourceHttpClient();
  late final TelegramBotSource source;
  late final accounts = TelegramSource(
    telegram.client,
    savedFolderName: () => savedName,
    schedule: time.schedule,
  );

  StorageProvider open({
    String? accountUid = 'uid',
    String generation = 'g1',
    StoredLogin? store,
  }) => source.open(
    CloudOpenRequest(
      http: http,
      accountUid: accountUid,
      login: store ?? login,
      loginGeneration: generation,
    ),
  );

  static Future<void> close(StorageProvider provider) =>
      (provider as ClosableProvider).close();

  void post(
    List<int> bytes, {
    int message = 5,
    int documentId = 99,
    bool restricted = false,
    bool noForwards = false,
    bool ttlPeriod = false,
    bool ttlSeconds = false,
  }) => telegram.post(
    TgFile(
      chat: channel,
      message: message,
      documentId: documentId,
      size: bytes.length,
      mimeType: 'audio/mpeg',
      restricted: restricted,
      noForwards: noForwards,
      ttlPeriod: ttlPeriod,
      ttlSeconds: ttlSeconds,
    ),
    bytes,
  );
}
