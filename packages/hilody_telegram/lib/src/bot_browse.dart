import 'dart:math';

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
const _maxTopAsks = 4;

/// Above a known id, for a page: less than a scan looks, so that the first page
/// stays within few asks.
// shortcut: a newer post behind more than 200 removed ids shows only after a
// scan has moved the known id.
const _sweep = 200;

/// What the chat behind a folder is: a broadcast channel, a supergroup, a
/// basic group or a private chat.
enum TelegramChatType { channel, supergroup, group, private }

/// The chats of one page of the list of the account [accountUid], by folder
/// key: what each is and, when Telegram forbids it, what it says of it to that
/// account.
typedef TelegramChatsSeen = void Function(
  String accountUid,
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

  /// The songs of one chat, newest first. A page reads one block of ids, so it
  /// may have none; the first one looks for the newest id before that.
  /// [pageToken] is the next id to ask.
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
    Future<TgIdPage> ask(List<int> ids) =>
        held.call(_priority, cancel, (c) => c.messagesById(chat, ids));

    var high = int.tryParse(pageToken ?? '');
    if (pageToken == null) {
      // Looked for once: a first page that failed after it does not look again.
      // shortcut: a post made before that page is read again shows at the next
      // reading of the chat.
      var top = held.tops[folder];
      if (top == null) {
        top = await findTop(
          ask,
          known,
          sweep: _sweep,
          maxRequests: _maxTopAsks,
        );
        held.tops[folder] = top;
        // A scan may have taken it off the list meanwhile.
        held.editBot(
          (bot) =>
              bot.chats.containsKey(folder) ? bot.withChat(folder, top!) : bot,
        );
      }
      high = max(top, known);
    } else if (high == null) {
      throw const SourceError(SourceErrorKind.protocol);
    }
    final found = <(TgFile, String)>[];
    if (high > 0) {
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
    if (pageToken == null) held.tops.remove(folder);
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
