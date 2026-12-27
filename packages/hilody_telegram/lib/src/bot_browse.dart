import 'package:hilody_source_api/hilody_source_api.dart';

import 'bot_read.dart';
import 'bot_scan.dart';
import 'connection_pool.dart';
import 'file_name.dart';
import 'locator.dart';
import 'scan_pass.dart';
import 'telegram_client.dart';
import 'telegram_provider.dart';

const _priority = SourcePriority.interactive;
const _maxAsks = 5;

/// Above a known id, for a page: less than a scan looks, so that a page stays
/// within its asks.
// shortcut: a newer post behind more than 200 removed ids shows only after a
// scan has moved the known id.
const _sweep = 200;

/// What the chat behind a folder is: a broadcast channel, a supergroup, a
/// basic group or a private chat.
enum TelegramChatType { channel, supergroup, group, private }

/// The chats of one page of an account's list, by folder key: what each is and,
/// when Telegram forbids it, what it says of it.
typedef TelegramChatsSeen = void Function(
  Map<String, ({TelegramChatType type, String? restriction})> chats,
);

/// The opening of a bot account.
final class TelegramBotProvider extends TelegramProvider
    with ChatScan<BotNode, BotFolder>, BotScan {
  TelegramBotProvider(super.pool, super.request, this._ownerName, this.now);

  @override
  final DateTime Function() now;

  /// The name of the folder of the songs sent to the bot, in the app's words.
  final String Function() _ownerName;

  /// Takes [key] off the list: what the app calls when the user removes its
  /// library folder. A scan only adds to the list, as it cannot tell whether it
  /// was given every folder.
  Future<Result<void, SourceError>> removeFolder(
    String key, {
    required CancelToken cancel,
  }) => TelegramProvider.result(() async {
    final held = await abortable(cancel, connection());
    held.editBot((bot) => bot.without(key));
  });

  /// Completes once the keyring holds the list of chats as it is now, after
  /// [removeFolder] or a chat added by [BotLinks]. An error: the keyring did not
  /// take it and it is only in memory; call again to retry. Not to be awaited
  /// while the app holds the login of this account, which the write needs.
  Future<Result<void, SourceError>> saved({required CancelToken cancel}) =>
      TelegramProvider.result(() async {
        final held = await abortable(cancel, connection());
        await abortable(cancel, held.saved());
      });

  /// What each chat of the list is, by folder key; a chat the bot no longer
  /// sees is left out. Asks Telegram no more than listing the folders does.
  Future<Result<Map<String, TelegramChatType>, SourceError>> chatTypes({
    required CancelToken cancel,
  }) => TelegramProvider.result(() async {
    final listed = await folders(cancel);
    final held = await abortable(cancel, connection());
    return {
      for (final folder in listed)
        if (parseFolderKey(folder.id) case (final chat, _)?)
          folder.id: switch (chat.kind) {
            TgChatKind.user => TelegramChatType.private,
            TgChatKind.group => TelegramChatType.group,
            TgChatKind.channel =>
              held.supergroups.contains(chat)
                  ? TelegramChatType.supergroup
                  : TelegramChatType.channel,
          },
    };
  });

  @override
  Future<Result<CloudFolderPage, SourceError>> browseFolders(
    String? folderId, {
    String? pageToken,
    required CancelToken cancel,
  }) => TelegramProvider.result(
    () async => CloudFolderPage(
      // A chat or a topic holds songs only.
      folders: folderId == null ? await folders(cancel) : const [],
    ),
  );

  /// The songs sent to the bot first, then the chats in the order they were
  /// added, which the stored list keeps. A chat the bot no longer sees has no name and is left out.
  Future<List<CloudFolder>> folders(CancelToken cancel) async {
    final held = await abortable(cancel, connection());
    final bot = held.bot;
    final owner = bot.ownerFolder;
    final unnamed = {
      for (final key in bot.chats.keys)
        if (!held.names.containsKey(key))
          if (parseFolderKey(key) case (final chat, final topic)?)
            if (chat.kind != TgChatKind.user) key: (chat, topic),
    };
    if (unnamed.isNotEmpty) {
      final chats = await held.call(
        _priority,
        cancel,
        (c) =>
            c.channels({for (final (chat, _) in unnamed.values) chat}.toList()),
      );
      for (final chat in chats) {
        if (chat.supergroup) held.supergroups.add(chat.id);
        final topics = {
          for (final MapEntry(:key, value: (id, topic)) in unnamed.entries)
            if (id == chat.id) topic: key,
        };
        final named = topics.keys.nonNulls.toList();
        // Asking a group whose topics were turned off fails, and would hide
        // every other chat.
        final titles = named.isEmpty || !chat.forum
            ? const <int, String>{}
            : await held.call(
                _priority,
                cancel,
                (c) => c.topicTitles(chat.id, named),
              );
        for (final MapEntry(key: topic, value: key) in topics.entries) {
          if (topic == null) {
            held.names[key] = chat.title;
          } else if (titles[topic] case final title?) {
            held.names[key] = '${chat.title} – $title';
          }
        }
      }
    }
    return [
      if (owner != null) CloudFolder(id: owner, name: _ownerName()),
      for (final key in bot.chats.keys)
        if (key != owner)
          if (held.names[key] case final name?)
            CloudFolder(id: key, name: name),
    ];
  }

  /// The songs of one chat, newest first. A page asks until it has one, five
  /// asks at most; [pageToken] is the next id to ask.
  Future<BrowsePage<(TgFile, String)>> songs(
    String folder,
    String? pageToken,
    CancelToken cancel,
  ) async {
    final held = await abortable(cancel, connection());
    final parsed = parseFolderKey(folder);
    final known = held.bot.chats[folder];
    if (parsed == null || known == null) {
      throw const SourceError(SourceErrorKind.notFound);
    }
    final (chat, topic) = parsed;
    var asks = 0;
    Future<TgIdPage> ask(List<int> ids) {
      asks++;
      return held.call(_priority, cancel, (c) => c.messagesById(chat, ids));
    }

    final int top;
    var high = int.tryParse(pageToken ?? '');
    if (pageToken == null) {
      top = await findTop(ask, known, sweep: _sweep, maxRequests: _maxAsks - 1);
      // A scan may have taken it off the list meanwhile.
      held.editBot(
        (bot) =>
            bot.chats.containsKey(folder) ? bot.withChat(folder, top) : bot,
      );
      high = top;
    } else if (high == null) {
      throw const SourceError(SourceErrorKind.protocol);
    }
    final found = <(TgFile, String)>[];
    while (high! > 0 && asks < _maxAsks && found.isEmpty) {
      final ids = idsBelow(high);
      final page = await ask(ids);
      for (final file in page.files) {
        // Private chats of a bot share their ids: never a stranger's song.
        if (file.chat != chat) continue;
        if (topic != null && file.topic != topic) continue;
        final name = songName(file);
        if (name == null) continue;
        held.files[(chat, file.message)] = file;
        found.add((file, buildLocator(folder, file.message, name)));
      }
      high = ids.last - 1;
    }
    found.sort((a, b) => b.$1.message.compareTo(a.$1.message));
    return BrowsePage(items: found, nextPageToken: high > 0 ? '$high' : null);
  }
}

final class TelegramBotBrowse implements FolderCloudBrowse {
  const TelegramBotBrowse(this._provider, this._accountUid);

  final TelegramBotProvider _provider;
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
      return FolderBrowsePage(
        folders: await _provider.folders(cancel),
        files: const [],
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
  }) => throw UnsupportedError('A bot cannot search');
}
