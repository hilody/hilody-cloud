import 'dart:async';

import 'package:hilody_source_api/hilody_source_api.dart';
import 'package:hilody_telegram/hilody_telegram.dart';
import 'package:hilody_telegram/src/connection_pool.dart';
import 'package:hilody_telegram/testing.dart';
import 'package:test/test.dart';

import 'support.dart';

const token = '4242:FakeFakeFakeFakeFakeFakeFakeFake';

void main() {
  late Rig rig;
  late FakeTelegram telegram;

  setUp(() {
    rig = Rig();
    telegram = rig.telegram..bots[token] = 4242;
  });

  TelegramFailure failureOf(SignInStep step) => (step as SignInFailed).failure;

  /// An account sign-in waiting for its code.
  Future<TelegramSignIn> atCode({String? account}) async {
    final signIn = rig.accounts.signIn(account: account);
    expect(await signIn.sendCode(telegram.phone), isA<SignInCode>());
    return signIn;
  }

  /// The step of [step] so far, or null while it waits.
  Future<SignInStep?> soFar(Future<SignInStep> step) async {
    SignInStep? got;
    unawaited(step.then((s) => got = s));
    await pump();
    return got;
  }

  group('bot', () {
    test('a text that is no token is refused without a connection', () async {
      final step = await rig.source.signIn().submit('4242:tooShortFake');

      expect(failureOf(step).kind, TelegramFailureKind.badToken);
      expect(telegram.clients, isEmpty);
    });

    test('a token Telegram does not know is wrong', () async {
      final step = await rig.source.signIn().submit('${token}x');

      expect(failureOf(step).kind, TelegramFailureKind.badToken);
    });

    test('a replaced token is told apart', () async {
      telegram.expiredTokens.add(token);

      final step = await rig.source.signIn().submit(token);

      expect(failureOf(step).kind, TelegramFailureKind.tokenExpired);
    });

    test('a pasted token signs in and only the session is kept', () async {
      final step = await rig.source.signIn().submit('  $token\n');

      final done = step as SignInDone;
      expect(done.user.id, 4242);
      expect('${done.login!.auth}', isNot(contains('FakeFake')));
      expect(telegram.clients.single.closed, isTrue);
    });

    test('the same bot signs in again with a new session', () async {
      final first = await rig.source.signIn().submit(token) as SignInDone;

      final again =
          await rig.source.signIn(account: '4242').submit(token) as SignInDone;

      expect(again.login!.auth, isNot(first.login!.auth));
      expect(telegram.count('logOut'), 0);
    });

    test('another bot is refused and signed out', () async {
      final step = await rig.source.signIn(account: '1').submit(token);

      expect(failureOf(step).kind, TelegramFailureKind.otherAccount);
      expect(telegram.revoked, hasLength(1));
      expect(telegram.clients.single.closed, isTrue);
    });

    test('the check of the app opens the new session alone', () async {
      final done = await rig.source.signIn().submit(token) as SignInDone;

      final check = rig.source.open(
        CloudOpenRequest(http: rig.http, storedAuth: done.login!.auth),
      );
      final result = unwrap(await check.connect(cancel: CancelToken()));

      expect(result.account, '4242');
      expect(telegram.duplicated, isFalse);
    });
  });

  group('account', () {
    test('the number, the code, then done', () async {
      final signIn = await atCode();

      final done = await signIn.submitCode(telegram.code) as SignInDone;

      expect(done.user.id, 1111);
      expect(done.user.name, 'Fake user');
      expect(done.login!.auth, {'key': 'fake-session-1'});
    });

    test('every kind of code reaches the screen', () async {
      for (final via in CodeVia.values) {
        for (final kind in CodeKind.values) {
          telegram.codeStep = SignInCode(via: via, kind: kind);
          final step = await rig.accounts.signIn().sendCode(telegram.phone);

          expect((step as SignInCode).via, via);
          expect(step.kind, kind);
        }
      }
    });

    test('a code is asked for again', () async {
      telegram.codeStep = const SignInCode(
        via: CodeVia.sms,
        kind: CodeKind.word,
        canResend: true,
      );
      final signIn = await atCode();

      expect(await signIn.resendCode(), isA<SignInCode>());
      expect(telegram.count('resendCode'), 1);
    });

    test('every failure keeps its kind and its wait', () async {
      for (final kind in TelegramFailureKind.values) {
        telegram.failures['sendCode'] = [TelegramFailure(kind, seconds: 7)];
        final step = await rig.accounts.signIn().sendCode(telegram.phone);

        expect(failureOf(step).kind, kind);
        expect(failureOf(step).seconds, 7);
      }
    });

    test('an error nobody knows is a network failure', () async {
      telegram.failures['sendCode'] = [StateError('odd')];

      final step = await rig.accounts.signIn().sendCode(telegram.phone);

      expect(failureOf(step).kind, TelegramFailureKind.network);
    });

    test('a wrong or expired code leaves the sign-in at the code', () async {
      final signIn = await atCode();

      final wrong = await signIn.submitCode('00000');
      telegram.codeExpired = true;
      final expired = await signIn.submitCode(telegram.code);
      telegram.codeExpired = false;

      expect(failureOf(wrong).kind, TelegramFailureKind.codeInvalid);
      expect(failureOf(expired).kind, TelegramFailureKind.codeExpired);
      expect(await signIn.submitCode(telegram.code), isA<SignInDone>());
    });

    test('a wrong password, then the right one', () async {
      telegram.password = 'fake-password';
      final signIn = await atCode();
      final asked = await signIn.submitCode(telegram.code) as SignInPassword;

      final wrong = await signIn.submitPassword('nope');
      final done = await signIn.submitPassword('fake-password');

      expect(asked.hint, 'Fake hint');
      expect(failureOf(wrong).kind, TelegramFailureKind.passwordInvalid);
      expect(done, isA<SignInDone>());
    });

    test('someone else signing in again is refused and signed out', () async {
      final signIn = await atCode(account: '2222');

      final step = await signIn.submitCode(telegram.code);

      expect(failureOf(step).kind, TelegramFailureKind.otherAccount);
      expect(telegram.revoked, {'fake-session-1'});
    });

    test('a client that did not open is replaced at the next call', () async {
      telegram.failures['open'] = [
        const TelegramFailure(TelegramFailureKind.network),
      ];
      final signIn = rig.accounts.signIn();

      final failed = await signIn.sendCode(telegram.phone);

      expect(failureOf(failed).kind, TelegramFailureKind.network);
      expect(await signIn.sendCode(telegram.phone), isA<SignInCode>());
      expect(telegram.clients, hasLength(2));
    });

    test('a button pressed twice sends once', () async {
      final signIn = await atCode();
      final held = Completer<void>();
      telegram.holds['submitCode'] = held.future;

      final first = signIn.submitCode(telegram.code);
      final second = signIn.submitCode(telegram.code);
      await pump();
      held.complete();

      expect(await second, same(await first));
      expect(telegram.count('submitCode'), 1);
    });

    test('another call while one runs is refused, not answered', () async {
      final held = Completer<void>();
      telegram.holds['sendCode'] = held.future;
      final signIn = rig.accounts.signIn();
      final first = signIn.sendCode(telegram.phone);

      final number = await signIn.sendCode('9996620000');
      final code = await signIn.submitCode(telegram.code);
      held.complete();

      expect(failureOf(number).kind, TelegramFailureKind.busy);
      expect(failureOf(code).kind, TelegramFailureKind.busy);
      expect(await first, isA<SignInCode>());
      expect(await signIn.submitCode(telegram.code), isA<SignInDone>());
    });

    test('a call after done opens nothing', () async {
      final signIn = await atCode();
      await signIn.submitCode(telegram.code);

      final step = await signIn.sendCode(telegram.phone);

      expect(failureOf(step).kind, TelegramFailureKind.closed);
      expect(telegram.clients, hasLength(1));
    });
  });

  group('done', () {
    test('waits until the connection has closed', () async {
      final signIn = await atCode();
      final held = Completer<void>();
      telegram.holds['close'] = held.future;

      final step = signIn.submitCode(telegram.code);

      expect(await soFar(step), isNull);
      held.complete();
      expect(await step, isA<SignInDone>());
    });

    test('carries a change that came while closing', () async {
      final signIn = await atCode();
      final held = Completer<void>();
      telegram.holds['close'] = held.future;
      final step = signIn.submitCode(telegram.code);
      await pump();

      telegram.clients.single.changeLogin({'key': 'fake-moved'});
      held.complete();

      expect((await step as SignInDone).login!.auth, {'key': 'fake-moved'});
    });

    test('a close that fails once is asked again', () async {
      final signIn = await atCode();
      telegram.failures['close'] = [StateError('busy')];

      expect(await signIn.submitCode(telegram.code), isA<SignInDone>());
      expect(telegram.clients.single.closed, isTrue);
    });

    test('is not told when the client does not close', () async {
      final signIn = await atCode();
      telegram.failures['close'] = [StateError('busy'), StateError('busy')];

      final step = await signIn.submitCode(telegram.code);

      expect(failureOf(step).kind, TelegramFailureKind.notKept);
      expect(await signIn.cancel(), isTrue, reason: 'nobody signed it out');
    });

    test('a close that hangs fails after the limit', () async {
      final signIn = await atCode();
      telegram.holds['close'] = Completer<void>().future;
      final step = signIn.submitCode(telegram.code);
      expect(await soFar(step), isNull);

      await rig.time.pass(ConnectionPool.closeLimit);

      expect(failureOf(await step).kind, TelegramFailureKind.notKept);
      expect(telegram.count('close'), 1);
    });

    test('a session still open here gets no second connection', () async {
      final signIn = await atCode();
      telegram.failures['close'] = [StateError('busy'), StateError('busy')];
      await signIn.submitCode(telegram.code);

      final check = rig.accounts.open(
        CloudOpenRequest(
          http: rig.http,
          storedAuth: const {'key': 'fake-session-1'},
        ),
      );
      unwrap(await check.connect(cancel: CancelToken()));

      expect(telegram.duplicated, isFalse);
    });
  });

  group('QR', () {
    test('a new link replaces an expired one, then the scan', () async {
      final steps = <SignInStep>[];
      final ended = rig.accounts
          .signIn()
          .qr()
          .listen(steps.add)
          .asFuture<void>();
      await pump();
      await rig.time.pass(FakeTelegram.qrLife);

      telegram.clients.single.scan();
      await ended;

      expect(steps.whereType<SignInQr>().first.left, FakeTelegram.qrLife);
      final links = steps.whereType<SignInQr>().map((s) => s.link).toList();
      expect(links, ['tg://login?token=fake-1', 'tg://login?token=fake-2']);
      expect(steps.last, isA<SignInDone>());
      expect(telegram.clients.single.closed, isTrue);
    });

    test('a scan may still ask for the password', () async {
      telegram.password = 'fake-password';
      final signIn = rig.accounts.signIn();
      final last = signIn.qr().last;
      await pump();

      telegram.clients.single.scan();

      expect(await last, isA<SignInPassword>());
      expect(await signIn.submitPassword('fake-password'), isA<SignInDone>());
    });

    test('a failure ends the links, which can be asked for again', () async {
      telegram.failures['qr'] = [
        const TelegramFailure(TelegramFailureKind.network),
      ];
      final signIn = rig.accounts.signIn();

      final failed = await signIn.qr().last;

      expect(failureOf(failed).kind, TelegramFailureKind.network);
      expect(await signIn.qr().first, isA<SignInQr>());
    });

    test('asked for twice, is one', () async {
      final signIn = rig.accounts.signIn();

      expect(signIn.qr().first, completes);
      expect(signIn.qr().first, completes);
      await pump();

      expect(telegram.count('qr'), 1);
    });

    test('a number asked for meanwhile does not wait for the scan', () async {
      final signIn = rig.accounts.signIn();
      final links = signIn.qr().listen((_) {});
      await pump();

      final step = await signIn.sendCode(telegram.phone);

      expect(failureOf(step).kind, TelegramFailureKind.busy);
      await links.cancel();
    });

    test('nobody listening any more gives the sign-in up', () async {
      final links = rig.accounts.signIn().qr().listen((_) {});
      await pump();

      await links.cancel();
      await pump();

      expect(telegram.count('cancelSignIn'), 1);
      expect(telegram.clients.single.closed, isTrue);
    });

    test('a scan nobody hears of is signed out', () async {
      final links = rig.accounts.signIn().qr().listen((_) {});
      await pump();
      final held = Completer<void>();
      telegram.holds['close'] = held.future;
      telegram.clients.single.scan();
      await pump();

      await links.cancel();
      held.complete();
      await pump();

      expect(telegram.revoked, {'fake-session-1'});
      expect(telegram.duplicated, isFalse);
    });

    test('cancelled, the links end', () async {
      final signIn = rig.accounts.signIn();
      final last = signIn.qr().last;
      await pump();

      await signIn.cancel();

      expect(failureOf(await last).kind, TelegramFailureKind.closed);
      expect(telegram.count('cancelSignIn'), 1);
      expect(telegram.clients.single.closed, isTrue);
    });
  });

  group('cancel', () {
    test('before the first call opens nothing', () async {
      final signIn = rig.accounts.signIn();

      expect(await signIn.cancel(), isFalse);
      final step = await signIn.sendCode(telegram.phone);

      expect(failureOf(step).kind, TelegramFailureKind.closed);
      expect(telegram.clients, isEmpty);
    });

    for (final password in [null, 'fake-password']) {
      final at = password == null ? 'code' : 'password';
      test('at the $at gives up and closes, once', () async {
        telegram.password = password;
        final signIn = await atCode();
        if (password != null) await signIn.submitCode(telegram.code);

        expect(await Future.wait([signIn.cancel(), signIn.cancel()]), [
          false,
          false,
        ]);

        expect(telegram.count('cancelSignIn'), 1);
        expect(telegram.count('logOut'), 0);
        expect(telegram.clients.single.closed, isTrue);
      });
    }

    test('tells when the client may leave a session', () async {
      telegram.cancelLeavesSession = true;
      final signIn = await atCode();

      expect(await signIn.cancel(), isTrue);
    });

    test('tells that a session may be left when giving up fails', () async {
      final signIn = await atCode();
      telegram.failures['cancelSignIn'] = [
        const TelegramFailure(TelegramFailureKind.network),
      ];

      expect(await signIn.cancel(), isTrue);
    });

    test('tells that a session is left when the sign-out fails', () async {
      final signIn = await atCode();
      final held = Completer<void>();
      telegram.holds['submitCode'] = held.future;
      telegram.failures['logOut'] = [
        const TelegramFailure(TelegramFailureKind.network),
      ];
      final step = signIn.submitCode(telegram.code);
      await pump();

      final cancelled = signIn.cancel();
      await pump();
      held.complete();

      expect(await cancelled, isTrue);
      expect(failureOf(await step).kind, TelegramFailureKind.closed);
    });

    test('while connecting sends nothing', () async {
      final held = Completer<void>();
      telegram.holds['open'] = held.future;
      final signIn = rig.accounts.signIn();
      final step = signIn.sendCode(telegram.phone);
      await pump();

      final cancelled = signIn.cancel();
      held.complete();
      await cancelled;

      expect(failureOf(await step).kind, TelegramFailureKind.closed);
      expect(telegram.count('sendCode'), 0);
      expect(telegram.clients.single.closed, isTrue);
    });

    test('a done that comes later is signed out, then closed', () async {
      final signIn = await atCode();
      final held = Completer<void>();
      telegram.holds['submitCode'] = held.future;
      final step = signIn.submitCode(telegram.code);
      await pump();

      final cancelled = signIn.cancel();
      await pump();
      held.complete();
      await cancelled;

      expect(failureOf(await step).kind, TelegramFailureKind.closed);
      expect(telegram.revoked, {'fake-session-1'});
      expect(
        telegram.calls.indexOf('logOut'),
        lessThan(telegram.calls.indexOf('close')),
      );
    });

    test('during the close signs out on a new connection', () async {
      final signIn = await atCode();
      final held = Completer<void>();
      telegram.holds['close'] = held.future;
      final step = signIn.submitCode(telegram.code);
      await pump();

      final cancelled = signIn.cancel();
      held.complete();
      await cancelled;

      expect(failureOf(await step).kind, TelegramFailureKind.closed);
      expect(telegram.revoked, {'fake-session-1'});
      expect(telegram.duplicated, isFalse);
      expect(telegram.afterClose, isEmpty);
      expect(telegram.clients.every((c) => c.closed), isTrue);
    });

    test('during the close tells when the new connection fails', () async {
      final signIn = await atCode();
      final held = Completer<void>();
      telegram.holds['close'] = held.future;
      telegram.failures['open'] = [
        const TelegramFailure(TelegramFailureKind.network),
      ];
      final step = signIn.submitCode(telegram.code);
      await pump();

      final cancelled = signIn.cancel();
      held.complete();

      expect(await cancelled, isTrue);
      expect(failureOf(await step).kind, TelegramFailureKind.closed);
    });
  });

  test(
    'nothing shows a number, a code, a password, a key or a token',
    () async {
      telegram.password = 'fake-password';
      final signIn = rig.accounts.signIn();
      final bot = rig.source.signIn();
      final shown = <Object>[
        signIn,
        bot,
        await signIn.sendCode(telegram.phone),
        await signIn.submitCode('00000'),
        await signIn.submitCode(telegram.code),
      ];
      final done = await signIn.submitPassword('fake-password') as SignInDone;
      shown.addAll([
        done,
        done.login!,
        done.user,
        await bot.submit(token),
        await rig.accounts.signIn().qr().first,
        ...telegram.clients,
      ]);

      for (final secret in [
        telegram.phone,
        telegram.code,
        '00000',
        'fake-password',
        'fake-session',
        'fake-1',
        'FakeFake',
      ]) {
        expect('$shown', isNot(contains(secret)), reason: secret);
      }
    },
  );

  test('the fake refuses the other kind and a wrong step', () async {
    Future<FakeTelegramClient> opened() async {
      final client = telegram.client();
      await client.open(null);
      return client;
    }

    final bot = await opened();
    await bot.signInBot(token);
    await expectLater(bot.sendCode(telegram.phone), throwsStateError);
    final account = await opened();
    await expectLater(account.submitCode(telegram.code), throwsStateError);
    await account.sendCode(telegram.phone);
    await expectLater(account.signInBot(token), throwsStateError);
  });
}
