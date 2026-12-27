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

  Future<Result<ConnectionResult, SourceError>> connect(StorageProvider p) =>
      p.connect(cancel: CancelToken());

  test('a request resting on a limit does not reach a closed client', () async {
    rig.telegram.failures['me'] = [
      const TelegramFailure(TelegramFailureKind.rateLimited, seconds: 4),
    ];
    final check = rig.open(accountUid: null);
    final asked = connect(check);
    await pump();
    await Rig.close(check);
    await rig.time.pass(const Duration(seconds: 4));
    expect(errorOf(await asked).kind, SourceErrorKind.cancelled);
    expect(rig.telegram.count('me'), 1);
  });

  test('a check given up while it opens asks nothing', () async {
    final hold = Completer<void>();
    rig.telegram.holds['open'] = hold.future;
    final check = rig.open(accountUid: null);
    final asked = connect(check);
    await pump();
    final closing = Rig.close(check);
    await pump();
    expect(rig.telegram.count('close'), 0, reason: 'open is still running');
    hold.complete();
    await closing;
    expect(errorOf(await asked).kind, SourceErrorKind.cancelled);
    expect(rig.telegram.count('me'), 0);
    expect(rig.telegram.count('close'), 1);
  });

  test('a queued request does not reach a closed client', () async {
    rig.post([1, 2]);
    final provider = rig.open();
    await use(provider);
    rig.telegram.holds['file'] = Completer<void>().future;
    Future<Result<SourceStreamResponse, SourceError>> ask(SourcePriority p) =>
        provider.openRange(
          locator,
          start: 0,
          priority: p,
          cancel: CancelToken(),
        );
    final play = ask(SourcePriority.playback);
    await pump();
    final scan = ask(SourcePriority.scan);
    await pump();
    await Rig.close(provider);
    await rig.time.pass(linger);
    expect(errorOf(await play).kind, SourceErrorKind.cancelled);
    expect(errorOf(await scan).kind, SourceErrorKind.cancelled);
    expect(rig.telegram.count('file'), 1);
  });

  test('a client that throws anything else gives a source error', () async {
    rig.telegram.failures['open'] = [StateError('fake')];
    final provider = rig.open();
    expect(errorOf(await connect(provider)).kind, SourceErrorKind.unreachable);
    rig.telegram.failures['me'] = [StateError('fake')];
    expect(errorOf(await connect(provider)).kind, SourceErrorKind.unreachable);
  });

  test('a close that failed keeps the key in use until one succeeds', () async {
    final first = rig.open();
    await use(first);
    rig.telegram.failures['close'] = [StateError('one'), StateError('two')];
    await Rig.close(first);
    await rig.time.pass(linger);
    final next = rig.open();
    expect(errorOf(await connect(next)).kind, SourceErrorKind.unreachable);
    expect(rig.telegram.failures['close'], isEmpty, reason: 'asked again');
    expect(rig.telegram.count('open'), 1);
    await use(next);
    expect(rig.telegram.count('open'), 2);
    expect(rig.telegram.duplicated, isFalse);
  });

  test('a close that hangs times the next opening out', () async {
    const limit = Duration(seconds: 15);
    final check = rig.open(accountUid: null);
    await use(check);
    final hold = Completer<void>();
    rig.telegram.holds['close'] = hold.future;
    var released = false;
    unawaited(Rig.close(check).then((_) => released = true));
    final next = rig.open();
    final asked = connect(next);
    await rig.time.pass(limit - second);
    expect(released, isFalse);
    await rig.time.pass(second);
    expect(released, isTrue);
    expect(errorOf(await asked).kind, SourceErrorKind.timeout);
    expect(rig.telegram.count('open'), 1);
    hold.complete();
    await pump();
    await use(next);
    expect(rig.telegram.count('open'), 2);
    expect(rig.telegram.duplicated, isFalse);
  });

  test('an opening takes the login that changed while it waited', () async {
    final first = rig.open();
    await use(first);
    final hold = Completer<void>();
    rig.telegram.holds['close'] = hold.future;
    await Rig.close(first);
    await rig.time.pass(linger);
    final next = use(rig.open());
    await pump();
    rig.telegram.clients.first.changeLogin({'key': 'fake-key', 'dc': 2});
    hold.complete();
    await next;
    expect(rig.telegram.clients.last.openedWith!.auth['dc'], 2);
  });

  test('an older login is never written after a newer one', () async {
    final first = rig.open();
    await use(first);
    final hold = Completer<void>();
    rig.login.hold = hold.future;
    final old = rig.telegram.clients.single;
    old.changeLogin({'key': 'fake-key', 'dc': 2});
    await rig.time.pass(second);
    old.changeLogin({'key': 'fake-key', 'dc': 3});
    await rig.time.pass(second);
    await Rig.close(first);
    await rig.time.pass(linger);
    await use(rig.open());
    rig.telegram.clients.last.changeLogin({'key': 'fake-key', 'dc': 4});
    await rig.time.pass(second);
    hold.complete();
    await pump();
    expect([for (final a in rig.login.written) a['dc']], [2, 4]);
  });

  test('a login changed while one is written is written too', () async {
    await use(rig.open());
    final hold = Completer<void>();
    rig.login.hold = hold.future;
    final client = rig.telegram.clients.single;
    client.changeLogin({'key': 'fake-key', 'dc': 2});
    await rig.time.pass(second);
    client.changeLogin({'key': 'fake-key', 'dc': 3});
    hold.complete();
    await rig.time.pass(second);
    expect(rig.login.value, {'key': 'fake-key', 'dc': 3});
  });

  test('a login changed on a check is still one key', () async {
    await use(rig.open(accountUid: null));
    rig.telegram.clients.single.changeLogin({'key': 'fake-key', 'dc': 2});
    rig.login.value = {'key': 'fake-key', 'dc': 2};
    final asked = connect(rig.open());
    await pump();
    expect(rig.telegram.count('open'), 1);
    expect(rig.telegram.duplicated, isFalse);
    await rig.time.pass(const Duration(seconds: 15));
    expect(errorOf(await asked).kind, SourceErrorKind.timeout);
  });

  test('the last user giving back writes the login at once', () async {
    final provider = rig.open();
    await use(provider);
    rig.telegram.clients.single.changeLogin({'key': 'fake-key', 'dc': 2});
    await Rig.close(provider);
    await pump();
    expect(rig.login.value, {'key': 'fake-key', 'dc': 2});
  });

  test('a signed out login is forgotten', () async {
    final provider = rig.open();
    await use(provider);
    final client = rig.telegram.clients.single;
    client.changeLogin({'key': 'fake-key', 'dc': 2});
    await rig.time.pass(second);
    unwrap(await (provider as SignOutProvider).signOut(cancel: CancelToken()));
    await pump();
    rig.login.value = {'key': 'other'};
    await use(rig.open());
    expect(rig.telegram.clients.last.openedWith!.auth, {'key': 'other'});
  });

  test('a login changed while the next one waits is still one key', () async {
    final first = rig.open();
    await use(first);
    final hold = Completer<void>();
    rig.telegram.holds['close'] = hold.future;
    await Rig.close(first);
    await rig.time.pass(linger);
    unawaited(connect(rig.open()));
    await pump();
    rig.telegram.clients.first.changeLogin({'key': 'fake-key', 'dc': 2});
    await rig.time.pass(second);
    unawaited(connect(rig.open(accountUid: null)));
    await pump();
    hold.complete();
    await pump();
    expect(rig.telegram.duplicated, isFalse);
  });

  test('a check opened from an older stored login is still one key', () async {
    final provider = rig.open();
    await use(provider);
    rig.login.broken = true;
    rig.telegram.clients.single.changeLogin({'key': 'fake-key', 'dc': 2});
    await rig.time.pass(second);
    await Rig.close(provider);
    await rig.time.pass(linger);
    rig.login.broken = false;
    await use(rig.open(accountUid: null));
    unawaited(connect(rig.open()));
    await pump();
    expect(rig.telegram.duplicated, isFalse);
  });

  test('a write still queued at sign-out is dropped', () async {
    final provider = rig.open();
    await use(provider);
    final hold = Completer<void>();
    rig.login.hold = hold.future;
    final client = rig.telegram.clients.single;
    client.changeLogin({'key': 'fake-key', 'dc': 2});
    await rig.time.pass(second);
    client.changeLogin({'key': 'fake-key', 'dc': 3});
    await rig.time.pass(second);
    unwrap(await (provider as SignOutProvider).signOut(cancel: CancelToken()));
    hold.complete();
    await pump();
    expect([for (final a in rig.login.written) a['dc']], [2]);
  });

  test('a login changed after sign-out is not written', () async {
    final provider = rig.open();
    await use(provider);
    final hold = Completer<void>();
    rig.telegram.holds['close'] = hold.future;
    unwrap(await (provider as SignOutProvider).signOut(cancel: CancelToken()));
    rig.telegram.clients.single.changeLogin({'key': 'fake-key', 'dc': 2});
    hold.complete();
    await rig.time.pass(second);
    expect(rig.login.written, isEmpty);
  });
}
