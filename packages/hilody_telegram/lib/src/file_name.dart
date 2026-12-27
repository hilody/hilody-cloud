import 'dart:convert';

import 'package:hilody_source_api/hilody_source_api.dart';

import 'telegram_client.dart';

const _maxBytes = 120;

/// By MIME type, without `x-`, `vnd.` and parameters: a sender may write any.
const _byMime = {
  'audio/mpeg': 'mp3',
  'audio/mp3': 'mp3',
  'audio/flac': 'flac',
  'audio/mp4': 'm4a',
  'audio/m4a': 'm4a',
  'audio/aac': 'aac',
  'audio/ogg': 'ogg',
  'audio/opus': 'opus',
  'audio/wav': 'wav',
  'audio/wave': 'wav',
  'audio/aiff': 'aiff',
  'audio/ape': 'ape',
  'audio/wavpack': 'wv',
};

String _plainMime(String type) => type
    .toLowerCase()
    .split(';')
    .first
    .trim()
    .replaceFirst(RegExp(r'^audio/(x-|vnd\.)'), 'audio/');

/// Without `/`, control characters and halves of a surrogate pair.
String _clean(String? text) => String.fromCharCodes([
  for (final rune in (text ?? '').runes)
    if (rune != 0x2f &&
        rune >= 0x20 &&
        (rune < 0x7f || rune > 0x9f) &&
        (rune < 0xd800 || rune > 0xdfff))
      rune,
]).trim();

/// No leading dot, so no name is `.`, `..` or hidden.
String _undotted(String text) => text.replaceFirst(RegExp(r'^[.\s]+'), '');

String _cut(String text, int bytes) {
  final out = StringBuffer();
  var used = 0;
  for (final rune in text.runes) {
    final char = String.fromCharCode(rune);
    used += utf8.encode(char).length;
    if (used > bytes) break;
    out.write(char);
  }
  return out.toString().trimRight();
}

/// The name of the song of [file] in a locator, with an audio extension, or
/// null when the message is not a song to list: a voice note, a media that can
/// only be opened for a while, one Telegram forbids, or no audio at all.
String? songName(TgFile file) {
  if (file.voice || file.ttlSeconds || file.restricted) return null;
  var stem = _clean(file.name);
  var extension = fileExtensionOf(stem);
  if (audioExtensions.contains(extension)) {
    // As spelled.
    extension = stem.substring(stem.length - extension.length);
    stem = stem.substring(0, stem.length - extension.length - 1);
  } else {
    final known =
        _byMime[_plainMime(file.mimeType)] ?? (file.music ? 'mp3' : null);
    if (known == null) return null;
    extension = known;
  }
  stem = _undotted(stem);
  if (stem.isEmpty) {
    final title = _clean(file.title);
    final performer = _clean(file.performer);
    stem = _undotted(
      title.isEmpty || performer.isEmpty ? title : '$performer - $title',
    );
  }
  // The same in every language: a locator is what the Library knows a song by.
  if (stem.isEmpty) stem = 'Tin ${file.message}';
  return '${_cut(stem, _maxBytes - extension.length - 1)}.$extension';
}
