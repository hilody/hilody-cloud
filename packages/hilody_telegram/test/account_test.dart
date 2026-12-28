// The parts of the account source that need no app: browsing, reading tags and
// what is kept beside the session. The scan is tested with the app's runner.
import 'dart:convert';
import 'dart:math';

import 'package:hilody_source_api/hilody_source_api.dart';
import 'package:hilody_telegram/hilody_telegram.dart';
import 'package:test/test.dart';

import 'support.dart';

const group = (kind: TgChatKind.group, id: 3);
const person = (kind: TgChatKind.user, id: 66);
const self = (kind: TgChatKind.user, id: 1111);

void main() {
  late Rig rig;
  late FakeStoredLogin login;
  late TelegramAccountProvider provider;
  final cancel = CancelToken();

  TelegramAccountProvider open({String generation = 'g1'}) => rig.accounts.open(
    CloudOpenRequest(
      http: rig.http,
      accountUid: 'uid',
      login: login,
      loginGeneration: generation,
    ),
  );

  setUp(() {
    rig = Rig();
    rig.telegram
      ..join(channel, 'Fake channel')
      ..join(person, 'Fake person')
      ..join(group, 'Fake group');
    login = FakeStoredLogin({'key': 'fake-account'});
    provider = open();
  });

  void post(int message, {TgChatId chat = channel, bool music = true}) =>
      rig.telegram.post(
        TgFile(
          chat: chat,
          message: message,
          documentId: message,
          size: 3,
          mimeType: 'audio/mpeg',
          name: 'song$message.mp3',
          music: music,
        ),
        [1, 2, 3],
      );

  TelegramAccountBrowse browse() => rig.accounts.browse(provider, 'uid')!;

  Future<FolderBrowsePage> level(String? folder, [String? token]) async =>
      unwrap(await browse().level(folder, pageToken: token, cancel: cancel));

  /// Every page of [folder], and the song names in order.
  Future<List<String>> songs(String folder) async {
    final names = <String>[];
    String? token;
    do {
      final page = await level(folder, token);
      names.addAll(page.files.map((song) => song.locator.split('/').last));
      token = page.nextPageToken;
    } while (token != null);
    return names;
  }

  Future<Result<SourceStreamResponse, SourceError>> read(
    int message, {
    SourcePriority priority = SourcePriority.playback,
  }) => provider.openRange(
    'c7/$message/song$message.mp3',
    start: 0,
    priority: priority,
    cancel: cancel,
  );

  Future<void> drain(Result<SourceStreamResponse, SourceError> opened) =>
      unwrap(opened).body.drain();

  /// A pass asks where the chat stands, which puts it with the Library's.
  Future<void> scanned(String folder) async {
    final probe = provider.probe(folder, cancel: cancel);
    await rig.time.pass(const Duration(seconds: 1));
    await rig.time.pass(const Duration(seconds: 1));
    unwrap(await probe);
  }

  test('the cover of a listed row asks for no message again', () async {
    post(5);
    post(6);
    await level(null);
    final files = (await level('c7')).files;
    final asked = [rig.telegram.count('file'), rig.telegram.count('files')];
    for (final song in files) {
      unwrap(await provider.fetchCover(song.locator, cancel: cancel));
    }
    expect(files, hasLength(2));
    expect([rig.telegram.count('file'), rig.telegram.count('files')], asked);
  });

  test('lists Saved Messages, channels and groups, no private chat', () async {
    final top = await level(null);
    expect(
      [for (final folder in top.folders) (folder.id, folder.name)],
      [('u1111', Rig.savedName), ('c7', 'Fake channel'), ('g3', 'Fake group')],
    );
    final picker = unwrap(await provider.browseFolders(null, cancel: cancel));
    expect(picker.folders.map((f) => f.id), ['u1111', 'c7', 'g3']);
    final below = unwrap(await provider.browseFolders('c7', cancel: cancel));
    expect(below.folders, isEmpty);
  });

  test('the chats come a page at a time, Saved Messages once', () async {
    rig.telegram.chatPage = 2;
    final first = await level(null);
    final second = await level(null, first.nextPageToken);
    expect(first.folders.map((f) => f.id), ['u1111', 'c7']);
    expect(second.folders.map((f) => f.id), ['g3']);
    expect(second.nextPageToken, isNull);
  });

  test('says what each chat of a page is, before the page', () async {
    const supergroup = (kind: TgChatKind.channel, id: 8);
    rig.telegram.join(
      supergroup,
      'Fake supergroup',
      supergroup: true,
      restriction: 'not here',
    );
    final seen = <String, ({TelegramChatType type, String? restriction})>{};
    final accounts = TelegramSource(
      rig.telegram.client,
      savedFolderName: () => Rig.savedName,
      schedule: rig.time.schedule,
      onChats: (_, chats) => seen.addAll(chats),
    );
    await provider.close();
    provider = accounts.open(
      CloudOpenRequest(
        http: rig.http,
        accountUid: 'uid',
        login: login,
        loginGeneration: 'g1',
      ),
    );

    await accounts.browse(provider, 'uid')!.level(null, cancel: cancel).then((
      page,
    ) {
      expect(seen, {
        'c7': (type: TelegramChatType.channel, restriction: null),
        'g3': (type: TelegramChatType.group, restriction: null),
        'c8': (type: TelegramChatType.supergroup, restriction: 'not here'),
      });
      unwrap(page);
    });
  });

  test('the chats are told with the account they were read for', () async {
    final told = <String>[];
    final accounts = TelegramSource(
      rig.telegram.client,
      savedFolderName: () => Rig.savedName,
      schedule: rig.time.schedule,
      onChats: (uid, _) => told.add(uid),
    );
    rig.telegram.accountKeys.add('fake-other');
    for (final (uid, key) in [
      ('uid', 'fake-account'),
      ('other', 'fake-other'),
      (null, 'fake-account'),
    ]) {
      final opened = accounts.open(
        CloudOpenRequest(
          http: rig.http,
          accountUid: uid,
          login: FakeStoredLogin()..value = {'key': key},
          loginGeneration: 'g1',
        ),
      );
      final browse = accounts.browse(opened, uid ?? '')!;
      unwrap(await browse.level(null, cancel: cancel));
      await opened.close();
    }
    expect(told, ['uid', 'other']);
  });

  test('a chat removed is out of the keyring once saved ends', () async {
    post(1);
    await scanned('c7');
    unwrap(await provider.saved(cancel: cancel));
    expect(jsonEncode(login.value), contains('c7'));

    unwrap(await provider.removeFolder('c7', cancel: cancel));
    // No time passes: saved() itself writes.
    unwrap(await provider.saved(cancel: cancel));

    expect(jsonEncode(login.value), isNot(contains('c7')));
    expect(login.value!['key'], 'fake-account');
  });

  test('a private chat and a topic are never opened', () async {
    post(1, chat: person);
    for (final folder in ['u66', 'c7.3']) {
      final result = await browse().level(folder, cancel: cancel);
      expect(errorOf(result).kind, SourceErrorKind.notFound);
      expect(
        unwrap(await provider.probe(folder, cancel: cancel)).rootEtag,
        'unread',
      );
    }
    expect(rig.telegram.searches, isEmpty);
    expect(rig.telegram.count('marks'), 0);
  });

  test('a locator opens no private chat either', () async {
    post(1, chat: person);
    post(2, chat: self);
    const locator = 'u66/1/song1.mp3';
    for (final result in [
      await provider.openRange(locator, start: 0, cancel: cancel),
      await provider.fetchCover(locator, cancel: cancel),
      await provider.mayKeep(locator, cancel: cancel),
    ]) {
      expect(errorOf(result).kind, SourceErrorKind.notFound);
      expect(errorOf(result).trackGone, isFalse);
    }
    expect(rig.telegram.count('file'), 0);
    // Nor under the key of a chat that shares its row of ids.
    for (final folder in ['u1111', 'g3']) {
      final result = await provider.openRange(
        '$folder/1/song1.mp3',
        start: 0,
        cancel: cancel,
      );
      expect(errorOf(result).kind, SourceErrorKind.notFound);
    }
    // Saved Messages is the one that is read.
    await drain(
      await provider.openRange('u1111/2/song2.mp3', start: 0, cancel: cancel),
    );
  });

  test('Saved Messages shows its songs', () async {
    post(2, chat: self);
    expect(await songs('u1111'), ['song2.mp3']);
  });

  // Music and files are two searches, each with its own depth.
  for (var seed = 0; seed < 20; seed++) {
    test('the two searches are mixed in order, seed $seed', () async {
      final random = Random(seed);
      final posted = <int>[];
      // One search far denser than the other, in runs.
      var music = true;
      var id = 0;
      final count = random.nextInt(600);
      for (var i = 0; i < count; i++) {
        id += 1 + random.nextInt(3);
        if (random.nextInt(40) == 0) music = !music;
        final other = random.nextInt(20) == 0;
        post(id, music: other ? !music : music);
        posted.add(id);
      }
      rig.telegram.shortPages.addAll([
        for (var i = random.nextInt(6); i > 0; i--) 1 + random.nextInt(99),
      ]);
      expect(await songs('c7'), [
        for (final at in posted.reversed) 'song$at.mp3',
      ]);
    });
  }

  test('tags of 100 songs in a row ask for their messages once', () async {
    for (var id = 1; id <= 100; id++) {
      post(id);
    }
    await scanned('c7');
    final reads = [
      for (var id = 1; id <= 100; id++) read(id, priority: SourcePriority.scan),
    ];
    final all = Future.wait(reads);
    // The one request waits for its pace.
    await rig.time.pass(const Duration(seconds: 1));
    for (final opened in await all) {
      await drain(opened);
    }
    expect(rig.telegram.count('filesBefore'), 1);
    expect(rig.telegram.count('file'), 0);
  });

  test('the session and the chats kept beside it stay apart', () async {
    post(1);
    await scanned('c7');
    // The client writes a new home datacenter.
    rig.telegram.clients.last.changeLogin({'key': 'fake-account', 'dc': 4});
    await rig.time.pass(const Duration(seconds: 2));
    expect(login.value, {
      'key': 'fake-account',
      'dc': 4,
      'account': {
        'me': 1111,
        'chats': {'c7': 1007},
      },
    });
    // A connection that reads the keyring again gives the client the hashes,
    // asks no list, and hands it the session without the chats.
    await Rig.close(provider);
    await rig.time.pass(const Duration(seconds: 61));
    provider = open(generation: 'g2');
    final lists = rig.telegram.count('chats');
    await drain(await read(1));
    expect(rig.telegram.count('chats'), lists);
    expect(rig.telegram.clients.last.openedWith!.auth, {
      'key': 'fake-account',
      'dc': 4,
    });
  });

  test('a chat only looked at keeps its hash in memory', () async {
    post(1);
    await level(null);
    await songs('c7');
    await rig.time.pass(const Duration(seconds: 2));
    expect((login.value!['account']! as Map)['chats'], isEmpty);
    await Rig.close(provider);
    await rig.time.pass(const Duration(seconds: 61));
    provider = open();
    final lists = rig.telegram.count('chats');
    await drain(await read(1));
    expect(rig.telegram.count('chats'), lists + 1);
  });

  test('reads at once of an unknown chat wait for the one list', () async {
    post(1);
    post(2);
    await level(null);
    await songs('c7');
    await Rig.close(provider);
    await rig.time.pass(const Duration(seconds: 61));
    provider = open();
    final lists = rig.telegram.count('chats');
    for (final opened in await Future.wait([read(1), read(2)])) {
      await drain(opened);
    }
    expect(rig.telegram.count('chats'), lists + 1);
  });

  test('a forbidden chat opens nothing and tells why', () async {
    rig.telegram.join(channel, 'Fake channel', restriction: 'Fake reason');
    post(1);
    await level(null);
    final result = await browse().level('c7', cancel: cancel);
    expect(errorOf(result).kind, SourceErrorKind.notFound);
    expect(
      unwrap(await provider.restrictionOf('c7', cancel: cancel)),
      'Fake reason',
    );
  });

  test('an account never calls what only a bot does', () async {
    post(1);
    await level(null);
    await songs('c7');
    await scanned('c7');
    await drain(await read(1));
    expect(
      rig.telegram.calls.toSet().difference({
        'open',
        'close',
        'me',
        'chats',
        'marks',
        'files',
        'file',
        'part',
      }),
      isEmpty,
    );
    // Its session is refused what a bot does.
    await expectLater(
      rig.telegram.clients.last.messagesById(channel, [1]),
      throwsStateError,
    );
  });
}
