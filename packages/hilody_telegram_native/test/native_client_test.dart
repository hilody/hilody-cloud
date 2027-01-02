import 'dart:async';
import 'dart:convert';

import 'package:flutter/widgets.dart' show AppLifecycleState;
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:hilody_telegram_native/telegram_client.dart';
import 'package:hilody_telegram_native/hilody_telegram_native.dart';
import 'package:hilody_telegram_native/src/rust/api/client.dart';
import 'package:hilody_telegram_native/src/rust/api/types.dart';

/// The generated client, without the library behind it.
class FakeBridge implements BridgeClient {
  final calls = <Symbol>[];
  final args = <Symbol, Map<Symbol, dynamic>>{};

  /// What each method answers; it must return a future of the right type.
  final answers = <Symbol, Object? Function()>{};
  final sink = StreamController<Uint8List>();

  @override
  Stream<Uint8List> changes() => sink.stream;

  @override
  Future<void> close() async {
    calls.add(#close);
    final answer = answers[#close];
    if (answer != null) await (answer() as Future<void>);
    unawaited(sink.close());
  }

  @override
  dynamic noSuchMethod(Invocation invocation) {
    calls.add(invocation.memberName);
    args[invocation.memberName] = invocation.namedArguments;
    final answer = answers[invocation.memberName];
    if (answer == null) throw StateError('no answer set');
    return answer();
  }
}

const _big = 9223372036854775807;
const _small = -9223372036854775808;
const _text = 'Đường về — “nhạc” 🎵';

const _chatDto = ChatIdDto(kind: ChatKindDto.channel, id: _big);
const TgChatId _chat = (kind: TgChatKind.channel, id: _big);

HandleDto _handle() => HandleDto(
  dc: 4,
  id: _small,
  accessHash: _big,
  fileReference: Uint8List.fromList([1, 2]),
  photo: false,
  sizeType: '',
);

FileDto _fileDto(HandleDto handle, {bool full = true}) => FileDto(
  chat: _chatDto,
  message: 7,
  documentId: _small,
  size: _big,
  mimeType: 'audio/mpeg',
  restricted: full,
  noForwards: full,
  ttlPeriod: full,
  ttlSeconds: full,
  name: full ? _text : null,
  title: full ? '' : null,
  performer: full ? _text : null,
  duration: full ? 61 : null,
  date: full ? 1000 : null,
  music: full,
  voice: full,
  topic: 3,
  handle: handle,
);

Matcher _fails(TelegramFailureKind kind, [int seconds = 0, int code = 0]) =>
    throwsA(
      isA<TelegramFailure>()
          .having((f) => f.kind, 'kind', kind)
          .having((f) => f.seconds, 'seconds', seconds)
          .having((f) => f.code, 'code', code),
    );

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  late FakeBridge bridge;
  late NativeTelegramClient client;

  setUp(() {
    bridge = FakeBridge();
    client = NativeTelegramClient.over(() async => bridge);
  });

  test('each enum has the same names on both sides', () {
    Set<String> names(List<Enum> values) => {for (final v in values) v.name};
    for (final (dto, own) in <(List<Enum>, List<Enum>)>[
      (FailureKindDto.values, TelegramFailureKind.values),
      (ChatKindDto.values, TgChatKind.values),
      (CodeViaDto.values, CodeVia.values),
      (CodeKindDto.values, CodeKind.values),
      (AdMediaKindDto.values, TgAdMediaKind.values),
      (ReportOutcomeDto.values, TgReportOutcome.values),
      (FilterDto.values, TgFilter.values),
      (ButtonKindDto.values, TgButtonKind.values),
    ]) {
      expect(names(dto), names(own));
    }
  });

  test('each failure of the library keeps its kind, wait and code', () async {
    for (final kind in FailureKindDto.values) {
      bridge.answers[#me] = () =>
          Future<UserDto>.error(FailureDto(kind: kind, seconds: 5, code: -503));
      await expectLater(
        client.me(),
        _fails(TelegramFailureKind.values.byName(kind.name), 5, -503),
      );
    }
  });

  test('a fault of the bindings is network, never one of a chat', () async {
    for (final Object fault in [
      PanicException('boom'),
      StateError('bad'),
      TypeError(),
      ArgumentError('bad'),
    ]) {
      bridge.answers[#me] = () => Future<UserDto>.error(fault);
      await expectLater(client.me(), _fails(TelegramFailureKind.network));
    }
    // A step with nothing set, and a throw before any future.
    bridge.answers[#resendCode] = () => Future.value(const SignInStepDto());
    await expectLater(client.resendCode(), _fails(TelegramFailureKind.network));
    bridge.answers[#me] = () => throw StateError('sync');
    await expectLater(client.me(), _fails(TelegramFailureKind.network));
    bridge.answers[#remember] = () => throw PanicException('boom');
    expect(
      () => client.remember({_chat: 1}),
      _fails(TelegramFailureKind.network),
    );
  });

  test('a library that does not load is network, and tried again', () async {
    var tries = 0;
    final failing = NativeTelegramClient.over(() {
      if (tries++ == 0) throw ArgumentError('cannot open the library');
      return Future.value(bridge);
    });
    bridge.answers[#logOut] = () => Future<void>.value();

    await expectLater(failing.logOut(), _fails(TelegramFailureKind.network));
    await failing.logOut();

    expect(tries, 2);
    expect(bridge.calls, [#logOut]);
  });

  test('a file keeps every field, and empty ones stay empty', () async {
    bridge.answers[#file] = () => Future<FileDto?>.value(_fileDto(_handle()));
    final file = (await client.file(_chat, 7))!;

    expect(bridge.args[#file], {#chat: _chatDto, #message: 7});
    expect(file.chat, _chat);
    expect(
      [file.message, file.documentId, file.size, file.topic],
      [7, _small, _big, 3],
    );
    expect([file.name, file.title, file.performer], [_text, '', _text]);
    expect(file.mimeType, 'audio/mpeg');
    expect(file.duration, const Duration(seconds: 61));
    expect(file.date, DateTime.utc(1970, 1, 1, 0, 16, 40));
    expect([
      file.restricted,
      file.noForwards,
      file.ttlPeriod,
      file.ttlSeconds,
      file.music,
      file.voice,
    ], everyElement(isTrue));

    bridge.answers[#file] = () =>
        Future<FileDto?>.value(_fileDto(_handle(), full: false));
    final bare = (await client.file(_chat, 7))!;
    expect([
      bare.name,
      bare.title,
      bare.performer,
      bare.duration,
      bare.date,
    ], everyElement(isNull));

    bridge.answers[#file] = () => Future<FileDto?>.value();
    expect(await client.file(_chat, 7), isNull);
  });

  test('bytes are read by the handle of the file, uncopied', () async {
    final handle = _handle();
    final bytes = Uint8List.fromList([9]);
    bridge.answers[#filesBefore] = () => Future.value([_fileDto(handle)]);
    bridge.answers[#readPart] = () => Future.value(bytes);
    bridge.answers[#thumbnail] = () => Future<Uint8List?>.value();
    final file = (await client.filesBefore(_chat, 7)).single;

    expect(await client.part(file, 1024, 2048), same(bytes));
    expect(bridge.args[#readPart]![#handle], same(handle));
    expect(bridge.args[#readPart]![#offset], 1024);
    expect(bridge.args[#readPart]![#limit], 2048);
    expect(await client.thumbnail(file), isNull);
    expect(bridge.args[#thumbnail]![#handle], same(handle));

    // The next connection of the account reads it too.
    await client.close();
    bridge = FakeBridge();
    client = NativeTelegramClient.over(() async => bridge);
    bridge.answers[#readPart] = () => Future.value(bytes);
    expect(await client.part(file, 0, 1024), same(bytes));
    expect(bridge.args[#readPart]![#handle], same(handle));

    const foreign = TgFile(
      chat: _chat,
      message: 7,
      documentId: 1,
      size: 1,
      mimeType: '',
    );
    await expectLater(
      client.part(foreign, 0, 1024),
      _fails(TelegramFailureKind.fileReferenceExpired),
    );
  });

  test('the media of a sponsored post can be read, and its links', () async {
    final photo = _handle();
    final video = _handle();
    const message = '🎵 nghe ở đây';
    bridge.answers[#sponsored] = () => Future.value(
      SponsoredPageDto(
        ads: [
          SponsoredDto(
            randomId: Uint8List.fromList([3]),
            url: 'https://example.com',
            title: _text,
            message: message,
            buttonText: 'Mở',
            links: const [
              TextLinkDto(offset: 3, length: 4, url: 'https://example.com'),
            ],
            photo: _fileDto(photo),
            media: AdMediaDto(
              kind: AdMediaKindDto.silentVideo,
              file: _fileDto(video),
            ),
            color: 9,
            accent: 0x111111,
            accentDark: 0x222222,
            recommended: true,
            canReport: true,
          ),
        ],
        postsBetween: 2,
      ),
    );
    bridge.answers[#thumbnail] = () => Future<Uint8List?>.value();
    final page = await client.sponsored(_chat);
    final ad = page.ads.single;

    expect([page.postsBetween, page.firstAfterPosts], [2, null]);
    expect([ad.color, ad.accent, ad.accentDark], [9, 0x111111, 0x222222]);
    // The offsets count UTF-16 units, as Dart does: the emoji takes two.
    final link = ad.links.single;
    expect(
      ad.message.substring(link.offset, link.offset + link.length),
      'nghe',
    );
    expect(ad.media!.kind, TgAdMediaKind.silentVideo);
    await client.thumbnail(ad.photo!);
    expect(bridge.args[#thumbnail]![#handle], same(photo));
    await client.thumbnail(ad.media!.file);
    expect(bridge.args[#thumbnail]![#handle], same(video));

    bridge.answers[#sponsoredClicked] = () => Future<void>.value();
    await client.sponsoredClicked(ad, fullscreen: true);
    expect(bridge.args[#sponsoredClicked], {
      #randomId: ad.randomId,
      #media: false,
      #fullscreen: true,
    });
  });

  test('each step of a sign-in', () async {
    var next = const SignInStepDto(
      code: CodeStepDto(
        via: CodeViaDto.email,
        kind: CodeKindDto.word,
        wait: 30,
        canResend: true,
        target: 'a*@b.c',
      ),
    );
    bridge.answers[#sendCode] = () => Future.value(next);
    final code = await client.sendCode('1') as SignInCode;
    expect(
      [code.via, code.kind, code.length, code.wait, code.canResend],
      [CodeVia.email, CodeKind.word, null, 30, true],
    );
    expect(code.target, 'a*@b.c');

    next = const SignInStepDto(password: PasswordStepDto(hint: _text));
    expect((await client.sendCode('1') as SignInPassword).hint, _text);

    next = const SignInStepDto(
      done: UserDto(id: _big, name: _text),
    );
    final done = await client.sendCode('1') as SignInDone;
    expect(
      [done.user.id, done.user.name, done.user.username, done.login],
      [_big, _text, null, null],
    );
  });

  test('a search by text crosses both ways, its files readable', () async {
    bridge.answers[#files] = () => Future.value(
      FilterPageDto(
        ids: Int32List(0),
        files: const [],
        count: 0,
        inexact: false,
        empty: false,
      ),
    );
    await client.files(_chat, TgFilter.music);
    expect(bridge.args[#files]![#query], '');
    await client.files(_chat, TgFilter.music, query: _text);
    expect(bridge.args[#files]![#query], _text);

    bridge.answers[#searchAll] = () => Future.value(
      SearchPageDto(
        files: [_fileDto(_handle())],
        chats: const [
          ChatDto(
            id: ChatIdDto(kind: ChatKindDto.user, id: 5),
            title: _text,
            forum: false,
            accessHash: _small,
            supergroup: false,
            bot: true,
          ),
        ],
        oldest: 1000,
        next: 'more',
      ),
    );
    final page = await client.searchAll(
      _text,
      TgFilter.document,
      token: 'before',
      limit: 7,
    );
    expect(bridge.args[#searchAll], {
      #query: _text,
      #filter: FilterDto.document,
      #token: 'before',
      #limit: 7,
    });
    expect(page.chats.single.id, (kind: TgChatKind.user, id: 5));
    expect(page.chats.single.bot, isTrue);
    expect(page.next, 'more');
    expect(page.oldest, DateTime.utc(1970, 1, 1, 0, 16, 40));
    bridge.answers[#readPart] = () => Future.value(Uint8List(1));
    expect(await client.part(page.files.single, 0, 1), [0]);
  });

  test('chats, marks and a report cross both ways', () async {
    bridge.answers[#chats] = () => Future.value(
      const ChatPageDto(
        chats: [
          ChatDto(
            id: _chatDto,
            title: _text,
            forum: true,
            accessHash: _small,
            supergroup: true,
            bot: false,
          ),
        ],
        next: 'token',
      ),
    );
    final page = await client.chats(token: 'before');
    expect(bridge.args[#chats], {#token: 'before'});
    final chat = page.chats.single;
    expect([chat.id, chat.title, chat.accessHash], [_chat, _text, _small]);
    expect(
      [chat.forum, chat.supergroup, chat.bot, chat.restriction],
      [true, true, false, null],
    );
    expect(page.next, 'token');

    bridge.answers[#marks] = () => Future.value([(_chatDto, 5)]);
    expect(await client.marks([_chat]), {_chat: 5});
    expect(bridge.args[#marks]![#chats], [_chatDto]);

    var step = const ReportStepDto(title: 't', options: []);
    bridge.answers[#reportSponsored] = () => Future.value(step);
    const ad = TgSponsored(
      randomId: [1],
      url: '',
      title: '',
      message: '',
      buttonText: '',
    );
    expect(await client.reportSponsored(ad, []), isA<TgReportChoose>());
    step = const ReportStepDto(
      done: ReportOutcomeDto.adsHidden,
      title: '',
      options: [],
    );
    final done = await client.reportSponsored(ad, [2]) as TgReportDone;
    expect(done.outcome, TgReportOutcome.adsHidden);
  });

  test('each call about a bot crosses both ways', () async {
    const kept = BotDto(
      id: _big,
      accessHash: -_big,
      name: _text,
      username: 'x_bot',
    );
    bridge.answers[#findBot] = () => Future.value(kept);
    final bot = await client.findBot('x_bot');
    expect(
      (bot.id, bot.accessHash, bot.name, bot.username),
      (_big, -_big, _text, 'x_bot'),
    );
    expect(bot.toString(), isNot(contains('$_big')));
    bridge.answers[#openBot] = () => Future.value(kept);
    expect((await client.openBot(_big, -_big)).accessHash, -_big);
    expect(bridge.args[#openBot], {#id: _big, #accessHash: -_big});

    final handle = _handle();
    final dto = BotMessageDto(
      id: 7,
      fromBot: true,
      text: _text,
      date: 1000,
      editDate: 2000,
      file: _fileDto(handle),
      buttons: [
        [
          ButtonDto(
            text: _text,
            kind: ButtonKindDto.callback,
            data: Uint8List.fromList([9]),
          ),
          const ButtonDto(text: 'open', kind: ButtonKindDto.webApp),
        ],
      ],
    );
    bridge.answers[#botMessages] = () => Future.value(([dto], true));
    final read = await client.botMessages(bot, after: 7);
    expect(read.cut, isTrue);
    final message = read.messages.single;
    expect(bridge.args[#botMessages], {#bot: _big, #after: 7});
    expect((message.id, message.fromBot, message.text), (7, true, _text));
    expect(message.date.millisecondsSinceEpoch, 1000000);
    expect(message.editDate!.millisecondsSinceEpoch, 2000000);
    final row = message.buttons.single;
    expect(
      [for (final b in row) (b.text, b.kind)],
      [(_text, TgButtonKind.callback), ('open', TgButtonKind.webApp)],
    );
    expect(row.first.data, [9]);
    expect(row.last.data, isNull);
    expect(message.toString(), isNot(contains(_text)));
    expect(bot.toString(), isNot(contains(_text)));

    // Its file can be read.
    bridge.answers[#readPart] = () => Future.value(Uint8List(1));
    await client.part(message.file!, 0, 1024);
    expect(bridge.args[#readPart]![#handle], same(handle));

    bridge.answers[#botMessage] = () => Future<BotMessageDto?>.value();
    expect(await client.botMessage(bot, 8), isNull);
    expect(bridge.args[#botMessage], {#bot: _big, #id: 8});

    bridge.answers[#askInline] = () => Future<InlinePageDto?>.value(
      const InlinePageDto(
        results: [
          InlineResultDto(
            id: '1',
            title: 't',
            description: 'd',
            text: 's',
            photo: 'p',
          ),
        ],
        next: '20',
      ),
    );
    final page = (await client.askInline(bot, 'q', offset: 'o'))!;
    expect(bridge.args[#askInline], {#bot: _big, #text: 'q', #offset: 'o'});
    final found = page.results.single;
    expect(
      (found.id, found.title, found.description, found.text, found.photo),
      ('1', 't', 'd', 's', 'p'),
    );
    expect(page.next, '20');
    bridge.answers[#askInline] = () => Future<InlinePageDto?>.value();
    expect(await client.askInline(bot, 'q'), isNull);

    bridge.answers[#sendText] = () =>
        Future.value(const SentDto(message: 41, date: 1000));
    final sent = await client.sendText(bot, _text);
    expect((sent.message, sent.date.millisecondsSinceEpoch), (41, 1000000));
    expect(bridge.args[#sendText], {#bot: _big, #text: _text});

    bridge.answers[#press] = () => Future<String?>.value('Wait');
    expect(await client.press(bot, 7, [9]), 'Wait');
    expect(bridge.args[#press], {
      #bot: _big,
      #message: 7,
      #data: [9],
    });
  });

  test('hashes remembered before the library loads reach it', () async {
    bridge.answers[#remember] = () => null;
    bridge.answers[#logOut] = () => Future<void>.value();

    client.remember({_chat: _small});
    expect(bridge.calls, isEmpty);
    await client.logOut();

    expect(bridge.args[#remember]![#hashes], [(_chatDto, _small)]);
    expect(bridge.calls, [#remember, #logOut]);
  });

  test('a sign-in never started has nothing to give up', () async {
    expect(await client.cancelSignIn(), isFalse);
    expect(bridge.calls, isEmpty);

    bridge.answers[#logOut] = () => Future<void>.value();
    bridge.answers[#cancelSignIn] = () => Future.value(true);
    await client.logOut();
    expect(await client.cancelSignIn(), isTrue);
  });

  group('the session', () {
    Uint8List stored(int n) => utf8.encode(jsonEncode({'n': n, 'id': _big}));

    test('goes to the bridge and back', () async {
      bridge.answers[#open] = () => Future<void>.value();
      await client.open(const TelegramLogin({'id': _big}));
      expect(utf8.decode(bridge.args[#open]![#login]), '{"id":$_big}');
      await client.open(null);
      expect(bridge.args[#open]![#login], isNull);

      bridge.sink.add(stored(1));
      final login = await client.loginChanges.first;
      expect(login.auth, {'n': 1, 'id': _big});
    });

    test('every change is delivered before close completes', () async {
      final got = <Object?>[];
      bridge.answers[#logOut] = () => Future<void>.value();
      await client.logOut();
      // The last changes are still on their way when the close is asked.
      Future<void> send() async {
        for (var n = 0; n < 3; n++) {
          bridge.sink.add(stored(n));
        }
      }

      bridge.answers[#close] = send;
      client.loginChanges.listen((login) => got.add(login.auth['n']));

      await client.close();

      expect(got, [0, 1, 2]);
    });

    test('is kept for a listener that comes late', () async {
      bridge.answers[#logOut] = () => Future<void>.value();
      await client.logOut();
      bridge.sink.add(stored(4));
      await client.close();

      expect(
        await client.loginChanges.map((login) => login.auth['n']).toList(),
        [4],
      );
    });
  });

  group('close', () {
    test('may be called twice, and nothing runs after it', () async {
      bridge.answers[#logOut] = () => Future<void>.value();
      await client.logOut();

      await Future.wait([client.close(), client.close()]);
      await client.close();
      client.remember({_chat: 1});

      await expectLater(client.me(), _fails(TelegramFailureKind.closed));
      await expectLater(
        client.cancelSignIn(),
        _fails(TelegramFailureKind.closed),
      );
      await expectLater(client.qr().first, _fails(TelegramFailureKind.closed));
      expect(bridge.calls, [#logOut, #close]);
    });

    test('of a client never used loads nothing', () async {
      var loads = 0;
      final unused = NativeTelegramClient.over(() async {
        loads++;
        return bridge;
      });

      await unused.close();

      await expectLater(unused.me(), _fails(TelegramFailureKind.closed));
      expect(loads, 0);
    });

    test('while the library loads stops the waiting call', () async {
      final loading = Completer<BridgeClient>();
      final slow = NativeTelegramClient.over(() => loading.future);
      final call = expectLater(slow.me(), _fails(TelegramFailureKind.closed));
      final closed = slow.close();

      loading.complete(bridge);

      await call;
      await closed;
      expect(bridge.calls, [#close]);
    });

    test('that fails is asked again', () async {
      bridge.answers[#logOut] = () => Future<void>.value();
      await client.logOut();
      bridge.answers[#close] = () => Future<void>.error(PanicException('boom'));

      await expectLater(client.close(), _fails(TelegramFailureKind.network));
      bridge.answers.remove(#close);
      await client.close();

      expect(bridge.calls, [#logOut, #close, #close]);
    });
  });

  group('qr', () {
    SignInStepDto link(String token) => SignInStepDto(qrLink: token);

    test('tells how long a link still lives', () async {
      bridge.answers[#qrNext] = () =>
          Future.value(const SignInStepDto(qrLink: 'a', qrLeft: 25));

      final step = await client.qr().first as SignInQr;

      expect(step.left, const Duration(seconds: 25));
    });

    void app(List<AppLifecycleState> states) {
      for (final state in states) {
        TestWidgetsFlutterBinding.instance.handleAppLifecycleStateChanged(
          state,
        );
      }
    }

    const away = [AppLifecycleState.inactive, AppLifecycleState.hidden];
    const back = [AppLifecycleState.inactive, AppLifecycleState.resumed];

    test('asks for no link while the app is out of sight', () async {
      addTearDown(() => app(back));
      var asked = 0;
      // The app goes out of sight while each link is waited for.
      bridge.answers[#qrNext] = () {
        if (++asked > 3) {
          return Future.value(
            const SignInStepDto(done: UserDto(id: 1, name: 'n')),
          );
        }
        app(away);
        return Future.value(link('a'));
      };
      final links = client.qr().listen(null);
      await pumpEventQueue();
      expect(asked, 1);

      app(back);
      await pumpEventQueue();
      expect(asked, 2);
      await links.cancel();
    });

    test(
      'asks for none while the app has no window, and again after',
      () async {
        addTearDown(() => app([AppLifecycleState.resumed]));
        var asked = 0;
        bridge.answers[#qrNext] = () {
          // The window of an app that plays on may be destroyed, and made anew.
          if (++asked > 1) return Completer<SignInStepDto>().future;
          app([...away, AppLifecycleState.paused]);
          return Future.value(link('a'));
        };
        final links = client.qr().listen(null);
        await pumpEventQueue();
        app([AppLifecycleState.detached]);
        await pumpEventQueue();
        expect(asked, 1);

        app([AppLifecycleState.resumed]);
        await pumpEventQueue();
        expect(asked, 2);
        await links.cancel();
      },
    );

    test('a sign-in begun without a window waits for one', () async {
      addTearDown(() => app([AppLifecycleState.resumed]));
      var asked = 0;
      bridge.answers[#qrNext] = () {
        asked++;
        return Completer<SignInStepDto>().future;
      };
      app([...away, AppLifecycleState.paused, AppLifecycleState.detached]);
      final links = client.qr().listen(null);
      await pumpEventQueue();
      expect(asked, 0);
      await links.cancel();
    });

    test('a sign-in given up out of sight ends the links', () async {
      addTearDown(() => app(back));
      bridge.answers[#cancelSignIn] = () => Future.value(false);
      app(away);
      var ended = false;
      client.qr().listen(null, onDone: () => ended = true);
      await pumpEventQueue();
      expect(ended, isFalse);

      await client.cancelSignIn();
      await pumpEventQueue();
      expect(ended, isTrue);
    });

    test('a client closed out of sight ends the links', () async {
      addTearDown(() => app(back));
      app(away);
      var ended = false;
      client.qr().listen(null, onDone: () => ended = true);
      await pumpEventQueue();

      await client.close();
      await pumpEventQueue();
      expect(ended, isTrue);
    });

    test('asks until the step is no link', () async {
      final answers = [
        link('a'),
        link('b'),
        const SignInStepDto(done: UserDto(id: 1, name: 'n')),
      ];
      bridge.answers[#qrNext] = () => Future.value(answers.removeAt(0));

      final steps = await client.qr().toList();

      expect(steps.take(2).map((s) => (s as SignInQr).link), ['a', 'b']);
      expect(steps.last, isA<SignInDone>());
      expect(answers, isEmpty);
    });

    test('nobody listening stops the asking', () async {
      final held = <Completer<SignInStepDto>>[];
      bridge.answers[#qrNext] = () {
        held.add(Completer());
        return held.last.future;
      };
      final heard = <SignInStep>[];
      final links = client.qr().listen(heard.add);
      await pumpEventQueue();

      // Returns at once, though a call still waits.
      await links.cancel();
      held.single.complete(link('a'));
      await pumpEventQueue();

      expect(heard, isEmpty);
      expect(held, hasLength(1));
    });

    test('may be listened to again after it failed', () async {
      bridge.answers[#qrNext] = () => Future<SignInStepDto>.error(
        const FailureDto(kind: FailureKindDto.network, seconds: 0, code: 0),
      );
      await expectLater(
        client.qr(),
        emitsInOrder([emitsError(isA<TelegramFailure>()), emitsDone]),
      );
      bridge.answers[#qrNext] = () => Future.value(link('c'));

      expect((await client.qr().first as SignInQr).link, 'c');
    });
  });
}
