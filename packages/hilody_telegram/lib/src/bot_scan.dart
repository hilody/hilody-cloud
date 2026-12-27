/// The scan of a bot: each chat is walked once through its change log (by ids
/// when the log does not reach back), then followed by what the log adds.
library;

import 'dart:convert';
import 'dart:math';

import 'package:hilody_source_api/hilody_source_api.dart';

import 'bot_read.dart';
import 'connection_pool.dart';
import 'file_name.dart';
import 'locator.dart';
import 'scan_pass.dart';
import 'telegram_client.dart';
import 'telegram_provider.dart';

/// Where the scan of one folder stands: the text of its scan node.
final class BotNode extends ChatNode {
  BotNode(super.at);

  /// The place read to in the change log.
  int pts = 1, qts = 0, date = 0;

  /// The walk goes by ids, down from [low]; null before the top is known.
  bool sweep = false;
  int? low;
  int top = 0;

  /// The songs of the last whole walk, and the messages the log said were
  /// removed since: a later walk through the log lists no fewer.
  int songs = 0, removed = 0;

  TgMark get mark => TgMark(pts, qts: qts, date: date);

  set mark(TgMark mark) {
    pts = mark.pts;
    qts = mark.qts;
    date = mark.date;
  }

  static BotNode? decode(String text) {
    try {
      final json = jsonDecode(text) as Map<String, Object?>;
      return BotNode(DateTime.fromMillisecondsSinceEpoch(json['at']! as int))
        ..state = json['s']! as String
        ..pts = json['p']! as int
        ..qts = json['q']! as int
        ..date = json['d']! as int
        ..sweep = json['sweep']! as bool
        ..low = json['low'] as int?
        ..top = json['top']! as int
        ..had = json['had']! as bool
        ..pending = json['pending']! as bool
        ..owed = json['owed']! as bool
        ..songs = json['songs']! as int
        ..removed = json['removed']! as int;
    } catch (_) {
      // Walked again.
      return null;
    }
  }

  @override
  String encode() => jsonEncode({
    'at': at.millisecondsSinceEpoch,
    's': state,
    'p': pts,
    'q': qts,
    'd': date,
    'sweep': sweep,
    'low': low,
    'top': top,
    'had': had,
    'pending': pending,
    'owed': owed,
    'songs': songs,
    'removed': removed,
  });
}

final class BotFolder extends ChatFolder<BotNode> {
  BotFolder(super.key, super.chat, this.topic, super.node);

  final int? topic;

  /// Messages listed by the walk of this run.
  final listed = <int>{};

  /// Where the log had been read to before this walk.
  int from = 1;

  /// This run is asking for its messages by id.
  bool byIds = false;

  @override
  bool get listedAny => listed.isNotEmpty;

  @override
  String get signal => _signal(chat, node.mark);

  /// The log left out songs without a word of their removal.
  bool get short => listed.length + node.removed < node.songs;
}

/// The box of the private chats has one place in three numbers.
String _signal(TgChatId chat, TgMark mark) =>
    chat.kind == TgChatKind.user ? '${mark.pts}.${mark.qts}' : '${mark.pts}';

base mixin BotScan on TelegramProvider, ChatScan<BotNode, BotFolder> {
  /// Where each chat stands, asked once a pass.
  final _marks = <TgChatId, TgMark>{};

  /// The private chats of a pass while no owner is known.
  final _private = <TgChatId>{};

  @override
  void beginScan(ScanCapabilities? stored, {required bool full}) {
    // [full] is also set for as long as one folder lacks a checkpoint, so it
    // cannot mean that every chat is to be walked.
    _marks.clear();
    _private.clear();
  }

  Future<TgMark> _mark(
    TelegramConnection held,
    TgChatId chat,
    CancelToken cancel,
  ) async => _marks[chat] ??= await ask(
    held,
    cancel,
    (c) => c.mark(chat.kind == TgChatKind.user ? null : chat),
  );

  bool _strange(TelegramConnection held, TgChatId chat) =>
      chat.kind == TgChatKind.user && chat.id != held.bot.owner;

  @override
  Future<Result<ScanProbe, SourceError>> probe(
    String folderKey, {
    required CancelToken cancel,
  }) => TelegramProvider.result(() async {
    final parsed = parseFolderKey(folderKey);
    if (parsed == null) throw const SourceError(SourceErrorKind.protocol);
    final (chat, _) = parsed;
    final held = await abortable(cancel, connection());
    // A new sign-in starts with an empty list: the library rebuilds it.
    held.editBot((bot) => bot.withFolder(folderKey));
    if (held.bot.owner == null) {
      if (chat.kind == TgChatKind.user) _private.add(chat);
    } else if (_strange(held, chat)) {
      return const ScanProbe(caps: scanCaps, rootEtag: unreadSignal);
    }
    final mark = await _mark(held, chat, cancel);
    return ScanProbe(caps: scanCaps, rootEtag: _signal(chat, mark));
  });

  @override
  void beginPass(TelegramConnection held) {
    // After a new sign-in. With two, one is of an earlier owner: neither is
    // read until the owner presses Start again.
    if (held.bot.owner == null && _private.length == 1) {
      held.editBot((bot) => bot.withOwner(_private.single.id, 0));
    }
  }

  @override
  bool unreadChat(TelegramConnection held, TgChatId chat, int? topic) =>
      _strange(held, chat);

  @override
  BotNode? decodeNode(String text) => BotNode.decode(text);

  @override
  BotFolder folderFor(String key, TgChatId chat, int? topic, BotNode? node) =>
      BotFolder(key, chat, topic, node ?? BotNode(now()));

  @override
  void renew(BotFolder folder) {
    folder.from = folder.node.pts;
    folder.node = BotNode(now())
      ..had = folder.node.had
      ..top = folder.node.top
      ..songs = folder.node.songs
      ..removed = folder.node.removed;
  }

  @override
  Object walkGroup(BotFolder folder) => (
    folder.chat,
    folder.resumed,
    folder.node.sweep,
    folder.node.pts,
    folder.node.low,
  );

  @override
  bool longWalk(BotFolder folder) => folder.node.sweep;

  /// A walk by ids takes many passes under the limit: the pass ends well, so
  /// that the chats it finished count and their tags are read. A limited read
  /// of the log still fails it.
  @override
  bool endsQuietly(BotFolder folder) => folder.byIds;

  @override
  void walkedWhole(BotFolder folder) => folder.node
    ..songs = folder.listed.length
    ..removed = 0;

  @override
  Future<List<TgFile>> readBlock(
    TelegramClient client,
    TgChatId chat,
    int top,
  ) async => (await client.messagesById(chat, idsBelow(top))).files;

  @override
  Stream<ScanBatch> catchUp(
    TelegramConnection held,
    BotFolder folder,
    CancelToken cancel,
  ) async* {
    final chat = folder.chat;
    final node = folder.node;
    final mark = await _mark(held, chat, cancel);
    if (_signal(chat, mark) == folder.signal) return;
    await for (final page in readLog(
      (since) => ask(held, cancel, (c) => c.changes(chat, since)),
      node.mark,
    )) {
      if (page.tooLong) {
        folder.again = true;
        return;
      }
      if (node.sweep) {
        await for (final batch in _between(held, folder, page.files, cancel)) {
          yield batch;
        }
      }
      final entries = _take(held, [folder], page.files);
      for (final id in page.deleted) {
        held.files.remove((chat, id));
      }
      if (page.deleted.isNotEmpty) node.pending = true;
      node.removed += page.deleted.length;
      node
        ..mark = page.next
        ..had = node.had || folder.listed.isNotEmpty;
      yield ScanBatch(entries: entries, nodes: [folder.scanNode]);
    }
  }

  @override
  Stream<ScanBatch> walkChats(
    TelegramConnection held,
    List<BotFolder> group,
    CancelToken cancel,
  ) async* {
    final chat = group.first.chat;
    // Not `yield*`: after a failure the membership must not be asked.
    await for (final batch in _walk(held, chat, group, cancel)) {
      yield batch;
    }
    // Removed from the chat meanwhile, the walk proves nothing.
    if (chat.kind != TgChatKind.user &&
        (await ask(held, cancel, (c) => c.channels([chat]))).isEmpty) {
      for (final folder in group) {
        folder.gone = true;
      }
    }
  }

  /// One walk for the folders of one chat that stand at the same place.
  Stream<ScanBatch> _walk(
    TelegramConnection held,
    TgChatId chat,
    List<BotFolder> group,
    CancelToken cancel,
  ) async* {
    final start = group.first.node;
    ScanBatch batch(List<RemoteEntry> entries) => ScanBatch(
      entries: entries,
      nodes: [for (final folder in group) folder.scanNode],
    );

    var sweep = start.sweep;
    if (!sweep) {
      await for (final page in readLog(
        (since) => ask(held, cancel, (c) => c.changes(chat, since)),
        start.mark,
      )) {
        if (page.tooLong) {
          sweep = true;
          break;
        }
        final entries = _take(held, group, page.files);
        for (final id in page.deleted) {
          held.files.remove((chat, id));
        }
        for (final folder in group) {
          if (page.deleted.any(folder.listed.contains)) {
            folder.node.pending = true;
          }
          if (page.next.pts > folder.from) {
            folder.node.removed += page.deleted.length;
          }
          // It ended before the place the chat was at when the pass began.
          if (page.done && page.next.pts < (_marks[chat]?.pts ?? 0)) {
            folder.unanswered = true;
          }
          folder.node
            ..mark = page.next
            ..had = folder.node.had || folder.listed.isNotEmpty;
        }
        yield batch(entries);
      }
    }
    if (!sweep && !group.any((folder) => !folder.resumed && folder.short)) {
      return;
    }
    for (final folder in group) {
      folder.byIds = true;
    }

    Future<TgIdPage> askIds(List<int> ids) async {
      final page = await ask(held, cancel, (c) => c.messagesById(chat, ids));
      // Kept at once: cut short, the search for the top goes on from here.
      for (final folder in group) {
        held.editBot(
          (bot) => bot.chats.containsKey(folder.key)
              ? bot.withChat(folder.key, page.top)
              : bot,
        );
      }
      return page;
    }

    var high = start.low;
    if (high == null) {
      // Taken before the walk, so that nothing posted during it is lost.
      final mark = await ask(
        held,
        cancel,
        (c) => c.mark(chat.kind == TgChatKind.user ? null : chat),
      );
      final hint = [
        for (final folder in group)
          max(folder.node.top, held.bot.chats[folder.key] ?? 0),
      ].reduce(max);
      high = await findTop(askIds, hint);
      for (final folder in group) {
        folder.node
          ..sweep = true
          ..mark = mark
          ..top = high
          ..low = high;
      }
      yield batch(const []);
    }
    while (high! > 0) {
      final ids = idsBelow(high);
      final page = await askIds(ids);
      high = ids.last - 1;
      final entries = _take(held, group, page.files);
      for (final folder in group) {
        if (page.answered != ids.length) folder.unanswered = true;
        folder.node
          ..low = high
          ..had = folder.node.had || folder.listed.isNotEmpty;
      }
      yield batch(entries);
    }
  }

  /// The songs of [files] for [folders]. A message read now replaces the one
  /// in memory.
  List<RemoteEntry> _take(
    TelegramConnection held,
    List<BotFolder> folders,
    List<TgFile> files,
  ) {
    final entries = <RemoteEntry>[];
    final latest = {
      for (final file in files)
        if (file.chat == folders.first.chat) file.message: file,
    };
    for (final file in latest.values) {
      held.files[(file.chat, file.message)] = file;
      final name = songName(file);
      for (final folder in folders) {
        folder.node.top = max(folder.node.top, file.message);
        if (folder.topic != null && file.topic != folder.topic) continue;
        if (name == null) continue;
        folder.listed.add(file.message);
        entries.add(
          remoteEntry(file, buildLocator(folder.key, file.message, name)),
        );
      }
    }
    for (final folder in folders) {
      held.editBot(
        (bot) => bot.chats.containsKey(folder.key)
            ? bot.withChat(folder.key, folder.node.top)
            : bot,
      );
    }
    return entries;
  }

  /// A sweep may have stopped below the real top: what lies between it and a
  /// newer post is asked for, upwards, so that a rate limit does not start it
  /// over.
  Stream<ScanBatch> _between(
    TelegramConnection held,
    BotFolder folder,
    List<TgFile> added,
    CancelToken cancel,
  ) async* {
    final node = folder.node;
    var newest = 0;
    for (final file in added) {
      if (file.chat == folder.chat) newest = max(newest, file.message);
    }
    while (node.top < newest - 1) {
      final ids = idsBelow(min(newest - 1, node.top + idBatch))
        ..removeWhere((id) => id <= node.top);
      folder.byIds = true;
      final page = await ask(
        held,
        cancel,
        (c) => c.messagesById(folder.chat, ids),
      );
      folder.byIds = false;
      final entries = _take(held, [folder], page.files);
      node.top = ids.first;
      yield ScanBatch(entries: entries, nodes: [folder.scanNode]);
    }
  }
}
