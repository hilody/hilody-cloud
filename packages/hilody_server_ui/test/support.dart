import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:hilody_server_ui/hilody_server_ui.dart';
import 'package:hilody_source_api/hilody_source_api.dart';
import 'package:hilody_ui/hilody_ui.dart';
import 'package:material_ui/material_ui.dart';

/// One call of [FakeApp.save]; the test completes [result].
class Save {
  Save(this.login, this.dropFolders, this.cancel, this.onCommit);
  final ServerLogin login;
  final Set<String>? dropFolders;
  final CancelToken cancel;
  final VoidCallback onCommit;
  final result = Completer<ServerSaved>();
}

class FakeApp implements ServerAccountApp {
  final saves = <Save>[];
  final addedUids = <String>[], wentOn = <String>[], opened = <String>[];
  final asNew = <ServerPrefill>[];
  int refused = 0;

  @override
  Future<ServerSaved> save(
    ServerLogin login, {
    Set<String>? dropFolders,
    required CancelToken cancel,
    required VoidCallback onCommit,
  }) {
    final call = Save(login, dropFolders, cancel, onCommit);
    saves.add(call);
    return call.result.future;
  }

  @override
  Future<void> added(String uid) async => addedUids.add(uid);
  @override
  void goOn(String uid) => wentOn.add(uid);
  @override
  void openExisting(String uid) => opened.add(uid);
  @override
  void addAsNew(ServerPrefill prefill) => asNew.add(prefill);
  @override
  void savedLoginRefused() => refused++;
}

const saved = (address: 'http://nas.local', username: 'lan', name: 'Nhà');

const _formKey = ValueKey('form');

/// Opens the form on a route above an empty home, so that Back has somewhere
/// to go.
Future<void> open(
  WidgetTester tester,
  FakeApp app, {
  ServerKind kind = ServerKind.subsonic,
  ServerAccount? account,
  ServerPrefill? prefill,
  Size size = const Size(412, 915),
  double text = 1,
  ValueNotifier<Locale>? locale,
}) async {
  tester.view
    ..physicalSize = size
    ..devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  final language = locale ?? ValueNotifier(const Locale('vi'));
  final navigator = GlobalKey<NavigatorState>();
  await tester.pumpWidget(
    ValueListenableBuilder(
      valueListenable: language,
      builder: (context, value, _) => MaterialApp(
        navigatorKey: navigator,
        theme: buildHilodyTheme(
          brightness: Brightness.light,
          fontFamily: 'Nunito',
        ),
        locale: value,
        supportedLocales: const [Locale('vi'), Locale('en')],
        localizationsDelegates: GlobalMaterialLocalizations.delegates,
        builder: (context, child) => MediaQuery(
          data: MediaQuery.of(context)
              .copyWith(textScaler: TextScaler.linear(text)),
          child: child!,
        ),
        home: const Scaffold(body: Text('home')),
      ),
    ),
  );
  unawaited(
    navigator.currentState!.push(
      MaterialPageRoute<void>(
        builder: (_) => ServerAccountForm(
          key: _formKey,
          kind: kind,
          app: app,
          account: account,
          prefill: prefill,
          frame: (children) => Scaffold(
            body: SingleChildScrollView(child: Column(children: children)),
          ),
        ),
      ),
    ),
  );
  await settle(tester);
}

/// A spinner never settles: pump a while instead.
Future<void> settle(WidgetTester tester) async {
  for (var i = 0; i < 8; i++) {
    await tester.pump(const Duration(milliseconds: 100));
  }
}

enum Field { address, user, password, name }

Finder _input(Field field) => find.descendant(
  of: find.byType(KTextFieldRow).at(field.index),
  matching: find.byType(EditableText),
);

String valueOf(WidgetTester tester, Field field) =>
    tester.widget<EditableText>(_input(field)).controller.text;

Future<void> type(WidgetTester tester, Field field, String text) async {
  await tester.enterText(_input(field), text);
  await tester.pump();
}

/// Types an address, a user and a password.
Future<void> fill(
  WidgetTester tester, {
  String address = 'nas.local',
  String user = 'lan',
  String password = 'secret',
}) async {
  await type(tester, Field.address, address);
  await type(tester, Field.user, user);
  await type(tester, Field.password, password);
}

Future<void> press(WidgetTester tester, Finder target) async {
  await tester.ensureVisible(target);
  await tester.pump();
  await tester.tap(target);
  await settle(tester);
}

/// The button that checks and saves.
Future<void> submit(WidgetTester tester) =>
    press(tester, find.byType(FilledButton));

/// Removes everything and lets the snack bar timers run out.
Future<void> finish(WidgetTester tester) async {
  await tester.pumpWidget(const SizedBox());
  await tester.pump(const Duration(minutes: 1));
}
