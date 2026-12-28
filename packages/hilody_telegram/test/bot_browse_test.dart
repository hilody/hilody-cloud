import 'dart:async';

import 'package:hilody_source_api/hilody_source_api.dart';
import 'package:hilody_telegram/hilody_telegram.dart';
import 'package:hilody_telegram/src/bot_read.dart';
import 'package:test/test.dart';

import 'support.dart';

const other = (kind: TgChatKind.channel, id: 8);
const owner = (kind: TgChatKind.user, id: 42);
const stranger = (kind: TgChatKind.user, id: 66);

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

  void song(
    int message, {
    TgChatId chat = channel,
    String? name,
    String mime = 'audio/mpeg',
    bool voice = false,
    bool restricted = false,
    bool ttlSeconds = false,
    int topic = 1,
  }) => rig.telegram.post(
    TgFile(
      chat: chat,
      message: message,
      documentId: message,
      size: 3,
      mimeType: mime,
      name: name ?? 'song$message.mp3',
      voice: voice,
      restricted: restricted,
      ttlSeconds: ttlSeconds,
      topic: topic,
    ),
    [1, 2, 3],
  );

  BotLinks links() => rig.source.links(provider)!;
  TelegramBotBrowse browse() => rig.source.browse(provider, 'uid')!;

  Future<AddChannelOutcome> add(String link) async =>
      unwrap(await links().addChannel(link, cancel: cancel));

  Future<ChannelRefusal> refused(String link) async =>
      (await add(link) as ChannelRefused).reason;

  Future<List<(String, String)>> root() async => [
    for (final folder in unwrap(
      await browse().level(null, cancel: cancel),
    ).folders)
      (folder.id, folder.name),
  ];

  Future<FolderBrowsePage> level(String folder, [String? token]) async =>
      unwrap(await browse().level(folder, pageToken: token, cancel: cancel));

  List<String> names(FolderBrowsePage page) => [
    for (final item in page.files) item.locator.split('/').last,
  ];

  /// What the keyring holds once the writes are due.
  Future<Object?> kept() async {
    await rig.time.pass(const Duration(seconds: 1));
    return rig.login.value!['bot'];
  }

  Future<OwnerLink> openOwnerLink([
    CancelToken? token,
    void Function(List<TgUser>)? onWriters,
  ]) async => unwrap(
    await links().linkOwner(onWriters: onWriters, cancel: token ?? cancel),
  );

  String code(OwnerLink link) => link.url.queryParameters['start']!;

  group('adding a channel', () {
    test('keeps its key and the message of the link, and no name', () async {
      song(5);
      final added = await add('t.me/c/7/5') as ChannelAdded;
      expect((added.folderKey, added.name), ('c7', 'Fake channel'));
      expect(await kept(), {
        'owner': null,
        'chats': {'c7': 5},
      });
      expect('${rig.login.value}', isNot(contains('Fake channel')));
    });

    test('of a username the bot belongs to', () async {
      song(5);
      rig.telegram.usernames['fake_name'] = channel;
      expect(await add('t.me/fake_name/5'), isA<ChannelAdded>());
    });

    test('each refusal has its own reason, and nothing is kept', () async {
      rig.telegram
        ..usernames['fake_public'] = other
        ..basicGroups.add('fake_group')
        ..persons.add('fake_person');
      // The bot could read it, but is not in it.
      song(5, chat: other);
      song(5);
      expect(await refused('t.me/fake_public/5'), ChannelRefusal.notMember);
      expect(await refused('t.me/c/99/5'), ChannelRefusal.notMember);
      expect(await refused('t.me/fake_group/5'), ChannelRefusal.basicGroup);
      expect(await refused('t.me/fake_person/5'), ChannelRefusal.notAChannel);
      expect(await refused('t.me/fake_nobody/5'), ChannelRefusal.noSuchPost);
      expect(await refused('t.me/c/7/4000000'), ChannelRefusal.noSuchPost);
      expect(await refused('t.me/+fakeFake'), ChannelRefusal.inviteLink);
      expect(await refused('fake words'), ChannelRefusal.badLink);
      expect(await kept(), isNull);
    });

    test('a group with topics offers those with songs, that of the link '
        'selected', () async {
      rig.telegram
        ..join(other, 'Fake group', forum: true)
        ..topics[(other, 1)] = 'General'
        ..topics[(other, 3)] = 'Rock'
        ..topics[(other, 4)] = 'Talk';
      // More than one page of the log before the topic of the link.
      for (var id = 1; id <= 150; id++) {
        rig.telegram.say(other, id);
      }
      song(151, chat: other);
      song(152, chat: other, topic: 3);
      song(153, chat: other, topic: 4, name: 'a.pdf', mime: 'application/pdf');

      final found = await add('t.me/c/8/3/152') as ChannelTopics;
      expect(
        [for (final t in found.topics) (t.folderKey, t.name)],
        [('c8.1', 'Fake group – General'), ('c8.3', 'Fake group – Rock')],
      );
      // The group and the topic are told apart: either may hold a dash.
      expect(found.group, 'Fake group');
      expect([for (final t in found.topics) t.topic], ['General', 'Rock']);
      expect(found.selected, 'c8.3');
      expect(rig.telegram.count('changes'), 2);
      expect(await kept(), isNull);

      unwrap(await links().addTopic(found.topics.last, found, cancel: cancel));
      expect(await kept(), {
        'owner': null,
        'chats': {'c8.3': 152},
      });
      expect(names(await level('c8.3')), ['song152.mp3']);
    });

    test('a log that no longer reaches back offers the topics around the '
        'link', () async {
      rig.telegram
        ..join(other, 'Fake group', forum: true)
        ..topics[(other, 3)] = 'Rock'
        ..logTooLong.add(other);
      song(5, chat: other, topic: 3);
      final found = await add('t.me/c/8/5') as ChannelTopics;
      expect([for (final t in found.topics) t.folderKey], ['c8.3']);
      expect(found.selected, 'c8.3');
      // A part of the log was read: no number is better than a wrong one.
      expect(found.topics.single.songs, isNull);
    });

    void forum() => rig.telegram
      ..join(other, 'Fake group', forum: true)
      ..topics[(other, 1)] = 'General'
      ..topics[(other, 3)] = 'Rock';

    test('a topic counts its songs, edited once and removed not at all, the '
        'most first', () async {
      forum();
      for (var id = 1; id <= 4; id++) {
        song(id, chat: other);
      }
      song(5, chat: other, topic: 3);
      for (var id = 6; id <= 150; id++) {
        rig.telegram.say(other, id);
      }
      song(151, chat: other, topic: 3);
      song(152, chat: other, topic: 3);

      // Changed once the first page is read, so on a later page of the log.
      var changed = false;
      final found = unwrap(
        await links().addChannel(
          't.me/c/8/151',
          onRead: (_, _, _) {
            if (changed) return;
            changed = true;
            song(1, chat: other, name: 'edited.mp3');
            song(2, chat: other, name: 'a.pdf', mime: 'application/pdf');
            rig.telegram.delete(other, 3);
          },
          cancel: cancel,
        ),
      ) as ChannelTopics;
      expect(
        [for (final t in found.topics) (t.folderKey, t.songs)],
        [('c8.3', 3), ('c8.1', 2)],
      );
    });

    test('says how far it has read a group, page by page', () async {
      forum();
      song(1, chat: other);
      for (var id = 2; id <= 150; id++) {
        rig.telegram.say(other, id);
      }
      song(151, chat: other, topic: 3);
      final read = <(String, int, int)>[];
      unwrap(
        await links().addChannel(
          't.me/c/8/151',
          onRead: (group, messages, songs) =>
              read.add((group, messages, songs)),
          cancel: cancel,
        ),
      );
      expect(read, [('Fake group', 100, 1), ('Fake group', 151, 2)]);
    });

    test('a failure while reading a group is not one of the link', () async {
      forum();
      song(1, chat: other);
      const down = TelegramFailure(TelegramFailureKind.network);
      for (final method in ['changes', 'topicTitles']) {
        rig.telegram.failures[method] = [down];
        final outcome = await add('t.me/c/8/1') as ChannelUnread;
        expect(
          (outcome.name, outcome.error.kind),
          ('Fake group', SourceErrorKind.unreachable),
        );
      }
      // Before the group is read.
      rig.telegram.failures['chatOf'] = [down];
      final early = await links().addChannel('t.me/c/8/1', cancel: cancel);
      expect(errorOf(early).kind, SourceErrorKind.unreachable);
      // A login that ended is not a group to try again.
      rig.telegram.failures['changes'] = [
        const TelegramFailure(TelegramFailureKind.loginRequired),
      ];
      final out = await links().addChannel('t.me/c/8/1', cancel: cancel);
      expect(errorOf(out).kind, SourceErrorKind.authFailed);
    });
  });

  group('the owner', () {
    test(
      'the username of the bot is told without a link, and asked once',
      () async {
        unwrap(await provider.connect(cancel: cancel));
        for (var i = 0; i < 2; i++) {
          expect(unwrap(await links().username(cancel: cancel)), 'fake_bot');
        }
        expect(rig.telegram.count('me'), 1);
        expect(rig.telegram.count('mark'), 0);
      },
    );

    test('is who sends the code of the link, after the mark', () async {
      // Sent before the link was made: never looked at.
      rig.telegram.start(66, '/start early', 1);
      final link = await openOwnerLink();
      expect((link.url.host, link.url.path), ('t.me', '/fake_bot'));
      expect(rig.telegram.calls.indexOf('mark'), isNonNegative);
      expect(rig.telegram.count('startedBy'), lessThanOrEqualTo(1));

      rig.telegram.start(66, '/start wrong', 2);
      rig.telegram.start(66, 'hello', 3);
      await rig.time.pass(BotLinks.pollEvery);
      rig.telegram.start(42, '/start ${code(link)}', 4);
      // Sent twice, or by someone who saw the link afterwards.
      rig.telegram.start(66, '/start ${code(link)}', 5);
      await rig.time.pass(BotLinks.pollEvery);

      expect(unwrap(await link.owner), 'u42');
      expect(await kept(), {
        'owner': 42,
        'chats': {'u42': 4},
      });
      final asks = rig.telegram.count('startedBy');
      await rig.time.pass(BotLinks.pollEvery * 3);
      expect(rig.telegram.count('startedBy'), asks);
    });

    test('a Start made at once is not before the mark', () async {
      final link = await openOwnerLink();
      rig.telegram.start(42, '/start ${code(link)}', 1);
      await rig.time.pass(BotLinks.pollEvery);
      expect(unwrap(await link.owner), 'u42');
    });

    test('a code is worth nothing once its page is left', () async {
      final left = CancelToken();
      final old = await openOwnerLink(left);
      left.cancel();
      expect(errorOf(await old.owner).kind, SourceErrorKind.cancelled);

      final link = await openOwnerLink();
      expect(code(link), isNot(code(old)));
      expect(code(link), matches(RegExp(r'^[A-Za-z0-9_-]{32}$')));
      rig.telegram.start(66, '/start ${code(old)}', 1);
      await rig.time.pass(BotLinks.pollEvery);
      expect(await kept(), isNull);
      rig.telegram.start(42, '/start ${code(link)}', 2);
      await rig.time.pass(BotLinks.pollEvery);
      expect(unwrap(await link.owner), 'u42');
    });

    test('is not who writes without the code, until accepted', () async {
      rig.telegram.people[66] = const TgUser(
        id: 66,
        name: ' Ann\u202E\n\u2066Lee ',
        username: 'ann',
      );
      rig.telegram.people[67] = TgUser(id: 67, name: 'b' * 200);
      final told = <List<(int, String, String?)>>[];
      List<TgUser> last = [];
      final link = await openOwnerLink(null, (writers) {
        last = writers;
        told.add([for (final w in writers) (w.id, w.name, w.username)]);
      });
      String? named;
      unawaited(link.owner.then((result) => named = unwrap(result)));

      rig.telegram.start(66, '/start', 1);
      await rig.time.pass(BotLinks.pollEvery);
      rig.telegram.start(67, 'hi', 2);
      rig.telegram.start(66, 'hi', 3);
      await rig.time.pass(BotLinks.pollEvery);
      await rig.time.pass(BotLinks.pollEvery);
      expect(told, [
        [(66, 'AnnLee', 'ann')],
        [(66, 'AnnLee', 'ann'), (67, 'b' * 64, null)],
      ]);
      link.accept(const TgUser(id: 68, name: 'never wrote'));
      await pump();
      expect(named, isNull);
      expect(await kept(), isNull);

      link.accept(last.first);
      link.accept(last.last);
      await pump();
      expect(named, 'u66');
      expect(await kept(), {
        'owner': 66,
        'chats': {'u66': 3},
      });
    });

    test('is who sent the code, though another was heard first', () async {
      List<TgUser> heard = [];
      final link = await openOwnerLink(null, (writers) => heard = writers);
      rig.telegram.start(66, '/start', 1);
      await rig.time.pass(BotLinks.pollEvery);
      rig.telegram.start(42, '/start ${code(link)}', 2);
      await rig.time.pass(BotLinks.pollEvery);
      expect(unwrap(await link.owner), 'u42');
      // Too late.
      link.accept(heard.single);
      await rig.time.pass(BotLinks.pollEvery);
      expect((await kept())! as Map, containsPair('owner', 42));
    });

    test('is nobody once the page is left', () async {
      final left = CancelToken();
      List<TgUser> heard = [];
      final link = await openOwnerLink(left, (writers) => heard = writers);
      rig.telegram.start(66, '/start', 1);
      await rig.time.pass(BotLinks.pollEvery);
      left.cancel();
      link.accept(heard.single);
      expect(errorOf(await link.owner).kind, SourceErrorKind.cancelled);
      expect(await kept(), isNull);
    });

    test('is asked for from the new mark past a lost part', () async {
      const box = (kind: TgChatKind.user, id: 0);
      await openOwnerLink();
      await rig.time.pass(BotLinks.pollEvery);
      final first = rig.telegram.askedFrom.last;
      rig.telegram.say(owner, 1);
      rig.telegram.logTooLong.add(box);
      await rig.time.pass(BotLinks.pollEvery);
      rig.telegram.logTooLong.clear();
      await rig.time.pass(BotLinks.pollEvery);
      expect(rig.telegram.askedFrom.last, first + 1);
    });

    test('a rate limit is waited out', () async {
      rig.telegram.failures['startedBy'] = [
        const TelegramFailure(TelegramFailureKind.rateLimited, seconds: 30),
      ];
      final link = await openOwnerLink();
      rig.telegram.start(42, '/start ${code(link)}', 1);
      await rig.time.pass(const Duration(seconds: 29));
      expect(rig.telegram.count('startedBy'), 1);
      await rig.time.pass(const Duration(seconds: 1));
      expect(unwrap(await link.owner), 'u42');
    });

    test('is still waited for when the network was cut meanwhile', () async {
      final link = await openOwnerLink();
      await pump();
      rig.telegram.failures['startedBy'] = [
        const TelegramFailure(TelegramFailureKind.network),
        const TelegramFailure(TelegramFailureKind.timeout),
      ];
      await rig.time.pass(BotLinks.pollEvery);
      await rig.time.pass(BotLinks.pollEvery);
      rig.telegram.start(42, '/start ${code(link)}', 1);
      await rig.time.pass(BotLinks.pollEvery);
      expect(unwrap(await link.owner), 'u42');
    });

    test('a new one takes the place of the last, whose library folder does '
        'not bring them back', () async {
      rig.login.value = {
        'key': 'fake-key',
        'bot': {
          'owner': 66,
          'chats': {'u66': 3},
        },
      };
      final link = await openOwnerLink();
      rig.telegram.start(42, '/start ${code(link)}', 6);
      await rig.time.pass(BotLinks.pollEvery);
      unwrap(await link.owner);
      const now = {
        'owner': 42,
        'chats': {'u42': 6},
      };
      expect(await kept(), now);
      unwrap(
        await (provider as RemoteScanProvider).probe('u66', cancel: cancel),
      );
      expect(await kept(), now);
    });

    test('only the songs of their chat are shown', () async {
      final link = await openOwnerLink();
      song(3, chat: stranger);
      song(4, chat: owner);
      rig.telegram.start(42, '/start ${code(link)}', 6);
      await rig.time.pass(BotLinks.pollEvery);
      unwrap(await link.owner);
      // A stranger's song above the /start moves the top, and is not listed.
      song(9, chat: stranger);

      expect(await root(), [('u42', Rig.ownerName)]);
      expect(names(await level('u42')), ['song4.mp3']);
      expect(
        errorOf(await browse().level('u66', cancel: cancel)).kind,
        SourceErrorKind.notFound,
      );
    });
  });

  group('the first level', () {
    test('names the chats with one ask, once per connection', () async {
      rig.login.value = {
        'key': 'fake-key',
        'bot': {
          'owner': 42,
          'chats': {'u42': 1, 'c8': 1, 'c7': 1, 'c99': 1},
        },
      };
      rig.telegram.join(other, 'another channel');
      // c99 was left: it has no name to show.
      const expected = [
        ('u42', Rig.ownerName),
        ('c8', 'another channel'),
        ('c7', 'Fake channel'),
      ];
      expect(await root(), expected);
      expect(rig.telegram.count('channels'), 1);
      rig.telegram.chats.remove(channel);
      expect(await root(), expected);
    });

    test('leaves out a topic of a group that has none any more', () async {
      rig.login.value = {
        'key': 'fake-key',
        'bot': {
          'chats': {'c7': 1, 'c8.3': 1},
        },
      };
      rig.telegram.join(other, 'Fake group');
      expect(await root(), [('c7', 'Fake channel')]);
    });

    test('fails when the names cannot be asked', () async {
      rig.login.value = {
        'key': 'fake-key',
        'bot': {
          'chats': {'c7': 1},
        },
      };
      rig.telegram.failures['channels'] = [
        const TelegramFailure(TelegramFailureKind.network),
      ];
      expect(
        errorOf(await browse().level(null, cancel: cancel)).kind,
        SourceErrorKind.unreachable,
      );
    });

    test('is what browseFolders gives, with nothing below a chat', () async {
      song(5);
      await add('t.me/c/7/5');
      final first = unwrap(await provider.browseFolders(null, cancel: cancel));
      expect([for (final f in first.folders) f.id], ['c7']);
      expect(
        unwrap(await provider.browseFolders('c7', cancel: cancel)).folders,
        isEmpty,
      );
    });
  });

  group('the songs of a chat', () {
    test('a row says what Telegram knows of the song, and its cover asks '
        'for no message again', () async {
      for (final id in [5, 6]) {
        rig.telegram.post(
          TgFile(
            chat: channel,
            message: id,
            documentId: id,
            size: 3,
            mimeType: 'audio/mpeg',
            name: 'song$id.mp3',
            title: id == 6 ? 'Fake title' : '  ',
            performer: id == 6 ? 'Fake artist' : '',
            duration: id == 6 ? const Duration(seconds: 90) : Duration.zero,
          ),
          [1, 2, 3],
        );
      }
      await add('t.me/c/7/6');
      final files = (await level('c7')).files;
      expect(
        [
          for (final song in files)
            (song.listedTitle, song.listedArtist, song.listedDuration),
        ],
        [
          ('Fake title', 'Fake artist', const Duration(seconds: 90)),
          (null, null, null),
        ],
      );
      expect([for (final song in files) song.listedCover], [true, true]);
      // What the app may read tags from stays unsaid.
      expect(files.first.serverTags, isNull);
      final reads = [
        rig.telegram.count('file'),
        rig.telegram.count('messagesById'),
      ];
      for (final song in files) {
        unwrap(await provider.fetchCover(song.locator, cancel: cancel));
      }
      expect([
        rig.telegram.count('file'),
        rig.telegram.count('messagesById'),
      ], reads);
      expect(rig.telegram.count('thumbnail'), 2);

      // The connection closes and takes the messages with it.
      await Rig.close(provider);
      await rig.time.pass(const Duration(seconds: 61));
      provider = rig.open();
      await Future.wait([
        for (final song in files)
          provider.fetchCover(song.locator, cancel: cancel).then(unwrap),
      ]);
      expect(rig.telegram.count('thumbnail'), 4);
      expect(
        [rig.telegram.count('file'), rig.telegram.count('messagesById')],
        [reads.first, reads.last + 1],
      );
    });

    Future<void> known(int top) async {
      rig.login.value = {
        'key': 'fake-key',
        'bot': {
          'chats': {'c7': top},
        },
      };
    }

    test(
      'newest first, above and below holes, without what is no song',
      () async {
        await known(100);
        song(40);
        song(41, voice: true);
        song(42, restricted: true);
        song(43, ttlSeconds: true);
        song(44, name: 'a.pdf', mime: 'application/pdf');
        song(100);
        // Above the known message, past a hole.
        song(230);
        final page = await level('c7');
        expect(names(page), ['song230.mp3']);
        expect(page.files.single.relPath, '');
        expect(page.files.single.accountUid, 'uid');

        final all = [...names(page)];
        for (var next = page.nextPageToken; next != null;) {
          final more = await level('c7', next);
          all.addAll(names(more));
          next = more.nextPageToken;
        }
        expect(all, ['song230.mp3', 'song100.mp3', 'song40.mp3']);
        expect(await kept(), {
          'owner': null,
          'chats': {'c7': 230},
        });
      },
    );

    test('a page asks once and hands on where it was', () async {
      await known(2000);
      song(1);
      final first = await level('c7');
      // The newest id: far ahead and the 200 ids above. Then one block.
      expect(rig.telegram.asked, hasLength(4));
      expect(rig.telegram.asked.last.first, 2000);
      expect(first.files, isEmpty);
      expect(first.nextPageToken, '1900');

      rig.telegram.asked.clear();
      final second = await level('c7', first.nextPageToken);
      expect(rig.telegram.asked, hasLength(1));
      expect(second.files, isEmpty);
      expect(second.nextPageToken, '1800');
    });

    test(
      'a first page cut off does not look for the newest id again',
      () async {
        await known(5);
        song(150);
        // The far look, two blocks above 5, one that finds 150, then again far
        // ahead and above it: the block of the page is refused.
        rig.telegram.idAsks = 4;
        expect(
          errorOf(await browse().level('c7', cancel: cancel)).kind,
          SourceErrorKind.rateLimited,
        );
        rig.telegram.asked.clear();
        rig.telegram.idAsks = 1000;
        expect(names(await level('c7')), ['song150.mp3']);
        expect(rig.telegram.asked.map((ids) => ids.first), [150]);

        // The next reading of the chat looks again.
        song(151);
        expect(names(await level('c7')), ['song151.mp3', 'song150.mp3']);
      },
    );

    test('a remembered newest id gives way to a newer known one', () async {
      await known(5);
      song(150);
      rig.telegram.idAsks = 4;
      expect(
        errorOf(await browse().level('c7', cancel: cancel)).kind,
        SourceErrorKind.rateLimited,
      );
      rig.telegram.idAsks = 1000;
      song(260);
      await add('t.me/c/7/260');
      expect(names(await level('c7')), ['song260.mp3']);
    });

    test('a rate limit after empty pages resumes where it was', () async {
      await known(1000);
      song(1);
      final first = await level('c7');
      final second = await level('c7', first.nextPageToken);
      expect([first.files, second.files], everyElement(isEmpty));

      rig.telegram.idAsks = 0;
      final error = errorOf(
        await browse().level(
          'c7',
          pageToken: second.nextPageToken,
          cancel: cancel,
        ),
      );
      expect(error.kind, SourceErrorKind.rateLimited);
      expect(error.retryAfter, const Duration(seconds: 8));

      rig.telegram.asked.clear();
      rig.telegram.idAsks = 1000;
      await level('c7', second.nextPageToken);
      expect(rig.telegram.asked.single.first, 800);
    });

    test('two pages opened at once', () async {
      await known(300);
      song(150);
      song(250);
      final pages = await Future.wait([level('c7'), level('c7', '200')]);
      expect(pages.map(names), [
        ['song250.mp3'],
        ['song150.mp3'],
      ]);
      expect(pages.map((page) => page.nextPageToken), ['200', '100']);
    });

    test('a sparse topic read to its end has every song once', () async {
      rig.login.value = {
        'key': 'fake-key',
        'bot': {
          'chats': {'c7.3': 1000},
        },
      };
      for (final id in [1, 100, 101, 640, 1000]) {
        song(id, topic: 3);
      }
      song(500);
      final all = <String>[];
      var page = await level('c7.3');
      all.addAll(names(page));
      while (page.nextPageToken != null) {
        page = await level('c7.3', page.nextPageToken);
        all.addAll(names(page));
      }
      expect(all, [
        for (final id in [1000, 640, 101, 100, 1]) 'song$id.mp3',
      ]);
    });

    test(
      'far above the known message, the first page still ends in five asks',
      () async {
        await known(1);
        for (var id = 1; id <= 45000; id += 50) {
          song(id);
        }
        final page = await level('c7');
        expect(rig.telegram.asked, hasLength(5));
        expect(page.files, isNotEmpty);
      },
    );

    test('a chat taken off the list while it is read stays off', () async {
      await known(5);
      song(6);
      final hold = Completer<void>();
      rig.telegram.holds['messagesById'] = hold.future;
      final page = level('c7');
      await pump();
      final opened = provider as TelegramBotProvider;
      unwrap(await opened.removeFolder('c7', cancel: cancel));
      hold.complete();
      await page;
      expect(await kept(), {'owner': null, 'chats': <String, int>{}});
    });

    test('a rate limit is an error, not an empty chat', () async {
      await known(1000);
      rig.telegram.idAsks = 3;
      expect(
        errorOf(await browse().level('c7', cancel: cancel)).kind,
        SourceErrorKind.rateLimited,
      );
    });

    test('a listed song plays without reading its message again', () async {
      await known(5);
      song(5);
      final item = (await level('c7')).files.single;
      unwrap(await provider.openRange(item.locator, start: 0, cancel: cancel));
      expect(rig.telegram.count('file'), 0);
    });
  });

  test('the top is looked for far ahead, then right above', () async {
    Future<(int, int)> top(int real, int hint) async {
      var asks = 0;
      final found = await findTop((ids) async {
        asks++;
        final held = ids.where((id) => id <= real);
        return TgIdPage(
          files: const [],
          answered: ids.length,
          top: held.fold(0, (a, b) => a > b ? a : b),
        );
      }, hint);
      return (found, asks);
    }

    // Nothing newer: the look far ahead and 500 ids above.
    expect(await top(100, 100), (100, 6));
    expect((await top(1000, 1)).$1, 1000);
    expect((await top(10000, 1)).$1, 10000);
    expect((await top(25037, 3)).$1, 25037);
  });

  group('the stored login', () {
    test('the client gets and gives only the session', () async {
      rig.login.value = {
        'key': 'fake-key',
        'bot': {
          'owner': 42,
          'chats': {'c7': 1},
        },
      };
      await root();
      final client = rig.telegram.clients.single;
      expect(client.openedWith!.auth, {'key': 'fake-key'});
    });

    test('a new session does not lose the list', () async {
      song(5);
      await add('t.me/c/7/5');
      await kept();
      rig.telegram.clients.single.changeLogin({'key': 'fake-key', 'dc': 2});
      await kept();
      expect(rig.login.value, {
        'key': 'fake-key',
        'dc': 2,
        'bot': {
          'owner': null,
          'chats': {'c7': 5},
        },
      });
    });

    test(
      'a new list does not lose the session, both ways in one second',
      () async {
        song(5);
        song(5, chat: other);
        rig.telegram.join(other, 'Fake two');
        await add('t.me/c/7/5');
        rig.telegram.clients.single.changeLogin({'key': 'fake-key', 'dc': 2});
        await add('t.me/c/8/5');
        rig.telegram.clients.single.changeLogin({'key': 'fake-key', 'dc': 3});
        await kept();
        expect(rig.login.written, hasLength(1));
        expect(rig.login.value!['dc'], 3);
        expect((rig.login.value!['bot']! as Map)['chats'], {'c7': 5, 'c8': 5});
      },
    );

    test('a login kept before there was a list takes one', () async {
      expect(rig.login.value, {'key': 'fake-key'});
      expect(await root(), isEmpty);
      song(5);
      await add('t.me/c/7/5');
      expect(await kept(), isNotNull);
      expect(rig.login.value!['key'], 'fake-key');
    });

    test('a slow keyring stops neither the call nor the playing', () async {
      song(5);
      final keyring = Completer<void>();
      rig.login.hold = keyring.future;
      expect(await add('t.me/c/7/5'), isA<ChannelAdded>());
      await rig.time.pass(const Duration(seconds: 1));
      final link = await openOwnerLink();
      rig.telegram.start(42, '/start ${code(link)}', 6);
      await rig.time.pass(BotLinks.pollEvery);
      unwrap(await link.owner);
      unwrap(await provider.openRange(locator, start: 0, cancel: cancel));
      expect(rig.telegram.clients, hasLength(1));
      expect(rig.login.written, isEmpty);
      keyring.complete();
      await kept();
      expect((rig.login.value!['bot']! as Map)['owner'], 42);
    });

    test('a list the keyring refused is kept for the next one', () async {
      song(5);
      await root();
      rig.login.broken = true;
      await add('t.me/c/7/5');
      await Rig.close(provider);
      await rig.time.pass(const Duration(seconds: 60));
      rig.login.broken = false;
      provider = rig.open();
      expect(await root(), [('c7', 'Fake channel')]);
    });

    test('the list is remembered by the next connection', () async {
      song(5);
      await add('t.me/c/7/5');
      await Rig.close(provider);
      await rig.time.pass(const Duration(seconds: 60));
      provider = rig.open();
      expect(await root(), [('c7', 'Fake channel')]);
      expect(rig.telegram.clients, hasLength(2));
    });
  });

  test('the chats are listed as added, each with what it is', () async {
    const group = (kind: TgChatKind.channel, id: 9);
    rig.telegram
      ..join(channel, 'Zeta channel')
      ..join(group, 'Alpha group', supergroup: true);
    song(5);
    song(5, chat: group);
    await add('t.me/c/7/5');
    await add('t.me/c/9/5');
    Future<Map<String, TelegramChatType>> types() async => unwrap(
      await (provider as TelegramBotProvider).chatTypes(cancel: cancel),
    );
    const listed = [('c7', 'Zeta channel'), ('c9', 'Alpha group')];
    const kinds = {
      'c7': TelegramChatType.channel,
      'c9': TelegramChatType.supergroup,
    };
    expect(await root(), listed);
    expect(await types(), kinds);

    // A new connection learns them again from the one ask that names them.
    await kept();
    await Rig.close(provider);
    await rig.time.pass(const Duration(seconds: 60));
    provider = rig.open();
    expect(await types(), kinds);
    expect(await root(), listed);
  });

  test('saved ends once the keyring has the list, and says if not', () async {
    song(5);
    await add('t.me/c/7/5');
    final opened = provider as TelegramBotProvider;
    // No time passes: saved() itself writes.
    unwrap(await opened.saved(cancel: cancel));
    expect((rig.login.value!['bot']! as Map)['chats'], {'c7': 5});

    rig.login.broken = true;
    unwrap(await opened.removeFolder('c7', cancel: cancel));
    final refused = errorOf(await opened.saved(cancel: cancel));
    expect(refused.loginStoreUnavailable, isTrue);

    rig.login.broken = false;
    final hold = Completer<void>();
    rig.login.hold = hold.future;
    var done = false;
    final saving = opened.saved(cancel: cancel).whenComplete(() => done = true);
    await pump();
    expect(done, isFalse);
    hold.complete();
    unwrap(await saving);
    expect((rig.login.value!['bot']! as Map)['chats'], <String, int>{});
  });

  test('a change made while saved writes does not fail it', () async {
    song(5);
    song(6);
    song(5, chat: other);
    rig.telegram.join(other, 'Fake other');
    final opened = provider as TelegramBotProvider;
    await add('t.me/c/7/5');
    final hold = Completer<void>();
    rig.login.hold = hold.future;
    final first = opened.saved(cancel: cancel);
    await pump();
    await add('t.me/c/8/5');
    final second = opened.saved(cancel: cancel);
    // Takes the turn of the write the second one waits for.
    await add('t.me/c/7/6');
    // The provider is closed as well before the keyring answers.
    await Rig.close(provider);
    hold.complete();
    unwrap(await first);
    unwrap(await second);
    expect((rig.login.value!['bot']! as Map)['chats'], {'c7': 6, 'c8': 5});
  });

  test('saved can be given up while the keyring is silent', () async {
    song(5);
    await add('t.me/c/7/5');
    final opened = provider as TelegramBotProvider;
    final hold = Completer<void>();
    rig.login.hold = hold.future;
    final impatient = CancelToken();
    final given = opened.saved(cancel: impatient);
    await pump();
    impatient.cancel();
    expect(errorOf(await given).kind, SourceErrorKind.cancelled);

    final later = opened.saved(cancel: cancel);
    hold.complete();
    unwrap(await later);
    expect((rig.login.value!['bot']! as Map)['chats'], {'c7': 5});
  });

  test('a removed library folder leaves the list, the owner stays', () async {
    rig.login.value = {
      'key': 'fake-key',
      'bot': {
        'owner': 42,
        'chats': {'u42': 9, 'c7': 30, 'c8': 4},
      },
    };
    final opened = provider as TelegramBotProvider;
    for (final key in ['c8', 'u42', 'c9', 'bad key']) {
      unwrap(await opened.removeFolder(key, cancel: cancel));
    }
    expect(await kept(), {
      'owner': 42,
      'chats': {'u42': 9, 'c7': 30},
    });
  });

  test(
    'a scan adds the folders the list lacks, and guesses no owner',
    () async {
      rig.telegram.join(other, 'Fake group', forum: true);
      final opened = provider as RemoteScanProvider;
      // After a new sign-in nothing is known.
      for (final key in ['u43', 'c7', 'c8.3', 'u42']) {
        final probe = opened.probe(key, cancel: cancel);
        // A scan asks 500 ms apart.
        await rig.time.pass(const Duration(milliseconds: 500));
        unwrap(await probe);
      }
      expect(await kept(), {
        'owner': null,
        'chats': {'c7': 0, 'c8.3': 0},
      });
    },
  );

  test('a bot never calls what only an account does', () async {
    rig.telegram.bots['1:${'a' * 30}'] = 1111;
    final done = await rig.source.signIn().submit('1:${'a' * 30}');
    rig.login.value = (done as SignInDone).login!.auth;
    song(5);
    await add('t.me/c/7/5');
    await root();
    await level('c7');
    final link = await openOwnerLink();
    rig.telegram.start(42, '/start ${code(link)}', 6);
    await rig.time.pass(BotLinks.pollEvery);
    unwrap(await link.owner);
    expect(
      rig.telegram.calls.toSet().intersection({
        'sendCode',
        'resendCode',
        'submitCode',
        'submitPassword',
        'qr',
      }),
      isEmpty,
    );
  });
}
