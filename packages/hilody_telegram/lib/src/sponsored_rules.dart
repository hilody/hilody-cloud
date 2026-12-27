import 'dart:math';

/// The hosts Telegram opens without asking, as
/// `core.telegram.org/api/sponsored-messages` gives them.
final _telegramHosts = RegExp(
  r'(^|\.)(telegram\.(org|me|dog)|t\.me|te\.?legra\.ph|graph\.org|fragment\.com|telesco\.pe)$',
);

/// Anything else in a host, a percent escape of a foreign letter or of a
/// backslash among it, is not trusted to be what it ends with.
final _plainHost = RegExp(r'^[a-z0-9.-]+$');

/// The link of a sponsored message as it may be opened, else null. Open this
/// one, not the text: it is the one [needsConfirm] looked at.
Uri? sponsoredUri(String url) {
  final uri = Uri.tryParse(url);
  return switch (uri?.scheme) {
    'http' || 'https' when uri!.host.isNotEmpty => uri,
    'tg' => uri,
    _ => null,
  };
}

/// Whether the user is asked before [uri] is opened. A name before the host
/// asks too: it may be made to read like the host.
bool needsConfirm(Uri uri) =>
    !(uri.scheme != 'tg' &&
        uri.userInfo.isEmpty &&
        _plainHost.hasMatch(uri.host) &&
        _telegramHosts.hasMatch(uri.host));

/// Where the sponsored messages go in a list of [songs] songs, newest first:
/// entry `i` is how many songs are above message `i`. Those that find no place
/// yet are left out; more songs may give them one.
List<int> sponsoredPositions({
  required int songs,
  required int ads,
  int? postsBetween,
  int? firstAfterPosts,
}) {
  if (ads <= 0) return const [];
  // A channel with fewer songs still shows the first one.
  final first = max(0, min(firstAfterPosts ?? 0, songs));
  final between = postsBetween ?? 0;
  return [
    first,
    if (between > 0)
      for (var i = 1; i < ads && first + i * between <= songs; i++)
        first + i * between,
  ];
}
