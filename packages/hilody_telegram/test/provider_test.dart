import 'dart:async';
import 'dart:typed_data';

import 'package:hilody_source_api/hilody_source_api.dart';
import 'package:hilody_source_api/testing.dart';
import 'package:hilody_telegram/hilody_telegram.dart';
import 'package:test/test.dart';

import 'support.dart';

const kb = 1024;
final song = List.generate(1500 * kb + 7, (i) => (i * 31 + (i >> 10)) % 251);
const expired = TelegramFailure(TelegramFailureKind.fileReferenceExpired);
TelegramFailure limited(int seconds) =>
    TelegramFailure(TelegramFailureKind.rateLimited, seconds: seconds);

void main() {
  late Rig rig;
  late StorageProvider provider;
  setUp(() {
    rig = Rig()..post(song);
    provider = rig.open();
  });

  Future<Result<SourceStreamResponse, SourceError>> ask({
    int start = 0,
    int? end,
    SourcePriority priority = SourcePriority.playback,
    CancelToken? cancel,
    String at = locator,
  }) => provider.openRange(
    at,
    start: start,
    endInclusive: end,
    priority: priority,
    cancel: cancel ?? CancelToken(),
  );

  Future<List<int>> read(SourceStreamResponse response) async => [
    for (final chunk in await response.body.toList()) ...chunk,
  ];

  test('openRange keeps the contract', () async {
    await checkOpenRange(provider, locator, song);
  });

  test('requests grow to 512 KB and stay inside their block', () async {
    final response = unwrap(await ask(start: 1500));
    expect(await read(response), song.sublist(1500));
    expect(response.headers['etag'], '99');
    expect(response.headers['content-type'], 'audio/mpeg');
    expect(response.headers['content-length'], '${song.length - 1500}');
    // The fake refuses a request that is unaligned or crosses a block.
    expect(rig.telegram.parts.map((p) => p.limit ~/ kb).take(4), [
      128,
      256,
      512,
      127,
    ]);
    expect(rig.telegram.parts.first.offset, kb);
    expect(rig.telegram.count('file'), 1);
  });

  test('the message is read once for all openings of a song', () async {
    await read(unwrap(await ask(end: 10)));
    await read(unwrap(await ask(start: 100, end: 200)));
    expect(rig.telegram.count('file'), 1);
  });

  test('an expired file reference passes once and fails twice', () async {
    rig.telegram.failures['part'] = [expired];
    expect(await read(unwrap(await ask(end: 9))), song.sublist(0, 10));
    expect(rig.telegram.count('file'), 2);
    rig.telegram.failures['part'] = [expired, expired];
    expect(errorOf(await ask(end: 9)).kind, SourceErrorKind.protocol);
    expect(rig.telegram.count('file'), 3);
  });

  test('a file replaced under an expired reference is not mixed in', () async {
    await read(unwrap(await ask(end: 9)));
    rig.post(song, documentId: 100);
    rig.telegram.failures['part'] = [expired];
    expect(errorOf(await ask(end: 9)).kind, SourceErrorKind.protocol);
  });

  test('a message that is gone is a lost track', () async {
    rig.telegram.delete(channel, 5);
    final error = errorOf(await ask());
    expect(error.kind, SourceErrorKind.notFound);
    expect(error.trackGone, isTrue);
  });

  test('a restricted message is not played and not lost', () async {
    rig.post(song, restricted: true);
    final error = errorOf(await ask());
    expect(error.kind, SourceErrorKind.notFound);
    expect(error.trackGone, isFalse);
    expect(rig.telegram.count('part'), 0);
  });

  test('a locator of another shape asks nothing', () async {
    for (final at in ['c7/5', 'x7/5/a.mp3', 'c7/a/b.mp3', 'c7/5/a/b.mp3']) {
      expect(errorOf(await ask(at: at)).kind, SourceErrorKind.protocol);
    }
    expect(rig.telegram.calls, isEmpty);
    await ask(at: 'c7.3/5/a.mp3', end: 1);
    expect(rig.telegram.count('file'), 1);
  });

  test('a paused reader has one request ahead of it', () async {
    final response = unwrap(await ask());
    expect(rig.telegram.parts, hasLength(1));
    late StreamSubscription<List<int>> reader;
    reader = response.body.listen((_) => reader.pause());
    await pump();
    expect(rig.telegram.parts, hasLength(2));
    reader.resume();
    await pump();
    expect(rig.telegram.parts, hasLength(3));
    await reader.cancel();
  });

  test('a cancel in the middle asks nothing more', () async {
    final cancel = CancelToken();
    final response = unwrap(await ask(cancel: cancel));
    final errors = <Object>[];
    var chunks = 0;
    final done = Completer<void>();
    final held = Completer<void>();
    response.body.listen(
      (_) {
        if (++chunks == 1) {
          rig.telegram.holds['part'] = held.future;
          scheduleMicrotask(cancel.cancel);
        }
      },
      onError: errors.add,
      onDone: done.complete,
    );
    await done.future;
    expect(chunks, 1);
    expect((errors.single as SourceError).kind, SourceErrorKind.cancelled);
    final asked = rig.telegram.parts.length;
    held.complete();
    await pump();
    expect(rig.telegram.parts, hasLength(asked));
    expect(asked, lessThanOrEqualTo(2));
  });

  test('a chunk that arrived before the cancel is not handed on', () async {
    final cancel = CancelToken();
    final response = unwrap(await ask(cancel: cancel));
    final errors = <Object>[];
    var chunks = 0;
    late StreamSubscription<List<int>> reader;
    reader = response.body.listen((_) {
      chunks++;
      reader.pause();
    }, onError: errors.add);
    await pump();
    cancel.cancel();
    reader.resume();
    await pump();
    expect(chunks, 1);
    expect((errors.single as SourceError).kind, SourceErrorKind.cancelled);
    expect(rig.telegram.parts, hasLength(2));
  });

  test('a reader that leaves stops the requests', () async {
    final response = unwrap(await ask());
    late StreamSubscription<List<int>> reader;
    reader = response.body.listen((_) => unawaited(reader.cancel()));
    await pump();
    expect(rig.telegram.parts, hasLength(2));
  });

  test('an opening cancelled while Telegram is silent ends at once', () async {
    rig.telegram.holds['file'] = Completer<void>().future;
    final cancel = CancelToken();
    final opening = ask(cancel: cancel);
    await pump();
    cancel.cancel();
    expect(errorOf(await opening).kind, SourceErrorKind.cancelled);
  });

  test('a failure in the middle of the body is a source error', () async {
    final response = unwrap(await ask());
    rig.telegram.failures['part'] = [
      const TelegramFailure(TelegramFailureKind.timeout),
    ];
    await expectLater(
      response.body.toList(),
      throwsA(
        isA<SourceError>().having(
          (e) => e.kind,
          'kind',
          SourceErrorKind.timeout,
        ),
      ),
    );
  });

  test('a fault of the server keeps its status for the app', () async {
    final response = unwrap(await ask());
    rig.telegram.failures['part'] = [
      const TelegramFailure(TelegramFailureKind.network, code: -503),
    ];
    await expectLater(
      response.body.toList(),
      throwsA(
        isA<SourceError>()
            .having((e) => e.kind, 'kind', SourceErrorKind.unreachable)
            .having((e) => e.statusCode, 'statusCode', 503),
      ),
    );
  });

  test('playback waits out a short rate limit in place', () async {
    rig.telegram.failures['part'] = [limited(3)];
    var answered = false;
    final opening = ask(end: 9).whenComplete(() => answered = true);
    await rig.time.pass(const Duration(seconds: 2));
    expect(answered, isFalse);
    await rig.time.pass(const Duration(seconds: 1));
    expect(await read(unwrap(await opening)), song.sublist(0, 10));
  });

  test('a scan, a long limit and a second limit are told at once', () async {
    for (final (failures, priority, seconds) in [
      ([limited(3)], SourcePriority.scan, 3),
      ([limited(6)], SourcePriority.playback, 6),
    ]) {
      // A scan reads a block of messages, playing its one message.
      rig.telegram.failures[priority == SourcePriority.scan
              ? 'messagesById'
              : 'file'] =
          failures;
      final error = errorOf(await ask(priority: priority));
      expect(error.kind, SourceErrorKind.rateLimited);
      expect(error.retryAfter, Duration(seconds: seconds));
    }
    rig.telegram.failures['file'] = [limited(1), limited(2)];
    final opening = ask();
    await rig.time.pass(const Duration(seconds: 1));
    expect(errorOf(await opening).retryAfter, const Duration(seconds: 2));
  });

  test('playback goes ahead of a scan, and scans go one by one', () async {
    // In two blocks, so that the scans ask twice.
    for (final message in [6, 107]) {
      rig.post(song, message: message);
    }
    rig.telegram.join(channel, 'Fake channel');
    final playing = Completer<void>();
    final scanning = Completer<void>();
    rig.telegram.holds['file'] = playing.future;
    final play = ask(end: 9);
    await pump();
    rig.telegram.holds['messagesById'] = scanning.future;
    Future<void> scan(int message) =>
        ask(at: 'c7/$message/a.mp3', end: 9, priority: SourcePriority.scan);
    final first = scan(6);
    final second = scan(107);
    await pump();
    expect(
      rig.telegram.count('messagesById'),
      0,
      reason: 'a play is waited for',
    );
    rig.telegram.holds.remove('file');
    playing.complete();
    await play;
    await pump();
    expect(rig.telegram.count('messagesById'), 1, reason: 'one scan at a time');
    scanning.complete();
    var done = false;
    unawaited(Future.wait([first, second]).then((_) => done = true));
    while (!done) {
      await rig.time.pass(const Duration(milliseconds: 500));
    }
    expect(rig.telegram.count('messagesById'), 2);
  });

  test('a scan cancelled in the queue asks nothing', () async {
    final playing = Completer<void>();
    rig.telegram.holds['file'] = playing.future;
    final play = ask(end: 9);
    await pump();
    final cancel = CancelToken();
    final scan = ask(priority: SourcePriority.scan, cancel: cancel, end: 9);
    await pump();
    cancel.cancel();
    expect(errorOf(await scan).kind, SourceErrorKind.cancelled);
    playing.complete();
    await play;
    await pump();
    expect(rig.telegram.count('file'), 1);
  });

  test('a song that forbids saving, or does not last, is not kept', () async {
    final keeps = provider as KeepPolicyProvider;
    Future<bool> mayKeep(int message) async =>
        unwrap(await keeps.mayKeep('c7/$message/a.mp3', cancel: CancelToken()));
    rig
      ..post([1], message: 11, noForwards: true)
      ..post([1], message: 12, ttlPeriod: true)
      ..post([1], message: 13, ttlSeconds: true)
      ..post([1], message: 14, restricted: true);
    expect(await mayKeep(5), isTrue);
    for (final message in [11, 12, 13, 14]) {
      expect(await mayKeep(message), isFalse, reason: 'message $message');
    }
    final gone = errorOf(
      await keeps.mayKeep('c7/15/a.mp3', cancel: CancelToken()),
    );
    expect(gone.trackGone, isTrue);
  });

  test('the cover is the thumbnail, and there are no lyrics', () async {
    rig.telegram.cover = Uint8List.fromList([1, 2]);
    // A block of messages is read of a chat the bot is in only.
    rig.telegram.join(channel, 'Fake channel');
    final cancel = CancelToken();
    expect(provider, isA<ThumbnailProvider>());
    expect(unwrap(await provider.fetchCover(locator, cancel: cancel)), [1, 2]);
    expect(unwrap(await provider.fetchLyrics(locator, cancel: cancel)), isNull);
  });

  test('covers of a scan take turns, those of a list do not', () async {
    rig.telegram.join(channel, 'Fake channel');
    final covers = provider as ThumbnailProvider;
    for (final (priority, out) in [
      (SourcePriority.scan, 2),
      (SourcePriority.interactive, 3),
    ]) {
      final hold = Completer<void>();
      rig.telegram.holds['thumbnail'] = hold.future;
      final before = rig.telegram.count('thumbnail');
      final asked = [
        for (var i = 0; i < 3; i++)
          covers.fetchCover(locator, priority: priority, cancel: CancelToken()),
      ];
      await pump();
      expect(
        rig.telegram.count('thumbnail') - before,
        out,
        reason: priority.name,
      );
      hold.complete();
      for (final cover in await Future.wait(asked)) {
        unwrap(cover);
      }
    }
  });

  test('connect names the account and hands on its login', () async {
    final result = unwrap(await provider.connect(cancel: CancelToken()));
    expect(result.account, '1111');
    expect(result.serverName, 'Fake user');
    expect(result.auth, {'key': 'fake-key'});
  });

  test('signing out ends the session', () async {
    final signOut = provider as SignOutProvider;
    unwrap(await signOut.signOut(cancel: CancelToken()));
    expect(rig.telegram.revoked, {'fake-key'});
    expect(errorOf(await ask()).kind, SourceErrorKind.authFailed);
  });

  test('signing out of an ended session succeeds', () async {
    final signOut = provider as SignOutProvider;
    rig.telegram.failures['logOut'] = [
      const TelegramFailure(TelegramFailureKind.loginRequired),
    ];
    unwrap(await signOut.signOut(cancel: CancelToken()));
    // Already ended when the connection opens.
    rig.telegram.failures['open'] = [
      const TelegramFailure(TelegramFailureKind.loginRequired),
    ];
    final other = rig.open(generation: 'g2') as SignOutProvider;
    unwrap(await other.signOut(cancel: CancelToken()));
  });

  test('bytes short of what was asked are a failure', () async {
    rig.telegram.post(
      const TgFile(
        chat: channel,
        message: 5,
        documentId: 99,
        size: 100,
        mimeType: 'audio/mpeg',
      ),
      List.filled(50, 1),
    );
    final response = unwrap(await ask());
    await expectLater(
      response.body.toList(),
      throwsA(
        isA<SourceError>().having(
          (e) => e.kind,
          'kind',
          SourceErrorKind.protocol,
        ),
      ),
    );
  });

  test('each failure has its error of the contract', () async {
    for (final (failure, kind) in [
      (TelegramFailureKind.network, SourceErrorKind.unreachable),
      (TelegramFailureKind.timeout, SourceErrorKind.timeout),
      (TelegramFailureKind.notFound, SourceErrorKind.notFound),
      (TelegramFailureKind.protocol, SourceErrorKind.protocol),
      (TelegramFailureKind.closed, SourceErrorKind.cancelled),
    ]) {
      rig.telegram.failures['file'] = [TelegramFailure(failure)];
      final error = errorOf(await ask());
      expect(error.kind, kind);
      expect(error.trackGone, isFalse);
    }
  });

  test('the two sources differ by their kind and what they scan', () {
    final account = rig.accounts;
    expect(rig.source.kind, 'telegram_bot');
    expect(account.kind, 'telegram');
    for (final source in [rig.source, account]) {
      expect(unwrap2(source.normalizeRoot('anything')), '');
      expect(source.sameServer('a', 'b'), isTrue);
      expect(source.traits.loginInKeyring, isTrue);
      expect(source.traits.scansIntoLibrary, isTrue);
      expect(source.traits.songsDirectlyInFolder, isTrue);
    }
  });

  test('no text of an object holds the login', () async {
    await provider.connect(cancel: CancelToken());
    const login = TelegramLogin({'key': 'fake-key'});
    for (final object in <Object>[
      login,
      provider,
      rig.source,
      rig.telegram,
      rig.telegram.clients.single,
    ]) {
      expect('$object', isNot(contains('fake-key')));
    }
  });
}

String unwrap2(Result<String, Object> result) => switch (result) {
  Ok(:final value) => value,
  Err() => throw StateError('refused'),
};
