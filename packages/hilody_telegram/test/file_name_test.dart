import 'dart:convert';

import 'package:hilody_source_api/hilody_source_api.dart';
import 'package:hilody_telegram/hilody_telegram.dart';
import 'package:hilody_telegram/src/file_name.dart';
import 'package:hilody_telegram/src/locator.dart';
import 'package:test/test.dart';

/// The app's rule for a locator below a library folder.
bool inListing(String key, String locator) =>
    !locator.startsWith('/') &&
    !locator.split('/').any((s) => s == '..' || s == '.' || s.isEmpty) &&
    locator.startsWith('$key/');

TgFile file({
  String? name = 'fake.mp3',
  String mime = 'audio/mpeg',
  String? title,
  String? performer,
  bool music = false,
  bool voice = false,
  bool ttlSeconds = false,
  bool restricted = false,
}) => TgFile(
  chat: (kind: TgChatKind.channel, id: 7),
  message: 5,
  documentId: 1,
  size: 1,
  mimeType: mime,
  name: name,
  title: title,
  performer: performer,
  music: music,
  voice: voice,
  ttlSeconds: ttlSeconds,
  restricted: restricted,
);

void main() {
  test('a name keeps no slash, control character or leading dot', () {
    expect(songName(file(name: '../../a/b.mp3')), 'ab.mp3');
    expect(songName(file(name: '..\u0000\n x\u007f.mp3')), 'x.mp3');
    expect(songName(file(name: 'a..b.mp3')), 'a..b.mp3');
  });

  test('the extension is the one of the name, else of the type', () {
    expect(songName(file(name: 'Fake.FLAC')), 'Fake.FLAC');
    expect(songName(file(name: 'fake.mp3', mime: 'audio/flac')), 'fake.mp3');
    expect(songName(file(name: 'fake.bin')), 'fake.bin.mp3');
    expect(songName(file(name: 'fake', mime: 'audio/mp4')), 'fake.m4a');
    expect(songName(file(name: 'fake', mime: 'audio/x-mp3')), 'fake.mp3');
    expect(songName(file(name: 'fake', mime: 'audio/vnd.wave')), 'fake.wav');
    expect(
      songName(file(name: 'fake', mime: 'Audio/Ogg; codecs=opus')),
      'fake.ogg',
    );
    expect(songName(file(name: 'fake.wav', mime: 'text/plain')), 'fake.wav');
    expect(
      songName(file(name: null, mime: '', music: true, title: 'T')),
      'T.mp3',
    );
  });

  test('a voice note, a PDF, a forbidden or a fading media is no song', () {
    expect(songName(file(name: 'a.pdf', mime: 'application/pdf')), isNull);
    expect(songName(file(voice: true)), isNull);
    expect(songName(file(ttlSeconds: true)), isNull);
    expect(songName(file(restricted: true)), isNull);
  });

  test('a file without a name is named by its tags, else by its message', () {
    expect(
      songName(file(name: null, performer: 'P', title: 'T/1')),
      'P - T1.mp3',
    );
    expect(songName(file(name: '.mp3', title: 'T')), 'T.mp3');
    expect(songName(file(name: null, performer: 'P')), 'Tin 5.mp3');
    expect(songName(file(name: '...', title: '..')), 'Tin 5.mp3');
  });

  test('a long name is cut to 120 bytes on a whole character', () {
    for (final stem in ['a' * 300, 'é' * 150, '🎵' * 75]) {
      final name = songName(file(name: '$stem.flac'))!;
      expect(utf8.encode(name).length, inInclusiveRange(117, 120));
      expect(name, endsWith('.flac'));
      expect(name, isNot(contains('\ufffd')));
      expect(utf8.decode(utf8.encode(name)), name);
    }
    // Half of a surrogate pair cannot be stored.
    expect(songName(file(name: 'a\ud800.mp3')), 'a.mp3');
  });

  test('every built locator is read back, below its folder and audio', () {
    const chat = (kind: TgChatKind.channel, id: 7);
    const user = (kind: TgChatKind.user, id: 8);
    final names = [
      null,
      '',
      '.',
      '..',
      '.mp3',
      '../..',
      '/',
      'a/b.mp3',
      ' . .x.mp3',
      '\u0001.ogg',
      '🎵.M4A',
      '${'x' * 300}.mp3',
    ];
    for (final folder in [folderKey(chat), folderKey(chat, 3), 'u8']) {
      for (final raw in names) {
        final locator = buildLocator(folder, 5, songName(file(name: raw))!);
        expect(inListing(folder, locator), isTrue, reason: locator);
        expect(isAudioPath(locator), isTrue, reason: locator);
        expect(parseLocator(locator), (folder == 'u8' ? user : chat, 5));
      }
    }
    expect(parseFolderKey('c7.3'), (chat, 3));
    expect(parseFolderKey('u8'), (user, null));
    expect(parseFolderKey('c7/5'), isNull);
  });
}
