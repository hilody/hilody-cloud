import 'package:flutter_test/flutter_test.dart';
import 'package:hilody_server_ui/hilody_server_ui.dart';
import 'package:hilody_source_api/hilody_source_api.dart';
import 'package:hilody_ui/hilody_ui.dart';
import 'package:logging/logging.dart';
import 'package:material_ui/material_ui.dart';

import 'support.dart';

const _reenter = 'Nhập lại mật khẩu khi đổi địa chỉ server';
const _checking = 'Đang kiểm tra…';

VoidCallback? _cancelButton(WidgetTester tester) =>
    tester.widget<TextButton>(find.widgetWithText(TextButton, 'Huỷ')).onPressed;

void main() {
  testWidgets('a saved password is not sent to another server', (tester) async {
    final app = FakeApp();
    await open(tester, app, account: saved);
    await type(tester, Field.address, 'other.local');
    await submit(tester);
    expect(app.saves, isEmpty);
    expect(find.text(_reenter), findsOneWidget);
    await finish(tester);
  });

  testWidgets('a filled in password stays with its server', (tester) async {
    const prefill = (
      address: 'http://nas.local/a',
      username: 'lan',
      password: 'secret',
    );
    for (final address in [
      'https://nas.local/a',
      'http://other.local/a',
      'http://nas.local:8080/a',
    ]) {
      final app = FakeApp();
      await open(tester, app, prefill: prefill);
      await type(tester, Field.address, address);
      expect(valueOf(tester, Field.password), '', reason: address);
      await submit(tester);
      // Typed again by hand, it is still the password of the other server.
      await type(tester, Field.address, prefill.address);
      expect(valueOf(tester, Field.password), '', reason: 'not filled again');
      await type(tester, Field.password, 'secret');
      await type(tester, Field.address, address);
      expect(valueOf(tester, Field.password), '', reason: address);
      await submit(tester);
      expect(app.saves, isEmpty, reason: address);
      expect(find.text(_reenter), findsOneWidget);
      await finish(tester);
    }

    final app = FakeApp();
    await open(tester, app, prefill: prefill);
    await type(tester, Field.address, 'http://nas.local/b');
    expect(valueOf(tester, Field.password), 'secret');
    await submit(tester);
    expect(app.saves.single.login.password, 'secret');
    await finish(tester);
  });

  testWidgets('a cancelled check says nothing and ignores a late answer', (
    tester,
  ) async {
    final app = FakeApp();
    await open(tester, app);
    await fill(tester);
    await submit(tester);
    expect(find.text(_checking), findsOneWidget);
    await press(tester, find.widgetWithText(TextButton, 'Huỷ'));
    expect(app.saves.single.cancel.isCancelled, true);
    app.saves.single.result.complete(ServerAdded('u1'));
    await settle(tester);
    expect(find.text(_checking), findsNothing);
    expect(
      tester.widget<FilledButton>(find.byType(FilledButton)).onPressed,
      isNotNull,
    );
    expect(find.byType(SnackBar), findsNothing);
    expect(find.byType(FormNotice), findsNothing);
    expect(app.addedUids, isEmpty);
    expect(app.wentOn, isEmpty);
    await finish(tester);
  });

  testWidgets('a save that is being written cannot be left', (tester) async {
    final app = FakeApp();
    await open(tester, app);
    await fill(tester);
    await submit(tester);
    expect(_cancelButton(tester), isNotNull);
    app.saves.single.onCommit();
    await tester.pump();
    expect(_cancelButton(tester), isNull);
    await tester.binding.handlePopRoute();
    await settle(tester);
    expect(find.byType(ServerAccountForm), findsOneWidget);
    expect(app.saves.single.cancel.isCancelled, false);
    await finish(tester);
  });

  testWidgets('each kind of error has its own words', (tester) async {
    for (final kind in ServerKind.values) {
      final dav = kind == ServerKind.webDav;
      final protocol = dav
          ? 'Đây không phải thư mục WebDAV'
          : 'Đây không phải server Subsonic';
      const unreachable = 'Không kết nối được nas.local';
      for (final (error, words) in <(SourceErrorKind, String?)>[
        (SourceErrorKind.authFailed, 'Sai tên đăng nhập hoặc mật khẩu'),
        (SourceErrorKind.authUnsupported, 'Server chỉ nhận đăng nhập Digest'),
        (SourceErrorKind.notThisProtocol, protocol),
        (SourceErrorKind.protocol, protocol),
        (SourceErrorKind.notFound, protocol),
        (SourceErrorKind.rateLimited, 'Server bận, thử lại sau'),
        (SourceErrorKind.unreachable, unreachable),
        (SourceErrorKind.timeout, unreachable),
        (SourceErrorKind.offline, unreachable),
        (SourceErrorKind.cancelled, null),
      ]) {
        final app = FakeApp();
        await open(tester, app, kind: kind);
        await fill(tester);
        await submit(tester);
        app.saves.single.result.completeError(SourceError(error));
        await settle(tester);
        final reason = '${kind.shortName} ${error.name}';
        expect(find.text(_checking), findsNothing, reason: reason);
        if (words != null) {
          expect(find.text(words), findsOneWidget, reason: reason);
        }
        expect(
          find.byType(KInlineNotice),
          words == null || error == SourceErrorKind.authFailed
              ? findsNothing
              : findsOneWidget,
          reason: reason,
        );
        await finish(tester);
      }
    }
  });

  testWidgets('only a refused saved login is reported', (tester) async {
    Future<int> refused({
      Field field = Field.name,
      String text = 'Phòng khách',
      SourceErrorKind error = SourceErrorKind.authFailed,
      ServerAccount? account = saved,
    }) async {
      final app = FakeApp();
      await open(tester, app, account: account);
      if (account == null) await fill(tester);
      await type(tester, field, text);
      await submit(tester);
      app.saves.single.result.completeError(SourceError(error));
      await settle(tester);
      await finish(tester);
      return app.refused;
    }

    expect(await refused(), 1);
    expect(await refused(field: Field.password, text: 'new'), 0);
    expect(await refused(field: Field.address, text: 'nas.local/b'), 0);
    expect(await refused(field: Field.user, text: 'mai'), 0);
    expect(await refused(error: SourceErrorKind.timeout), 0);
    expect(await refused(account: null), 0);
  });

  testWidgets('an unknown error is logged without what was typed', (
    tester,
  ) async {
    final records = <LogRecord>[];
    final sub = Logger.root.onRecord.listen(records.add);
    addTearDown(sub.cancel);
    final app = FakeApp();
    await open(tester, app);
    await fill(tester, user: 'lan-user', password: 'hunter2');
    await type(tester, Field.name, 'Phòng khách');
    await submit(tester);
    app.saves.single.result.completeError(
      StateError('nas.local lan-user hunter2 Phòng khách'),
    );
    await settle(tester);
    expect(find.text('Không thực hiện được thao tác'), findsOneWidget);
    final record = records.singleWhere(
      (r) => r.loggerName == 'cloud.account_form',
    );
    expect(record.message, 'cloud account add failed: StateError');
    expect(record.error, isNull);
    expect(record.stackTrace, isNull);
    await finish(tester);
  });

  testWidgets('a new language keeps what was typed', (tester) async {
    final locale = ValueNotifier(const Locale('vi'));
    await open(tester, FakeApp(), locale: locale);
    await fill(tester);
    expect(find.text('Kiểm tra và thêm'), findsOneWidget);
    locale.value = const Locale('en');
    await settle(tester);
    expect(find.text('Check and add'), findsOneWidget);
    expect(find.text('Server address'), findsOneWidget);
    expect(valueOf(tester, Field.address), 'nas.local');
    expect(valueOf(tester, Field.user), 'lan');
    expect(valueOf(tester, Field.password), 'secret');
    await finish(tester);
  });

  testWidgets('large text fits a narrow and a wide window', (tester) async {
    for (final size in [const Size(320, 700), const Size(1280, 800)]) {
      for (final kind in ServerKind.values) {
        for (final account in <ServerAccount?>[null, saved]) {
          final app = FakeApp();
          await open(
            tester,
            app,
            kind: kind,
            account: account,
            size: size,
            text: 2,
          );
          await fill(tester, address: 'music.example.org');
          await submit(tester);
          expect(tester.takeException(), isNull);
          app.saves.single.result.completeError(
            const SourceError(SourceErrorKind.notFound),
          );
          await settle(tester);
          await submit(tester);
          app.saves.last.result.complete(
            ServerOtherRoot((
              address: 'http://music.example.org',
              username: 'lan',
              password: 'secret',
            )),
          );
          await settle(tester);
          expect(tester.takeException(), isNull, reason: '$size $kind');
          await finish(tester);
        }
      }
    }
  });

  testWidgets('removing the page cancels the check', (tester) async {
    final app = FakeApp();
    await open(tester, app);
    await fill(tester);
    await submit(tester);
    await tester.pumpWidget(const SizedBox());
    expect(app.saves.single.cancel.isCancelled, true);
    app.saves.single.result.complete(ServerAdded('u1'));
    await settle(tester);
    expect(tester.takeException(), isNull);
    expect(app.addedUids, isEmpty);
    await finish(tester);
  });

  testWidgets('a filled in password typed again is kept from another server', (
    tester,
  ) async {
    final app = FakeApp();
    await open(
      tester,
      app,
      prefill: (
        address: 'http://nas.local',
        username: 'lan',
        password: 'secret',
      ),
    );
    await type(tester, Field.address, 'http://other.local/a');
    await type(tester, Field.password, 'secret');
    await submit(tester);
    expect(app.saves, isEmpty);
    expect(valueOf(tester, Field.password), '');
    expect(find.text(_reenter), findsOneWidget);
    await finish(tester);
  });

  testWidgets('an account written after the page is gone is not followed', (
    tester,
  ) async {
    final app = FakeApp();
    await open(tester, app);
    await fill(tester);
    await submit(tester);
    app.saves.single.onCommit();
    await tester.pumpWidget(const SizedBox());
    app.saves.single.result.complete(ServerAdded('u1'));
    await settle(tester);
    expect(app.addedUids, isEmpty);
    expect(tester.takeException(), isNull);
    await finish(tester);
  });

  testWidgets('a password typed again goes to the new account', (tester) async {
    final app = FakeApp();
    await open(tester, app, account: saved);
    await type(tester, Field.password, 'first');
    await submit(tester);
    app.saves.single.result.complete(
      ServerOtherRoot((
        address: 'http://nas.local/b',
        username: 'lan',
        password: 'first',
      )),
    );
    await settle(tester);
    await type(tester, Field.password, 'second');
    await press(tester, find.text('Thêm thành tài khoản mới'));
    expect(app.asNew.single, (
      address: 'http://nas.local/b',
      username: 'lan',
      password: 'second',
    ));
    await finish(tester);
  });

  testWidgets('a new account is announced by its source', (tester) async {
    for (final (kind, words) in [
      (ServerKind.subsonic, 'Đã thêm “nas.local”'),
      (
        ServerKind.webDav,
        'Đã thêm “nas.local” · chọn thư mục đưa vào Thư viện',
      ),
    ]) {
      final app = FakeApp();
      await open(tester, app, kind: kind);
      await fill(tester);
      await submit(tester);
      app.saves.single.result.complete(ServerAdded('u1'));
      await settle(tester);
      expect(find.text(words), findsOneWidget);
      expect(app.addedUids, ['u1']);
      expect(app.wentOn, ['u1']);
      await finish(tester);
    }
  });
}
