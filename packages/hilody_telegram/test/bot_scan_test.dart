// The parts of the bot scan that need no app: reading tags and the pace. The
// passes themselves are tested with the app's own runner.
import 'dart:async';

import 'package:hilody_source_api/hilody_source_api.dart';
import 'package:hilody_telegram/hilody_telegram.dart';
import 'package:test/test.dart';

import 'support.dart';

void main() {
  late Rig rig;
  late StorageProvider provider;
  final cancel = CancelToken();

  setUp(() {
    rig = Rig();
    rig.telegram.join(channel, 'Fake channel');
    rig.telegram.idAsks = 1000;
    provider = rig.open();
  });

  void song(int message) => rig.telegram.post(
    TgFile(
      chat: channel,
      message: message,
      documentId: message,
      size: 3,
      mimeType: 'audio/mpeg',
      name: 'song$message.mp3',
    ),
    [1, 2, 3],
  );

  Future<Result<SourceStreamResponse, SourceError>> read(
    int message, {
    SourcePriority priority = SourcePriority.scan,
    CancelToken? token,
  }) => provider.openRange(
    'c7/$message/song$message.mp3',
    start: 0,
    priority: priority,
    cancel: token ?? cancel,
  );

  Future<void> drain(Result<SourceStreamResponse, SourceError> opened) =>
      unwrap(opened).body.drain();

  Future<void> connect() async =>
      unwrap(await provider.connect(cancel: cancel));

  test('reads of 100 songs in a row ask for their messages once', () async {
    for (var id = 1; id <= 100; id++) {
      song(id);
    }
    await connect();
    final hold = Completer<void>();
    rig.telegram.holds['messagesById'] = hold.future;
    // The app reads them oldest first.
    final reads = [for (var id = 1; id <= 100; id++) read(id)];
    await pump();
    hold.complete();
    for (final opened in await Future.wait(reads)) {
      await drain(opened);
    }
    expect(rig.telegram.count('messagesById'), 1);
    expect(rig.telegram.count('file'), 0);
  });

  test('a read given up leaves the shared one to the others', () async {
    song(1);
    song(2);
    await connect();
    final hold = Completer<void>();
    rig.telegram.holds['messagesById'] = hold.future;
    final token = CancelToken();
    final first = read(2, token: token);
    final second = read(1);
    await pump();
    token.cancel();
    expect(errorOf(await first).kind, SourceErrorKind.cancelled);
    hold.complete();
    await drain(await second);
    expect(rig.telegram.count('messagesById'), 1);
  });

  test('playing asks for its own message only', () async {
    song(5);
    await drain(await read(5, priority: SourcePriority.playback));
    expect(rig.telegram.count('file'), 1);
    expect(rig.telegram.count('messagesById'), 0);
  });

  test('an id left without an answer is not a lost track', () async {
    song(1);
    song(2);
    rig.telegram.unanswered.add(1);
    await drain(await read(1));
    expect(rig.telegram.count('file'), 1);
  });

  test('a scan that waited for its pace still lets playing first', () async {
    song(5);
    await drain(await read(5));
    final scan = read(105);
    await pump();
    final hold = Completer<void>();
    rig.telegram.holds['file'] = hold.future;
    final play = read(1, priority: SourcePriority.playback);
    await rig.time.pass(const Duration(milliseconds: 500));
    expect(rig.telegram.count('messagesById'), 1);
    hold.complete();
    await play;
    await scan;
    expect(rig.telegram.count('messagesById'), 2);
  });

  test('a message that is gone is told as a lost track', () async {
    song(2);
    expect(errorOf(await read(1)).trackGone, isTrue);
  });

  test('a scan asks 500 ms apart, and 1 s apart after 30 requests', () async {
    final scanner = provider as RemoteScanProvider;
    await connect();
    final asked = <Duration>[];
    for (var i = 0; i < 33; i++) {
      // A new pass asks where the chat stands again.
      scanner.beginScan(null, full: false);
      var done = false;
      unawaited(scanner.probe('c7', cancel: cancel).then((_) => done = true));
      await pump();
      while (!done) {
        await rig.time.pass(const Duration(milliseconds: 500));
      }
      asked.add(rig.time.now);
    }
    Duration gap(int i) => asked[i] - asked[i - 1];
    expect(gap(1), const Duration(milliseconds: 500));
    expect(gap(29), const Duration(milliseconds: 500));
    expect(gap(30), const Duration(seconds: 1));
    expect(gap(32), const Duration(seconds: 1));

    // Playing does not wait for it.
    final before = rig.time.now;
    song(5);
    await drain(await read(5, priority: SourcePriority.playback));
    expect(rig.time.now, before);
  });

  test('a rate limit ends a scan request at once', () async {
    final scanner = provider as RemoteScanProvider;
    rig.telegram.failures['mark'] = [
      const TelegramFailure(TelegramFailureKind.rateLimited, seconds: 3),
    ];
    final error = errorOf(await scanner.probe('c7', cancel: cancel));
    expect(error.kind, SourceErrorKind.rateLimited);
    expect(error.retryAfter, const Duration(seconds: 3));
  });

  test('browsing names a song as the scan does', () async {
    song(5);
    unwrap(
      await rig.source
          .links(provider)!
          .addChannel('t.me/c/7/5', cancel: cancel),
    );
    final page = unwrap(
      await rig.source.browse(provider, 'uid')!.level('c7', cancel: cancel),
    );
    final item = page.files.single;
    expect(
      item.revision,
      encodeRemoteRevision(
        RemoteEntry(
          locator: item.locator,
          name: 'song5.mp3',
          size: 3,
          etag: '5',
        ),
      ),
    );
  });
}
