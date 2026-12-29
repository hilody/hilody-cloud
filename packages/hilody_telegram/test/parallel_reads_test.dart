import 'dart:async';

import 'package:hilody_source_api/hilody_source_api.dart';
import 'package:hilody_telegram/hilody_telegram.dart';
import 'package:hilody_telegram/src/connection_pool.dart';
import 'package:test/test.dart';

import 'support.dart';

/// Requests of one connection that answer when the test says so.
class Requests {
  Requests._(this.rig, this.connection);

  static Future<Requests> on(Rig rig) async {
    final connection = await rig.source.pool.acquire(
      CloudOpenRequest(
        http: rig.http,
        accountUid: 'uid',
        login: rig.login,
        loginGeneration: 'g1',
      ),
    );
    await connection.ready;
    return Requests._(rig, connection);
  }

  final Rig rig;
  final TelegramConnection connection;
  final started = <String>[];
  final _answers = <String, Completer<void>>{};

  Future<void> ask(
    String name, {
    SourcePriority priority = SourcePriority.scan,
    bool paced = false,
    CancelToken? cancel,
  }) => connection.call(priority, cancel ?? CancelToken(), (_) {
    started.add(name);
    return (_answers[name] = Completer<void>()).future;
  }, paced: paced)..ignore();

  Future<void> answer(String name, [Object? error]) async {
    final answer = _answers.remove(name)!;
    error == null ? answer.complete() : answer.completeError(error);
    await pump();
  }

  List<String> get out => [..._answers.keys];
}

void main() {
  Future<Requests> requests([int Function()? readsAtOnce]) =>
      Requests.on(Rig(readsAtOnce: readsAtOnce));

  /// Five reads asked for at once.
  Future<Requests> five([int Function()? readsAtOnce]) async {
    final r = await requests(readsAtOnce);
    for (final name in ['a', 'b', 'c', 'd', 'e']) {
      unawaited(r.ask(name));
    }
    await pump();
    return r;
  }

  test('two reads of a scan are out at once, never more', () async {
    final r = await five();
    expect(r.out, ['a', 'b']);
    await r.answer('a');
    expect(r.out, ['b', 'c']);
    await r.answer('c');
    expect(r.out, ['b', 'd']);
  });

  test('the app chooses how many, kept from 1 to 4', () async {
    for (final (chosen, out) in [(1, 1), (4, 4), (0, 1), (9, 4)]) {
      final r = await five(() => chosen);
      expect(r.out, hasLength(out), reason: '$chosen');
    }
  });

  test('a new choice counts from the next turn', () async {
    var chosen = 1;
    final r = await five(() => chosen);
    chosen = 4;
    await r.answer('a');
    expect(r.out, ['b', 'c', 'd', 'e']);
  });

  test('playing goes at once and no read starts before it ends', () async {
    final r = await five();
    unawaited(r.ask('play', priority: SourcePriority.playback));
    await pump();
    expect(r.out, ['a', 'b', 'play']);
    await r.answer('a');
    await r.answer('b');
    expect(r.out, ['play']);
    await r.answer('play');
    expect(r.out, ['c', 'd']);
  });

  test('paced requests never overlap; a read goes beside one', () async {
    final r = await requests();
    unawaited(r.ask('list', paced: true));
    unawaited(r.ask('block', paced: true));
    unawaited(r.ask('read'));
    await pump();
    expect(r.out, unorderedEquals(['list', 'read']));
    await r.answer('read');
    expect(r.out, ['list']);
    await r.answer('list');
    await r.rig.time.pass(ConnectionPool.scanGap);
    expect(r.out, ['block']);
  });

  test('after a rate limit one read at a time, for an hour', () async {
    final r = await five();
    await r.answer(
      'a',
      const TelegramFailure(TelegramFailureKind.rateLimited, seconds: 3),
    );
    await r.answer('b');
    expect(r.started, ['a', 'b'], reason: 'nothing is sent during the wait');
    unawaited(r.ask('play', priority: SourcePriority.playback));
    await pump();
    expect(r.out, ['play'], reason: 'the wait is of scans only');
    await r.answer('play');
    await r.rig.time.pass(const Duration(seconds: 3));

    await r.rig.source.pool.release(r.connection);
    await r.rig.time.pass(ConnectionPool.linger);
    final next = await Requests.on(r.rig);
    unawaited(next.ask('f'));
    unawaited(next.ask('g'));
    await pump();
    expect(next.out, ['f'], reason: 'also on a new connection');
    await next.rig.time.pass(ConnectionPool.slowFor);
    await next.answer('f');
    unawaited(next.ask('h'));
    await pump();
    expect(next.out, ['g', 'h']);
  });

  test('a limit on listing slows the reads and holds none back', () async {
    final r = await requests();
    unawaited(r.ask('list', paced: true));
    await pump();
    await r.answer(
      'list',
      const TelegramFailure(TelegramFailureKind.rateLimited, seconds: 30),
    );
    unawaited(r.ask('a'));
    unawaited(r.ask('b'));
    await pump();
    expect(r.out, ['a']);
    await r.answer('a');
    expect(r.out, ['b']);
  });

  test('a limit on playing leaves the reads as they were', () async {
    final r = await requests();
    unawaited(r.ask('play', priority: SourcePriority.playback));
    await pump();
    await r.answer(
      'play',
      const TelegramFailure(TelegramFailureKind.rateLimited, seconds: 30),
    );
    unawaited(r.ask('a'));
    unawaited(r.ask('b'));
    await pump();
    expect(r.out, ['a', 'b']);
  });

  test('a cancelled read keeps no turn, waiting or running', () async {
    final r = await requests();
    final running = CancelToken();
    final waiting = CancelToken();
    final first = r.ask('a', cancel: running);
    unawaited(r.ask('b'));
    final third = r.ask('c', cancel: waiting);
    unawaited(r.ask('d'));
    unawaited(r.ask('e'));
    await pump();
    waiting.cancel();
    running.cancel();
    await expectLater(first, throwsA(isA<TelegramFailure>()));
    await expectLater(third, throwsA(isA<TelegramFailure>()));
    expect(r.out, ['a', 'b'], reason: 'a is still out at Telegram');
    await r.answer('a');
    expect(r.started, ['a', 'b', 'd'], reason: 'c never reached Telegram');
    await r.answer('b');
    expect(r.out, ['d', 'e']);
  });
}
