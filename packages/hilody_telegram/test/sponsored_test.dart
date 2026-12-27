import 'dart:async';
import 'dart:typed_data';

import 'package:hilody_source_api/hilody_source_api.dart';
import 'package:hilody_telegram/hilody_telegram.dart';
import 'package:test/test.dart';

import 'support.dart';

const basic = (kind: TgChatKind.group, id: 3);
const supergroup = (kind: TgChatKind.channel, id: 8);
const self = (kind: TgChatKind.user, id: 1111);

void main() {
  bool asks(String url) => needsConfirm(sponsoredUri(url)!);

  test('the hosts of Telegram open without asking', () {
    for (final url in [
      'https://t.me/fake',
      'HTTPS://T.ME/fake',
      'http://telegram.org/a',
      'https://core.telegram.me',
      'https://telegram.dog',
      'https://telegra.ph/x',
      'https://te.legra.ph/x',
      'https://graph.org',
      'https://fragment.com',
      'https://a.telesco.pe',
      'https://t.me:443/fake',
    ]) {
      expect(asks(url), isFalse, reason: url);
    }
  });

  test('any other host asks, however it is dressed up', () {
    for (final url in [
      'https://t.me.example.com/a',
      'https://fakedt.me/a',
      'https://example.com/t.me',
      'https://example.com?u=t.me',
      'https://t.me@example.com/a',
      'https://example.com@t.me/a',
      'https://t.me:80@example.com',
      'https://t.me./fake',
      'https://xn--telegrm-9fg.org',
      'https://tеlegram.org', // a Cyrillic е
      r'https://example.com\.t.me/a',
      r'https://example.com\@t.me/a',
      'https://example.com%2f.t.me/a',
      'tg://resolve?domain=fake',
      'tg://t.me/fake',
    ]) {
      expect(asks(url), isTrue, reason: url);
    }
  });

  test('only http, https and tg are opened', () {
    for (final url in [
      'javascript:alert(1)',
      'file:///etc/passwd',
      'intent://t.me#Intent;end',
      'data:text/html,x',
      't.me/fake',
      'https:t.me',
      'https:///t.me',
      '',
      'http://[',
    ]) {
      expect(sponsoredUri(url), isNull, reason: url);
    }
    expect(sponsoredUri('tg://join?invite=x'), isNotNull);
  });

  List<int> at(int songs, int ads, [int? between, int? first]) =>
      sponsoredPositions(
        songs: songs,
        ads: ads,
        postsBetween: between,
        firstAfterPosts: first,
      );

  test('no message, no place', () {
    expect(at(100, 0, 10), isEmpty);
  });

  test('one message is above the newest song', () {
    expect(at(100, 1), [0]);
    expect(at(100, 1, 10), [0]);
    expect(at(0, 1), [0]);
  });

  test('without posts between, only the first of three is shown', () {
    expect(at(100, 3), [0]);
    expect(at(100, 3, 0), [0]);
  });

  test('the next ones follow that many songs apart', () {
    expect(at(100, 3, 10), [0, 10, 20]);
    expect(at(10, 3, 10), [0, 10]);
    expect(at(9, 3, 10), [0]);
    expect(at(0, 3, 10), [0]);
  });

  test('the first one may start lower, never past the songs', () {
    expect(at(100, 3, 10, 3), [3, 13, 23]);
    expect(at(100, 3, null, 3), [3]);
    expect(at(2, 1, null, 3), [2]);
  });

  channels();
}

TgSponsored post(
  int id, {
  String url = 'https://t.me/fake',
  TgAdMediaKind? media,
}) => TgSponsored(
  randomId: [id],
  url: url,
  title: 'Fake sponsor $id',
  message: 'Fake words',
  buttonText: 'Fake button',
  media: media == null
      ? null
      : TgAdMedia(
          media,
          const TgFile(
            chat: channel,
            message: 0,
            documentId: 5,
            size: 3,
            mimeType: 'video/mp4',
          ),
        ),
);

void channels() {
  group('a channel', () {
    late Rig rig;
    late DateTime now;
    late TelegramAccountProvider provider;
    final cancel = CancelToken();

    late TelegramSource source;

    TelegramAccountProvider open([
      String uid = 'uid',
      String key = 'fake-account',
    ]) => source.open(
      CloudOpenRequest(
        http: rig.http,
        accountUid: uid,
        login: FakeStoredLogin({'key': key}),
        loginGeneration: 'g1',
      ),
    );

    setUp(() {
      rig = Rig();
      now = DateTime(2026);
      rig.telegram
        ..join(channel, 'Fake channel')
        ..join(basic, 'Fake group')
        ..join(supergroup, 'Fake supergroup', supergroup: true);
      rig.telegram.ads[channel] = TgSponsoredPage(
        ads: [post(1), post(2)],
        postsBetween: 10,
      );
      source = TelegramSource(
        rig.telegram.client,
        savedFolderName: () => Rig.savedName,
        schedule: rig.time.schedule,
        now: () => now,
      );
      provider = open();
    });

    Future<SponsoredShown> show([String folder = 'c7']) =>
        provider.sponsored(folder, cancel: cancel);

    Future<SponsoredCard> card(TgSponsored of) async {
      rig.telegram.ads[channel] = TgSponsoredPage(ads: [of]);
      return (await show()).cards.single;
    }

    int asked() => rig.telegram.count('sponsored');

    test('its messages come with their places', () async {
      final shown = await show();
      expect(shown.cards.map((c) => c.post.title), [
        'Fake sponsor 1',
        'Fake sponsor 2',
      ]);
      expect(shown.firstAfterPosts, isNull);
      expect(shown.positions(25), [0, 10]);
    });

    test('a colour of the palette comes with its accents', () async {
      rig.telegram.ads[channel] = const TgSponsoredPage(
        ads: [
          TgSponsored(
            randomId: [9],
            url: '',
            title: '',
            message: '',
            buttonText: '',
            color: 9,
          ),
        ],
      );
      rig.telegram.peerColors[9] = (light: 0x111111, dark: 0x222222);

      final post = (await show()).cards.single.post;

      expect(
        [post.color, post.accent, post.accentDark],
        [9, 0x111111, 0x222222],
      );
    });

    test('is asked again after five minutes, not before', () async {
      await show();
      now = now.add(const Duration(minutes: 4, seconds: 59));
      await show();
      expect(asked(), 1);
      now = now.add(const Duration(seconds: 1));
      await show();
      expect(asked(), 2);
    });

    test('is asked again once the clock was set back', () async {
      await show();
      now = now.subtract(const Duration(days: 1));
      await show();
      expect(asked(), 2);
    });

    test('two pages of it ask once', () async {
      final shown = await Future.wait([show(), show()]);
      expect(shown.map((s) => s.cards.length), [2, 2]);
      expect(asked(), 1);
    });

    test('the answer is of one account, until it signs out', () async {
      rig.telegram.accountKeys.addAll(['fake-other', 'fake-again']);
      await show();
      await open('other', 'fake-other').sponsored('c7', cancel: cancel);
      expect(asked(), 2);
      unwrap(await provider.signOut(cancel: cancel));
      await open('uid', 'fake-again').sponsored('c7', cancel: cancel);
      expect(asked(), 3);
    });

    test('an empty answer is kept too', () async {
      rig.telegram.ads.clear();
      expect((await show()).cards, isEmpty);
      await show();
      expect(asked(), 1);
    });

    test('nothing else than a channel is asked', () async {
      for (final folder in ['g3', 'c8', 'u1111', 'c7.3', 'c99', 'nonsense']) {
        expect((await show(folder)).cards, isEmpty, reason: folder);
      }
      expect(asked(), 0);
    });

    test('one Telegram forbids here is not asked', () async {
      rig.telegram.join(channel, 'Fake channel', restriction: 'Fake reason');
      expect((await show()).cards, isEmpty);
      expect(asked(), 0);
    });

    test('a fault shows nothing and is not kept', () async {
      rig.telegram.failures['sponsored'] = [
        const TelegramFailure(TelegramFailureKind.network),
      ];
      expect((await show()).cards, isEmpty);
      expect((await show()).cards, hasLength(2));
    });

    test('a cancelled page waits for no answer', () async {
      rig.telegram.holds['sponsored'] = Completer<void>().future;
      final token = CancelToken();
      final shown = provider.sponsored('c7', cancel: token);
      await pump();
      token.cancel();
      expect((await shown).cards, isEmpty);
    });

    test('the songs do not wait for it', () async {
      rig.telegram.holds['sponsored'] = Completer<void>().future;
      unawaited(show());
      await pump();
      final browse = rig.accounts.browse(provider, 'uid')!;
      unwrap(await browse.level('c7', cancel: cancel));
    });

    test('neither a page of songs nor a pass asks for them', () async {
      final browse = rig.accounts.browse(provider, 'uid')!;
      unwrap(await browse.level('c7', cancel: cancel));
      final probe = provider.probe('c7', cancel: cancel);
      await rig.time.pass(const Duration(seconds: 1));
      await rig.time.pass(const Duration(seconds: 1));
      unwrap(await probe);
      expect(asked(), 0);
    });

    test('a bot session is refused by the client', () async {
      final client = rig.telegram.client();
      await client.open(const TelegramLogin({'key': 'fake-key'}));
      final ad = post(1);
      for (final call in <Future<Object?> Function()>[
        () => client.sponsored(channel),
        () => client.sponsoredViewed(ad),
        () => client.sponsoredClicked(ad),
        () => client.reportSponsored(ad, const []),
      ]) {
        await expectLater(call(), throwsStateError);
      }
    });

    test('a view is reported once, however often it is shown', () async {
      final first = (await show()).cards.first;
      await first.viewed();
      await first.viewed();
      now = now.add(const Duration(minutes: 4, seconds: 59));
      await (await show()).cards.first.viewed();
      expect(rig.telegram.viewed, hasLength(1));
    });

    test('a view is reported again once the channel is asked again', () async {
      await (await show()).cards.first.viewed();
      now = now.add(const Duration(minutes: 5));
      await (await show()).cards.first.viewed();
      expect(rig.telegram.viewed, hasLength(2));
    });

    test('two pages open at once report one view', () async {
      final shown = await Future.wait([show(), show()]);
      await Future.wait([for (final page in shown) page.cards.first.viewed()]);
      expect(rig.telegram.viewed, hasLength(1));
    });

    test('each message has its own view', () async {
      for (final card in (await show()).cards) {
        await card.viewed();
      }
      expect(rig.telegram.viewed, hasLength(2));
    });

    test('the link is given after the click is reported', () async {
      final ad = await card(post(1));
      final held = Completer<void>();
      rig.telegram.holds['sponsoredClicked'] = held.future;
      SponsoredLink? link;
      final clicked = ad.clicked().then((found) => link = found);
      await pump();
      expect(link, isNull);
      held.complete();
      await clicked;
      expect(link, (uri: Uri.parse('https://t.me/fake'), confirm: false));
      expect(rig.telegram.clicked.single.media, isFalse);
      expect(rig.telegram.clicked.single.fullscreen, isFalse);
    });

    test('a failed report still gives the link', () async {
      final ad = await card(post(1, url: 'https://example.com'));
      rig.telegram.failures['sponsoredClicked'] = [
        const TelegramFailure(TelegramFailureKind.network),
      ];
      expect(await ad.clicked(), (
        uri: Uri.parse('https://example.com'),
        confirm: true,
      ));
    });

    test('a link of the text is the one opened', () async {
      final ad = await card(post(1));
      final link = await ad.clicked(link: 'https://example.com/a');
      expect(link?.uri.host, 'example.com');
      expect(link?.confirm, isTrue);
    });

    test('a link that is not opened is not a click', () async {
      final ad = await card(post(1, url: 'javascript:alert(1)'));
      expect(await ad.clicked(), isNull);
      expect(rig.telegram.clicked, isEmpty);
    });

    for (final kind in [TgAdMediaKind.photo, TgAdMediaKind.silentVideo]) {
      test('a tap on a ${kind.name} opens the link', () async {
        final ad = await card(post(1, media: kind));
        expect(await ad.clicked(media: true), isNotNull);
        expect(rig.telegram.clicked.single.media, isTrue);
      });
    }

    test('a video with sound opens the link only in full screen', () async {
      final ad = await card(post(1, media: TgAdMediaKind.video));
      expect(await ad.clicked(media: true), isNull);
      expect(await ad.clicked(media: true, fullscreen: true), isNotNull);
      // The button is not the media.
      expect(await ad.clicked(), isNotNull);
      expect(
        [for (final c in rig.telegram.clicked) (c.media, c.fullscreen)],
        [(true, false), (true, true), (false, false)],
      );
    });

    test('its pictures and videos are read by their handle', () async {
      const file = TgFile(
        chat: channel,
        message: 0,
        documentId: 5,
        size: 3,
        mimeType: 'video/mp4',
      );
      rig.telegram.post(file, [1, 2, 3]);
      Future<List<int>> read([int start = 0, int? end]) async {
        final opened = unwrap(
          await provider.openSponsored(
            file,
            start: start,
            endInclusive: end,
            cancel: cancel,
          ),
        );
        return [for (final bytes in await opened.body.toList()) ...bytes];
      }

      expect(await read(), [1, 2, 3]);
      expect(await read(1, 1), [2]);
      expect(await read(1, 9), [2, 3]);
      final past = await provider.openSponsored(file, start: 3, cancel: cancel);
      expect(errorOf(past).kind, SourceErrorKind.protocol);

      rig.telegram.cover = Uint8List.fromList([9]);
      final still = await provider.sponsoredThumbnail(file, cancel: cancel);
      expect(unwrap(still), [9]);
    });

    test('a complaint goes step by step', () async {
      final ad = await card(post(1));
      rig.telegram.reportSteps.addAll(const [
        TgReportChoose('Fake title', [
          TgReportOption('Fake option', [4]),
        ]),
        TgReportDone(TgReportOutcome.reported),
      ]);
      final first = unwrap(await ad.report()) as TgReportChoose;
      final done = unwrap(await ad.report(first.options.single.option));
      expect((done as TgReportDone).outcome, TgReportOutcome.reported);
      expect(rig.telegram.reported.map((r) => r.option), [
        <int>[],
        [4],
      ]);
      // The message stays.
      await show();
      expect(asked(), 1);
    });

    test('once they are hidden, what was kept is dropped', () async {
      final ad = await card(post(1));
      rig.telegram.reportSteps.add(
        const TgReportDone(TgReportOutcome.adsHidden),
      );
      unwrap(await ad.report());
      rig.telegram.ads.clear();
      expect((await show()).cards, isEmpty);
    });

    test('a complaint that does not go out is an error', () async {
      final ad = await card(post(1));
      rig.telegram.failures['reportSponsored'] = [
        const TelegramFailure(TelegramFailureKind.network),
      ];
      expect(errorOf(await ad.report()).kind, SourceErrorKind.unreachable);
    });
  });
}
