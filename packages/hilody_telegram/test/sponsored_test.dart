import 'package:hilody_telegram/hilody_telegram.dart';
import 'package:test/test.dart';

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
}
