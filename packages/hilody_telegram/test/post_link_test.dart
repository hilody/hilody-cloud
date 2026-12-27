import 'package:hilody_telegram/src/post_link.dart';
import 'package:test/test.dart';

(String?, int?, int?, int)? read(String text) => switch (parsePostLink(text)) {
  PostLinkRead(:final link) => (
    link.username,
    link.channel,
    link.topic,
    link.message,
  ),
  _ => null,
};

void main() {
  test('every form of a link to a post is read', () {
    final links = {
      'https://t.me/c/123/45': (null, 123, null, 45),
      't.me/c/123/9/45': (null, 123, 9, 45),
      'http://telegram.me/fake_name/45': ('fake_name', null, null, 45),
      ' https://t.me/fake_name/9/45/ ': ('fake_name', null, 9, 45),
      'www.t.me/c/123/45?single&comment=2#x': (null, 123, null, 45),
      'tg://privatepost?channel=123&post=45': (null, 123, null, 45),
      'tg://resolve?domain=fake_name&post=45&thread=9': (
        'fake_name',
        null,
        9,
        45,
      ),
    };
    for (final MapEntry(:key, :value) in links.entries) {
      expect(read(key), value, reason: key);
    }
  });

  test('an invite link is told apart from a bad one', () {
    for (final text in [
      't.me/+fakeFake',
      'https://t.me/joinchat/fakeFake',
      'tg://join?invite=fakeFake',
    ]) {
      expect(parsePostLink(text), isA<PostLinkInvite>(), reason: text);
    }
  });

  test('another host, a half link and a bad number are refused', () {
    for (final text in [
      '',
      'fake words',
      'https://t.me.example.com/fake_name/45',
      'https://t.me@example.com/fake_name/45',
      'https://example.com/t.me/fake_name/45',
      'ftp://t.me/fake_name/45',
      't.me/fake_name',
      't.me/c/123',
      't.me/c/abc/45',
      't.me/abc/45',
      't.me/fake_name/0',
      't.me/fake_name/-4',
      't.me/fake_name/99999999999',
      't.me/fake_name/x/45',
      't.me/%zz/45',
      'tg://resolve?domain=%ff&post=45',
      'tg://resolve?post=45',
    ]) {
      expect(parsePostLink(text), isA<PostLinkInvalid>(), reason: text);
    }
  });
}
