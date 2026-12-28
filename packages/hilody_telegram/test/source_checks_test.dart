// What both sources owe the app, checked over the test double.
import 'dart:async';

import 'package:hilody_source_api/hilody_source_api.dart';
import 'package:hilody_source_api/net.dart';
import 'package:hilody_source_api/testing.dart';
import 'package:hilody_telegram/hilody_telegram.dart';
import 'package:hilody_telegram/testing.dart';
import 'package:test/test.dart';

import 'support.dart';

/// The pace of a scan and the write to the keyring pass at once. The longer
/// waits of a connection keep their length, and end with the test.
Timer _schedule(Duration delay, void Function() run) {
  final timer = Timer(
    delay <= const Duration(seconds: 1) ? Duration.zero : delay,
    run,
  );
  addTearDown(timer.cancel);
  return timer;
}

void main() {
  // More than one page of a chat, so that a scan can be cancelled midway.
  final messages = [for (var i = 1; i <= 101; i++) i];
  final songs = {for (final i in messages) 'c7/$i/song$i.mp3'};

  for (final (name, key, create) in [
    (
      'bot',
      'fake-key',
      (FakeTelegram telegram) => TelegramBotSource(
        telegram.client,
        ownerFolderName: () => 'Sent to the fake bot',
        schedule: _schedule,
      ),
    ),
    (
      'account',
      'fake-account',
      (FakeTelegram telegram) => TelegramSource(
        telegram.client,
        savedFolderName: () => 'Fake saved messages',
        schedule: _schedule,
      ),
    ),
  ]) {
    group(name, () {
      late TelegramCloudSource source;
      late CloudOpenRequest request;

      setUp(() {
        final telegram = FakeTelegram(schedule: _schedule)
          ..join(channel, 'Fake channel')
          ..idAsks = 1000;
        for (final message in messages) {
          telegram.post(
            TgFile(
              chat: channel,
              message: message,
              documentId: message,
              size: 3,
              mimeType: 'audio/mpeg',
              name: 'song$message.mp3',
              music: true,
            ),
            [1, 2, 3],
          );
        }
        source = create(telegram);
        final http = SourceHttpClient();
        addTearDown(http.close);
        request = CloudOpenRequest(
          http: http,
          accountUid: 'uid',
          login: FakeStoredLogin({'key': key}),
          loginGeneration: 'g1',
        );
      });

      test('keeps the rules of a source', () async {
        await checkSource(source, request);
      });

      test('scans and browses the same songs', () async {
        await checkScan(() => source.open(request), 'c7', songs);
        final provider = source.open(request);
        addTearDown((provider as ClosableProvider).close);
        await checkFolderBrowse(
          source.browse(provider, 'uid')! as FolderCloudBrowse,
          'c7',
          songs,
        );
      });

      test('signs out', () async {
        final provider = source.open(request);
        addTearDown((provider as ClosableProvider).close);
        await checkSignOut(provider);
      });
    });
  }
}
