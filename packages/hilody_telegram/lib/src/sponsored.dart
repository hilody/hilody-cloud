import 'dart:typed_data';

import 'package:hilody_source_api/hilody_source_api.dart';

import 'connection_pool.dart';
import 'locator.dart';
import 'range_reader.dart';
import 'sponsored_rules.dart';
import 'telegram_client.dart';
import 'telegram_provider.dart';

const _priority = SourcePriority.interactive;

/// How long the answer of a channel is used again.
const _kept = Duration(minutes: 5);

/// What an opening of a channel shows.
final class SponsoredShown {
  const SponsoredShown([
    this.cards = const [],
    this.postsBetween,
    this.firstAfterPosts,
  ]);
  final List<SponsoredCard> cards;
  final int? postsBetween;
  final int? firstAfterPosts;

  /// See [sponsoredPositions].
  List<int> positions(int songs) => sponsoredPositions(
    songs: songs,
    ads: cards.length,
    postsBetween: postsBetween,
    firstAfterPosts: firstAfterPosts,
  );
}

/// The link a click leads to, and whether the user is asked first.
typedef SponsoredLink = ({Uri uri, bool confirm});

/// One sponsored message on one showing of it. The provider it came from must
/// stay open for as long as it is shown: a closed one reports nothing, and a
/// click still gives the link.
final class SponsoredCard {
  SponsoredCard._(this.post, this._provider, this._viewed);
  final TgSponsored post;
  final AccountSponsored _provider;

  /// The messages already reported of this answer of the channel.
  final Set<String> _viewed;

  Future<T> _call<T>(Future<T> Function(TelegramClient client) request) =>
      _provider.call(_priority, CancelToken(), request);

  /// Call whenever the whole text is on screen: it is reported once until the
  /// channel is asked again, however often it is shown.
  Future<void> viewed() async {
    // Marked before the request, so two showings at once report it once.
    if (!_viewed.add(String.fromCharCodes(post.randomId))) return;
    try {
      await _call((c) => c.sponsoredViewed(post));
    } catch (_) {}
  }

  /// Reports a click, and only then gives what to open, also when the report
  /// failed. [link] is the url of a link in the text. Null: open nothing, which
  /// is a video with sound tapped outside full screen, or a link that is not
  /// opened at all.
  Future<SponsoredLink?> clicked({
    bool media = false,
    bool fullscreen = false,
    String? link,
  }) async {
    final opensVideo =
        media && !fullscreen && post.media?.kind == TgAdMediaKind.video;
    final uri = opensVideo ? null : sponsoredUri(link ?? post.url);
    if (uri == null && !opensVideo) return null;
    try {
      await _call(
        (c) => c.sponsoredClicked(post, media: media, fullscreen: fullscreen),
      );
    } catch (_) {}
    return uri == null ? null : (uri: uri, confirm: needsConfirm(uri));
  }

  /// One step of a complaint, only where [TgSponsored.canReport]: first without
  /// [option], then with the option the user picked.
  Future<Result<TgReportStep, SourceError>> report([
    List<int> option = const [],
  ]) => TelegramProvider.result(() async {
    final step = await _call((c) => c.reportSponsored(post, option));
    if (step case TgReportDone(outcome: TgReportOutcome.adsHidden)) {
      await _provider._forget();
    }
    return step;
  });
}

/// The sponsored messages of the channels of an account.
base mixin AccountSponsored on TelegramProvider {
  DateTime Function() get now;

  Future<void> listChats(
    TelegramConnection held,
    SourcePriority priority,
    CancelToken cancel,
  );

  /// What to show in the folder [folder], newly for each opening of it. Only
  /// broadcast channels have any. Never fails: the songs do not wait for it,
  /// and nothing is shown of a fault.
  Future<SponsoredShown> sponsored(
    String folder, {
    required CancelToken cancel,
  }) async {
    try {
      final parsed = parseFolderKey(folder);
      if (parsed == null ||
          parsed.$1.kind != TgChatKind.channel ||
          parsed.$2 != null) {
        return const SponsoredShown();
      }
      final held = await abortable(cancel, connection());
      final entry = _entry(held, parsed.$1);
      final page = await abortable(cancel, entry.page);
      return SponsoredShown(
        [
          for (final post in page.ads)
            SponsoredCard._(post, this, entry.viewed),
        ],
        page.postsBetween,
        page.firstAfterPosts,
      );
    } catch (_) {
      return const SponsoredShown();
    }
  }

  /// The bytes of [TgSponsored.photo] or of its media: they are in no message,
  /// so they have no locator.
  Future<Result<SourceStreamResponse, SourceError>> openSponsored(
    TgFile file, {
    int start = 0,
    int? endInclusive,
    required CancelToken cancel,
  }) => TelegramProvider.result(() async {
    if (start < 0 ||
        start >= file.size ||
        endInclusive != null && endInclusive < start) {
      throw const SourceError(SourceErrorKind.protocol);
    }
    await abortable(cancel, connection());
    return readRange(
      file,
      start: start,
      end: endInclusive == null || endInclusive >= file.size
          ? file.size
          : endInclusive + 1,
      cancel: cancel,
      fetch: (offset, limit) => call(
        SourcePriority.playback,
        cancel,
        (c) => c.part(file, offset, limit),
      ),
    );
  });

  /// The small still picture of [TgAdMedia.file], a video's too. Null when
  /// Telegram has none.
  Future<Result<Uint8List?, SourceError>> sponsoredThumbnail(
    TgFile file, {
    required CancelToken cancel,
  }) => TelegramProvider.result(() async {
    await abortable(cancel, connection());
    return call(_priority, cancel, (c) => c.thumbnail(file));
  });

  /// One request for all who ask within [_kept], an empty answer included. A
  /// failed one is not kept.
  SponsoredEntry _entry(TelegramConnection held, TgChatId chat) {
    final cache = held.memory.sponsored;
    final found = cache[chat];
    if (found != null) {
      final at = found.at;
      final age = at == null ? Duration.zero : now().difference(at);
      // The clock may have been set back.
      if (!age.isNegative && age < _kept) return found;
    }
    final entry = SponsoredEntry();
    cache[chat] = entry;
    entry.page = () async {
      try {
        final page = await _ask(held, chat);
        entry.at = now();
        return page;
      } catch (_) {
        cache.remove(chat);
        return const TgSponsoredPage();
      }
    }();
    return entry;
  }

  Future<TgSponsoredPage> _ask(TelegramConnection held, TgChatId chat) async {
    // The list tells a broadcast channel from a group.
    if (!held.hashes.containsKey(chat)) {
      await listChats(held, _priority, CancelToken());
    }
    if (!held.hashes.containsKey(chat) ||
        held.supergroups.contains(chat) ||
        held.restricted.containsKey(folderKey(chat))) {
      return const TgSponsoredPage();
    }
    return held.call(_priority, CancelToken(), (c) => c.sponsored(chat));
  }

  Future<void> _forget() async => (await connection()).memory.sponsored.clear();
}
