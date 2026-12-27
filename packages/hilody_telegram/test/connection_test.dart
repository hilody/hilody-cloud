import 'dart:async';

import 'package:hilody_source_api/hilody_source_api.dart';
import 'package:hilody_telegram/hilody_telegram.dart';
import 'package:test/test.dart';

import 'support.dart';

const linger = Duration(seconds: 60);
const second = Duration(seconds: 1);

Future<void> use(StorageProvider provider) async =>
    unwrap(await provider.connect(cancel: CancelToken()));

void main() {
  late Rig rig;
  setUp(() => rig = Rig());

  test('two openings of an account share one connection', () async {
    await Future.wait([use(rig.open()), use(rig.open())]);
    expect(rig.telegram.clients, hasLength(1));
    expect(rig.telegram.duplicated, isFalse);
  });

  test('a check has its own connection, closed when it is given up', () async {
    final checks = [
      rig.open(accountUid: null, store: FakeStoredLogin({'key': 'one'})),
      rig.open(accountUid: null, store: FakeStoredLogin({'key': 'two'})),
    ];
    for (final check in checks) {
      await use(check);
    }
    expect(rig.telegram.clients, hasLength(2));
    final hold = Completer<void>();
    rig.telegram.holds['close'] = hold.future;
    var closed = false;
    unawaited(Rig.close(checks.first).then((_) => closed = true));
    await pump();
    expect(rig.telegram.clients.first.closed, isTrue);
    expect(closed, isFalse, reason: 'the client has not closed yet');
    hold.complete();
    await pump();
    expect(closed, isTrue);
  });

  test('the account opens only after its check has closed', () async {
    final check = rig.open(accountUid: null);
    await use(check);
    final real = use(rig.open());
    await pump();
    expect(rig.telegram.count('open'), 1);
    final hold = Completer<void>();
    rig.telegram.holds['close'] = hold.future;
    unawaited(Rig.close(check));
    await pump();
    expect(rig.telegram.count('open'), 1);
    hold.complete();
    await real;
    expect(rig.telegram.duplicated, isFalse);
  });

  test('a connection given back is used again for 60 seconds', () async {
    final first = rig.open();
    await use(first);
    await Rig.close(first);
    await rig.time.pass(linger - second);
    final next = rig.open();
    await use(next);
    expect(rig.telegram.clients, hasLength(1));
    // In use again: the old wait must not close it.
    await rig.time.pass(linger);
    expect(rig.telegram.clients.single.closed, isFalse);
    await Rig.close(next);
    await rig.time.pass(linger);
    expect(rig.telegram.clients.single.closed, isTrue);
  });

  test('it stays while one of its users stays', () async {
    final first = rig.open();
    final other = rig.open();
    await use(first);
    await use(other);
    await Rig.close(first);
    await rig.time.pass(linger);
    expect(rig.telegram.clients.single.closed, isFalse);
  });

  test('a new connection waits until the closing one is gone', () async {
    final first = rig.open();
    await use(first);
    final hold = Completer<void>();
    rig.telegram.holds['close'] = hold.future;
    await Rig.close(first);
    await rig.time.pass(linger);
    final next = use(rig.open());
    await pump();
    expect(rig.telegram.count('open'), 1);
    hold.complete();
    await next;
    expect(rig.telegram.count('open'), 2);
    expect(rig.telegram.duplicated, isFalse);
  });

  test('two sign-ins are two connections, and the old one does not write over '
      'the new session', () async {
    final old = FakeStoredLogin({'key': 'old'});
    final fresh = FakeStoredLogin({'key': 'new'});
    final first = rig.open(store: old);
    await use(first);
    old.revoked = true;
    await use(rig.open(store: fresh, generation: 'g2'));
    expect(rig.telegram.clients, hasLength(2));
    await Rig.close(first);
    rig.telegram.clients.first.changeLogin({'key': 'old', 'dc': 2});
    await rig.time.pass(linger);
    expect(fresh.written, isEmpty);
    expect(fresh.value, {'key': 'new'});
    expect(old.value, {'key': 'old'});
  });

  test('changes of the login are written together after a second', () async {
    await use(rig.open());
    final client = rig.telegram.clients.single;
    client.changeLogin({'key': 'fake-key', 'dc': 2});
    client.changeLogin({'key': 'fake-key', 'dc': 3});
    expect(rig.login.written, isEmpty);
    await rig.time.pass(second);
    expect(rig.login.written, [
      {'key': 'fake-key', 'dc': 3},
    ]);
  });

  test(
    'closing writes what is left, without waiting for the keyring',
    () async {
      final provider = rig.open();
      await use(provider);
      final hold = Completer<void>();
      rig.login.hold = hold.future;
      rig.telegram.clients.single.changeLogin({'key': 'fake-key', 'dc': 2});
      // No time passes: only the close can write it.
      rig.telegram.failures['me'] = [
        const TelegramFailure(TelegramFailureKind.loginRequired),
      ];
      await provider.connect(cancel: CancelToken());
      // The next one opens while the keyring still hangs.
      await use(rig.open());
      hold.complete();
      await pump();
      expect(rig.login.value, {'key': 'fake-key', 'dc': 2});
    },
  );

  test('a login the keyring refused is kept and written with the next '
      'change', () async {
    final first = rig.open();
    await use(first);
    rig.login.broken = true;
    rig.telegram.clients.single.changeLogin({'key': 'fake-key', 'dc': 2});
    await rig.time.pass(second);
    expect(rig.login.written, isEmpty);
    await use(first);
    await Rig.close(first);
    await rig.time.pass(linger);

    rig.login.broken = false;
    await use(rig.open());
    final auth = unwrap(await rig.open().connect(cancel: CancelToken())).auth;
    expect(auth['dc'], 2, reason: 'newer than what the keyring holds');
    rig.telegram.clients.last.changeLogin({'key': 'fake-key', 'dc': 3});
    await rig.time.pass(second);
    expect(rig.login.value, {'key': 'fake-key', 'dc': 3});
  });

  test('a refused login breaks the connection; the next opening makes a new '
      'one', () async {
    final first = rig.open();
    await use(first);
    rig.telegram.failures['me'] = [
      const TelegramFailure(TelegramFailureKind.loginRequired),
    ];
    final refused = await first.connect(cancel: CancelToken());
    expect(errorOf(refused).kind, SourceErrorKind.authFailed);
    await pump();
    expect(rig.telegram.clients.single.closed, isTrue);
    await use(rig.open());
    expect(rig.telegram.clients, hasLength(2));
    // The broken one stays broken for those who had it.
    final again = await first.connect(cancel: CancelToken());
    expect(errorOf(again).kind, SourceErrorKind.authFailed);
    expect(rig.telegram.clients, hasLength(2));
  });

  test('a connection that failed to open is tried again', () async {
    rig.telegram.failures['open'] = [
      const TelegramFailure(TelegramFailureKind.network),
    ];
    final provider = rig.open();
    final failed = await provider.connect(cancel: CancelToken());
    expect(errorOf(failed).kind, SourceErrorKind.unreachable);
    await use(provider);
    expect(rig.telegram.clients, hasLength(2));
    expect(rig.telegram.clients.first.closed, isTrue);
  });

  test('no stored login is a refused one; a silent keyring is not', () async {
    rig.login.value = null;
    final none = await rig.open().connect(cancel: CancelToken());
    expect(errorOf(none).kind, SourceErrorKind.authFailed);
    rig.login.broken = true;
    final silent = await rig.open().connect(cancel: CancelToken());
    expect(errorOf(silent).loginStoreUnavailable, isTrue);
    expect(rig.telegram.clients, isEmpty);
  });

  test('a provider given back asks nothing more', () async {
    final provider = rig.open();
    await use(provider);
    await Rig.close(provider);
    final after = await provider.connect(cancel: CancelToken());
    expect(errorOf(after).kind, SourceErrorKind.cancelled);
    expect(rig.telegram.count('me'), 1);
  });
}
