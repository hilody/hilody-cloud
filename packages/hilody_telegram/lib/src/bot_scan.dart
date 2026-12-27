/// The scan of a bot: each chat is walked once through its change log (by ids
/// when the log does not reach back), then followed by what the log adds.
///
/// A listing may certify a folder, which lets the app mark every unlisted song
/// of it as lost, only after a walk that listed it from the start in this very
/// run. Otherwise a folder is certified only when the app confirms it keeps
/// every song of it (`retainPresentTree`), which marks nothing.
library;

import 'dart:convert';
import 'dart:math';

import 'package:hilody_source_api/hilody_source_api.dart';

import 'bot_read.dart';
import 'connection_pool.dart';
import 'failure_mapping.dart';
import 'file_name.dart';
import 'locator.dart';
import 'telegram_client.dart';
import 'telegram_provider.dart';

const _priority = SourcePriority.scan;

const _caps = ScanCapabilities(
  listingMode: ListingMode.propfindDepth1,
  changeSignal: ChangeSignal.treeEtag,
  moveKey: MoveKey.fileId,
  childCounts: false,
  gzip: false,
  rangeReads: true,
);

/// A walk older than this is done again by a listing that covers the folder.
const _fresh = Duration(hours: 24);

/// The least time between two walks of a chat that still owes one.
const _recheck = Duration(hours: 6);

/// The root signal of a folder that owes a walk: it equals no mark, so every
/// pass looks at it again.
const _owing = '!';

/// The root signal of the chat of an earlier owner, which is never read.
const _unread = 'unread';

/// What a listing says about [file].
RemoteEntry remoteEntry(TgFile file, String locator) => RemoteEntry(
  locator: locator,
  name: locator.substring(locator.lastIndexOf('/') + 1),
  size: file.size,
  etag: '${file.documentId}',
  // The post date: an edited caption must not have the tags read again.
  modifiedAt: file.date,
  title: file.title,
  artist: file.performer,
  duration: file.duration,
);

/// Where the scan of one folder stands: the text of its scan node.
final class _Node {
  _Node(this.at);

  /// When the last walk ended, or when the running one started.
  DateTime at;

  /// `walk`: not ended. `ok`. `bad`: ended with no right to certify.
  String state = 'walk';

  /// The place read to in the change log.
  int pts = 1, qts = 0, date = 0;

  /// The walk goes by ids, down from [low]; null before the top is known.
  bool sweep = false;
  int? low;
  int top = 0;

  /// It has held a song.
  bool had = false;

  /// The log told of a removed song.
  bool pending = false;

  /// The last walk was resumed: it could not tell what had been removed.
  bool owed = false;

  /// The songs of the last whole walk, and the messages the log said were
  /// removed since: a later walk through the log lists no fewer.
  int songs = 0, removed = 0;

  bool get flagged => pending || owed || state == 'bad';
  TgMark get mark => TgMark(pts, qts: qts, date: date);

  set mark(TgMark mark) {
    pts = mark.pts;
    qts = mark.qts;
    date = mark.date;
  }

  static _Node? decode(String? text) {
    if (text == null) return null;
    try {
      final json = jsonDecode(text) as Map<String, Object?>;
      return _Node(DateTime.fromMillisecondsSinceEpoch(json['at']! as int))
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

/// One library folder of a pass.
final class _Folder {
  _Folder(this.key, this.chat, this.topic, this.node);

  final String key;
  final TgChatId chat;
  final int? topic;
  _Node node;

  /// This walk began in an earlier run: what it listed then is not listed now.
  bool resumed = false;

  /// Messages listed by the walk of this run.
  final listed = <int>{};
  bool gone = false;
  bool unanswered = false;

  /// Where the log had been read to before this walk.
  int from = 1;

  /// This run is asking for its messages by id.
  bool byIds = false;

  /// The log left out songs without a word of their removal.
  bool get short => listed.length + node.removed < node.songs;

  ScanNode get scanNode => ScanNode(key: key, gen: 0, etag: node.encode());
}

/// The box of the private chats has one place in three numbers.
String _signal(TgChatId chat, TgMark mark) =>
    chat.kind == TgChatKind.user ? '${mark.pts}.${mark.qts}' : '${mark.pts}';

base mixin BotScan on TelegramProvider
    implements RemoteScanProvider, RangeReadProvider {
  DateTime Function() get now;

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

  @override
  Future<ScanCapabilities> capabilities(
    CancelToken cancel, {
    ScanCapabilities? stored,
  }) async => _caps;

  Future<T> _ask<T>(
    TelegramConnection held,
    CancelToken cancel,
    Future<T> Function(TelegramClient client) request,
  ) => held.call(_priority, cancel, request, paced: true);

  Future<TgMark> _mark(
    TelegramConnection held,
    TgChatId chat,
    CancelToken cancel,
  ) async => _marks[chat] ??= await _ask(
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
      return const ScanProbe(caps: _caps, rootEtag: _unread);
    }
    final mark = await _mark(held, chat, cancel);
    return ScanProbe(caps: _caps, rootEtag: _signal(chat, mark));
  });

  @override
  Stream<ScanBatch> listAll(
    LibraryFolders scope, {
    ScanCursor? resume,
    required ScanStateReader state,
    required CancelToken cancel,
  }) => _errors(_scan(scope, state, cancel, covering: true));

  @override
  Stream<ScanBatch> listChanges(
    LibraryFolders scope,
    ScanCursor cursor, {
    required ScanStateReader state,
    required CancelToken cancel,
  }) => _errors(_scan(scope, state, cancel, covering: false));

  static Stream<ScanBatch> _errors(Stream<ScanBatch> batches) =>
      batches.handleError(
        (Object failure) => throw toSourceError(failure as TelegramFailure),
        test: (failure) => failure is TelegramFailure,
      );

  /// With [covering], the app expects every folder certified or left without a
  /// checkpoint; without it, only walked folders are certified.
  Stream<ScanBatch> _scan(
    LibraryFolders scope,
    ScanStateReader state,
    CancelToken cancel, {
    required bool covering,
  }) async* {
    final held = await abortable(cancel, connection());
    // After a new sign-in. With two, one is of an earlier owner: neither is
    // read until the owner presses Start again.
    if (held.bot.owner == null && _private.length == 1) {
      held.editBot((bot) => bot.withOwner(_private.single.id, 0));
    }
    final certified = <String>{};
    final cursors = <String, FolderCursor>{};
    final ended = <ScanNode>[];
    final walks = <Object, List<_Folder>>{};
    // Asking by ids ran into the limit: no more listing in this pass.
    var limited = false;

    Future<bool> retained(String key) async =>
        state is ScanBranchState && await state.retainPresentTree(key, 0);

    void checkpoint(_Folder folder) => cursors[folder.key] = FolderCursor(
      rootEtag: folder.node.flagged
          ? _owing
          : _signal(folder.chat, folder.node.mark),
      gen: 0,
      fullAt: folder.node.at,
    );

    void walk(_Folder folder) {
      final node = folder.node;
      // Folders of one chat at one place share the requests.
      (walks[(folder.chat, folder.resumed, node.sweep, node.pts, node.low)] ??=
              [])
          .add(folder);
    }

    void walkAgain(_Folder folder) {
      final from = folder.node.pts;
      folder.node = _Node(now())
        ..had = folder.node.had
        ..top = folder.node.top
        ..songs = folder.node.songs
        ..removed = folder.node.removed;
      walk(folder..from = from);
    }

    for (final key in scope.keys) {
      final parsed = parseFolderKey(key);
      if (parsed == null) continue;
      final (chat, topic) = parsed;
      if (_strange(held, chat)) {
        // Its songs stay as they are.
        if (covering && await retained(key)) certified.add(key);
        cursors[key] = FolderCursor(rootEtag: _unread, gen: 0, fullAt: now());
        continue;
      }
      final node = _Node.decode((await state.readNode(key))?.etag);
      final folder = _Folder(key, chat, topic, node ?? _Node(now()));
      if (node == null) {
        walk(folder);
        continue;
      }
      if (node.state == 'walk') {
        walk(folder..resumed = true);
        continue;
      }
      final age = now().difference(node.at);
      if (age.isNegative || age >= (node.flagged ? _recheck : _fresh)) {
        walkAgain(folder);
        continue;
      }
      var tooLong = false;
      try {
        final mark = await _mark(held, chat, cancel);
        if (_signal(chat, mark) != _signal(chat, node.mark)) {
          await for (final page in readLog(
            (since) => _ask(held, cancel, (c) => c.changes(chat, since)),
            node.mark,
          )) {
            if (page.tooLong) {
              tooLong = true;
              break;
            }
            if (node.sweep) {
              await for (final batch in _between(
                held,
                folder,
                page.files,
                cancel,
              )) {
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
      } on TelegramFailure catch (failure) {
        if (_limitedByIds(failure, folder)) {
          limited = true;
          break;
        }
        if (!_ofChat(failure)) rethrow;
        node.state = 'bad';
        ended.add(folder.scanNode);
        checkpoint(folder);
        continue;
      }
      if (tooLong) {
        walkAgain(folder);
        continue;
      }
      if (covering && node.state == 'ok') {
        if (await retained(key)) {
          certified.add(key);
        } else if (age >= _recheck) {
          // A song is missing here: only a walk can certify the folder.
          walkAgain(folder);
          continue;
        }
      }
      checkpoint(folder);
    }

    // The folders whose walk ended in this run, well or not.
    final walked = <_Folder>[];
    bool byIds(List<_Folder> group) => group.first.node.sweep;
    // Those by ids last: one may take many passes, and a limit ends this one.
    for (final group in [
      if (!limited) ...[
        ...walks.values.where((group) => !byIds(group)),
        ...walks.values.where(byIds),
      ],
    ]) {
      final chat = group.first.chat;
      try {
        // Not `yield*`: its errors would pass this `catch` by.
        await for (final batch in _walk(held, chat, group, cancel)) {
          yield batch;
        }
        // Removed from the chat meanwhile, the walk proves nothing.
        if (chat.kind != TgChatKind.user &&
            (await _ask(held, cancel, (c) => c.channels([chat]))).isEmpty) {
          for (final folder in group) {
            folder.gone = true;
          }
        }
      } on TelegramFailure catch (failure) {
        // Kept as last saved: a later pass goes on from there.
        if (_limitedByIds(failure, group.first)) break;
        if (!_ofChat(failure)) rethrow;
        for (final folder in group) {
          folder.gone = true;
        }
      }
      walked.addAll(group);
    }

    // All at the end: the app applies them only once the whole listing is in.
    // Ended any earlier, a later failure would leave a walk that counts as done
    // and whose removed songs were never marked. Cut short, it is resumed.
    for (final folder in walked) {
      final node = folder.node;
      final emptied = !folder.resumed && folder.listed.isEmpty && node.had;
      final good = !folder.gone && !folder.unanswered && !emptied;
      node
        ..state = good ? 'ok' : 'bad'
        ..owed = folder.resumed
        ..had = node.had || folder.listed.isNotEmpty
        ..at = now();
      // A walk that lists nothing marks nothing either: it may only keep.
      if (good) {
        final whole = !folder.resumed && folder.listed.isNotEmpty;
        if (whole) {
          node
            ..songs = folder.listed.length
            ..removed = 0;
        }
        if (whole || await retained(folder.key)) certified.add(folder.key);
      }
      ended.add(folder.scanNode);
      checkpoint(folder);
    }
    yield ScanBatch(
      nodes: ended,
      cursor: ScanCursor(caps: _caps, folders: cursors),
      completeScope: certified.isEmpty ? null : LibraryFolders(certified),
    );
  }

  /// A walk by ids takes many passes under the limit: the pass ends well, so
  /// that the chats it finished count and their tags are read. A limited read
  /// of the log still fails it.
  static bool _limitedByIds(TelegramFailure failure, _Folder folder) =>
      folder.byIds && failure.kind == TelegramFailureKind.rateLimited;

  /// A failure that ends one chat and leaves the others: the bot no longer sees
  /// it, or an answer about it cannot be read.
  static bool _ofChat(TelegramFailure failure) =>
      failure.kind == TelegramFailureKind.notFound ||
      failure.kind == TelegramFailureKind.protocol;

  /// One walk for the folders of one chat that stand at the same place.
  Stream<ScanBatch> _walk(
    TelegramConnection held,
    TgChatId chat,
    List<_Folder> group,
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
        (since) => _ask(held, cancel, (c) => c.changes(chat, since)),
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

    Future<TgIdPage> ask(List<int> ids) async {
      final page = await _ask(held, cancel, (c) => c.messagesById(chat, ids));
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
      final mark = await _ask(
        held,
        cancel,
        (c) => c.mark(chat.kind == TgChatKind.user ? null : chat),
      );
      final hint = [
        for (final folder in group)
          max(folder.node.top, held.bot.chats[folder.key] ?? 0),
      ].reduce(max);
      high = await findTop(ask, hint);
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
      final page = await ask(ids);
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
    List<_Folder> folders,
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
    _Folder folder,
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
      final page = await _ask(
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

  /// Reading tags takes a whole hundred of messages in one request, shared by
  /// every read that waits for one of them, in whatever order they come.
  @override
  Future<TgFile?> readMessage(
    TelegramConnection held,
    (TgChatId, int) at,
    SourcePriority priority,
    CancelToken cancel,
  ) async {
    // Only tags are read at this priority.
    if (priority != _priority) {
      return super.readMessage(held, at, priority, cancel);
    }
    final (chat, message) = at;
    final block = (chat, ((message - 1) ~/ idBatch + 1) * idBatch);
    final running = held.loading[block] ??= () async {
      try {
        // Others wait for it too, so no caller can cancel it.
        final page = await _ask(
          held,
          CancelToken(),
          (c) => c.messagesById(chat, idsBelow(block.$2)),
        );
        for (final file in page.files) {
          if (file.chat == chat) held.files[(chat, file.message)] = file;
        }
      } finally {
        held.loading.remove(block);
      }
    }()..ignore();
    await abortable(cancel, running);
    // Asked for alone before it is called gone: an answer may lack ids.
    return held.files[at] ??
        await super.readMessage(held, at, priority, cancel);
  }
}
