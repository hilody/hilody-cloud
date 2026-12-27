import 'dart:math';

import 'package:hilody_source_api/hilody_source_api.dart';

import 'bot_browse.dart';
import 'chat_scan.dart';
import 'connection_pool.dart';
import 'file_name.dart';
import 'locator.dart';
import 'scan_pass.dart';
import 'sponsored.dart';
import 'telegram_client.dart';
import 'telegram_provider.dart';

const _priority = SourcePriority.interactive;

/// Rounds of the two searches a page makes before it is given back empty.
const _maxRounds = 3;

/// The opening of a Telegram account. It shows Saved Messages, channels and
/// groups, never a private chat or a bot.
final class TelegramAccountProvider extends TelegramProvider
    with ChatScan<AccountNode, AccountFolder>, AccountScan, AccountSponsored {
  TelegramAccountProvider(
    super.pool,
    super.request,
    this._savedName,
    this.now,
    this._onChats,
  );

  /// [TelegramChatsSeen] of the account of this opening.
  final void Function(
    Map<String, ({TelegramChatType type, String? restriction})> chats,
  )?
  _onChats;

  @override
  final DateTime Function() now;

  /// The name of Saved Messages, in the app's words.
  final String Function() _savedName;

  /// The list was read again for a chat that could not be opened.
  bool _relisted = false;

  @override
  void beginScan(ScanCapabilities? stored, {required bool full}) {
    _relisted = false;
    super.beginScan(stored, full: full);
  }

  @override
  Future<int> me(
    TelegramConnection held,
    SourcePriority priority,
    CancelToken cancel,
  ) async {
    final known = held.account.me;
    if (known != null) return known;
    final user = await held.call(
      priority,
      cancel,
      (c) => c.me(),
      paced: priority == scanPriority,
    );
    held.editAccount((account) => account.withMe(user.id));
    return user.id;
  }

  /// A locator may come from anywhere: a private chat is not read by one either.
  @override
  Future<TgFile?> readMessage(
    TelegramConnection held,
    (TgChatId, int) at,
    SourcePriority priority,
    CancelToken cancel,
  ) async {
    if (at.$1.kind == TgChatKind.user) await me(held, priority, cancel);
    if (unreadChat(held, at.$1, null)) {
      throw const SourceError(SourceErrorKind.notFound);
    }
    final file = await super.readMessage(held, at, priority, cancel);
    // Private chats, Saved Messages and basic groups share one row of ids.
    if (file != null && file.chat != at.$1) {
      throw const SourceError(SourceErrorKind.notFound);
    }
    return file;
  }

  /// One page of the chats that hold music; their access hashes are noted.
  Future<TgChatPage> _chats(
    TelegramConnection held,
    SourcePriority priority,
    CancelToken cancel,
    String? token,
  ) async {
    final page = await held.call(
      priority,
      cancel,
      (c) => c.chats(token: token),
      paced: priority == scanPriority,
    );
    final chats = [
      for (final chat in page.chats)
        if (chat.id.kind != TgChatKind.user) chat,
    ];
    for (final chat in chats) {
      final key = folderKey(chat.id);
      held.hashes[chat.id] = chat.accessHash;
      chat.supergroup
          ? held.supergroups.add(chat.id)
          : held.supergroups.remove(chat.id);
      held.memory.unopened.remove(chat.id);
      if (chat.restriction case final reason?) {
        held.restricted[key] = reason;
      } else {
        held.restricted.remove(key);
      }
      // A chat in the Library keeps the hash that opens it now.
      held.editAccount(
        (account) => account.chats.containsKey(key)
            ? account.withChat(key, chat.accessHash)
            : account,
      );
    }
    _onChats?.call({
      for (final chat in chats)
        folderKey(chat.id): (
          type: chat.id.kind == TgChatKind.group
              ? TelegramChatType.group
              : chat.supergroup
              ? TelegramChatType.supergroup
              : TelegramChatType.channel,
          restriction: chat.restriction,
        ),
    });
    return TgChatPage(chats, next: page.next);
  }

  /// Reads the whole chat list, one read for all who ask.
  @override
  Future<void> listChats(
    TelegramConnection held,
    SourcePriority priority,
    CancelToken cancel,
  ) {
    final running = held.listing ??= () async {
      try {
        String? token;
        do {
          // Others wait for it too, so no caller can cancel it.
          token = (await _chats(held, priority, CancelToken(), token)).next;
        } while (token != null);
      } finally {
        held.listing = null;
      }
    }()..ignore();
    return abortable(cancel, running);
  }

  /// An unknown chat has the list read again, once.
  @override
  Future<T> onChat<T>(
    TelegramConnection held,
    SourcePriority priority,
    CancelToken cancel,
    Future<T> Function(TelegramClient client) request, {
    bool paced = false,
  }) async {
    try {
      return await super.onChat(held, priority, cancel, request, paced: paced);
    } on TelegramFailure catch (failure) {
      // One that fails while the list is being read waits for it.
      if (failure.kind != TelegramFailureKind.chatUnknown ||
          _relisted && held.listing == null) {
        rethrow;
      }
      _relisted = true;
      await listChats(held, priority, cancel);
      return super.onChat(held, priority, cancel, request, paced: paced);
    }
  }

  /// Takes [key] off the chats of the Library: what the app calls when the user
  /// removes its library folder. A scan only adds. [saved] tells when the
  /// keyring has it.
  Future<Result<void, SourceError>> removeFolder(
    String key, {
    required CancelToken cancel,
  }) => TelegramProvider.result(() async {
    final held = await abortable(cancel, connection());
    held.editAccount((account) => account.without(key));
  });

  /// What Telegram says of the chat of [key], when it forbids it.
  Future<Result<String?, SourceError>> restrictionOf(
    String key, {
    required CancelToken cancel,
  }) => TelegramProvider.result(() async {
    final held = await abortable(cancel, connection());
    return held.restricted[key];
  });

  @override
  Future<Result<CloudFolderPage, SourceError>> browseFolders(
    String? folderId, {
    String? pageToken,
    required CancelToken cancel,
  }) => TelegramProvider.result(
    () async => folderId == null
        ? await folders(pageToken, cancel)
        // A chat holds songs only.
        : const CloudFolderPage(folders: []),
  );

  /// Saved Messages, then the chats in the order of the account.
  Future<CloudFolderPage> folders(String? pageToken, CancelToken cancel) async {
    final held = await abortable(cancel, connection());
    final self = await me(held, _priority, cancel);
    final page = await _chats(held, _priority, cancel, pageToken);
    return CloudFolderPage(
      folders: [
        if (pageToken == null)
          CloudFolder(
            id: folderKey((kind: TgChatKind.user, id: self)),
            name: _savedName(),
          ),
        for (final chat in page.chats)
          CloudFolder(id: folderKey(chat.id), name: chat.title),
      ],
      nextPageToken: page.next,
    );
  }

  /// The songs of one chat, newest first. Both searches are asked from the same
  /// message, and the page is cut where the less deep of them ends, so that
  /// nothing newer can turn up later.
  Future<BrowsePage<(TgFile, String)>> songs(
    String folder,
    String? pageToken,
    CancelToken cancel,
  ) async {
    final held = await abortable(cancel, connection());
    await me(held, _priority, cancel);
    final parsed = parseFolderKey(folder);
    if (parsed == null || unreadChat(held, parsed.$1, parsed.$2)) {
      throw const SourceError(SourceErrorKind.notFound);
    }
    final chat = parsed.$1;
    // `<oldest message shown>.<searches that ended, one bit each>`
    int? before;
    var ended = 0;
    if (pageToken != null) {
      final parts = pageToken.split('.').map(int.tryParse).toList();
      if (parts case [final int at, final int bits]) {
        before = at;
        ended = bits;
      } else {
        throw const SourceError(SourceErrorKind.protocol);
      }
    }
    const all = 3;
    final found = <int, (TgFile, String)>{};
    for (var round = 0; round < _maxRounds; round++) {
      if (ended == all || found.isNotEmpty) break;
      int? cut;
      final files = <TgFile>[];
      for (final filter in TgFilter.values) {
        if (ended & (1 << filter.index) != 0) continue;
        final page = await onChat(
          held,
          _priority,
          cancel,
          (c) => c.files(chat, filter, before: before),
        );
        if (page.ids.isEmpty) {
          ended |= 1 << filter.index;
          continue;
        }
        final low = page.ids.reduce(min);
        cut = cut == null ? low : max(cut, low);
        files.addAll(page.files);
      }
      if (cut == null) break;
      // It would be asked for again and again.
      if (before != null && cut >= before) {
        throw const SourceError(SourceErrorKind.protocol);
      }
      before = cut;
      // Ids start at 1.
      if (cut <= 1) ended = all;
      for (final file in files) {
        if (file.chat != chat || file.message < cut) continue;
        final name = songName(file);
        if (name == null) continue;
        held.files[(chat, file.message)] = file;
        found[file.message] = (file, buildLocator(folder, file.message, name));
      }
    }
    final items = found.values.toList()
      ..sort((a, b) => b.$1.message.compareTo(a.$1.message));
    return BrowsePage(
      items: items,
      nextPageToken: ended == all ? null : '${before ?? 0}.$ended',
    );
  }
}

final class TelegramAccountBrowse implements FolderCloudBrowse {
  const TelegramAccountBrowse(this._provider, this._accountUid);

  final TelegramAccountProvider _provider;
  final String _accountUid;

  @override
  bool get supportsServerSearch => false;

  @override
  Future<Result<FolderBrowsePage, SourceError>> level(
    String? folderId, {
    String? pageToken,
    required CancelToken cancel,
  }) => TelegramProvider.result(() async {
    if (folderId == null) {
      final page = await _provider.folders(pageToken, cancel);
      return FolderBrowsePage(
        folders: page.folders,
        files: const [],
        nextPageToken: page.nextPageToken,
      );
    }
    final page = await _provider.songs(folderId, pageToken, cancel);
    return FolderBrowsePage(
      folders: const [],
      files: [
        for (final (file, locator) in page.items)
          songItem(_accountUid, file, locator),
      ],
      nextPageToken: page.nextPageToken,
    );
  });

  @override
  Future<Result<FolderBrowsePage, SourceError>> searchFolders(
    String query, {
    String? pageToken,
    required CancelToken cancel,
  }) => throw UnsupportedError('Telegram folders are filtered by the app');
}
