/// The scan of an account: each chat is walked through the two searches that
/// hold songs, then followed by what is newer than the walk.
library;

import 'dart:convert';
import 'dart:math';

import 'package:hilody_source_api/hilody_source_api.dart';

import 'connection_pool.dart';
import 'file_name.dart';
import 'locator.dart';
import 'scan_pass.dart';
import 'telegram_client.dart';
import 'telegram_provider.dart';

/// Chats in one request for marks.
const _peers = 100;

/// What one search answered so far in a read: kept, a read goes on from it.
final class _Tally {
  _Tally();

  /// Null for the newest message.
  int? before;
  bool done = false;

  /// Messages received above the floor of the read, songs or not.
  int raw = 0;

  /// The total the first answer gave.
  int? count;

  /// A total that is a guess, or a message without content.
  bool doubtful = false;
  int newest = 0;

  /// Takes a page of a read that ends at [floor].
  void add(TgFilterPage page, int floor) {
    count ??= page.count;
    doubtful |= page.inexact || page.empty;
    if (page.ids.isEmpty) {
      done = true;
      return;
    }
    final low = page.ids.reduce(min);
    // Counted twice, it would make up for one that is missing. A page that does
    // not go down would be asked for again and again.
    if (before != null && page.ids.reduce(max) >= before!) {
      throw const TelegramFailure(TelegramFailureKind.protocol);
    }
    before = low;
    newest = max(newest, page.ids.reduce(max));
    raw += {
      for (final id in page.ids)
        if (id > floor) id,
    }.length;
    // Ids start at 1.
    done = low <= floor + 1;
  }

  List<Object?> toJson() => [before, done, raw, count, doubtful, newest];

  static _Tally fromJson(Object? json) {
    final [before, done, raw, count, doubtful, newest] = json! as List;
    return _Tally()
      ..before = before as int?
      ..done = done as bool
      ..raw = raw as int
      ..count = count as int?
      ..doubtful = doubtful as bool
      ..newest = newest as int;
  }
}

final class AccountNode extends ChatNode {
  AccountNode(super.at);

  /// The mark its songs are current to, and the one taken when the running
  /// read began.
  String mark = '', next = '';

  /// Per search: the newest message known and the total then.
  List<int> top = [0, 0], total = [0, 0];

  /// The running read: a walk while [state] is `walk`, else of what is newer.
  List<_Tally>? _reads;

  /// Ends a read that met an answer nobody can read: a later pass would stop at
  /// it again and never see a newer song. What it had not reached waits for the
  /// next walk.
  void giveUp() {
    for (final (i, tally) in (_reads ?? const <_Tally>[]).indexed) {
      if (tally.newest <= top[i]) continue;
      top[i] = tally.newest;
      total[i] = tally.count!;
    }
    _reads = null;
  }

  static AccountNode? decode(String text) {
    try {
      final json = jsonDecode(text) as Map<String, Object?>;
      final reads = json['r'] as List?;
      return AccountNode(
          DateTime.fromMillisecondsSinceEpoch(json['at']! as int),
        )
        ..state = json['s']! as String
        ..mark = json['m']! as String
        ..next = json['n']! as String
        ..top = (json['top']! as List).cast<int>().toList()
        ..total = (json['total']! as List).cast<int>().toList()
        ..had = json['had']! as bool
        ..pending = json['pending']! as bool
        ..owed = json['owed']! as bool
        .._reads = reads?.map(_Tally.fromJson).toList();
    } catch (_) {
      // Walked again.
      return null;
    }
  }

  @override
  String encode() => jsonEncode({
    'at': at.millisecondsSinceEpoch,
    's': state,
    'm': mark,
    'n': next,
    'top': top,
    'total': total,
    'had': had,
    'pending': pending,
    'owed': owed,
    'r': _reads?.map((tally) => tally.toJson()).toList(),
  });
}

final class AccountFolder extends ChatFolder<AccountNode> {
  AccountFolder(super.key, super.chat, super.node);

  bool _listed = false;

  @override
  bool get listedAny => _listed;

  @override
  String get signal => node.mark;
}

base mixin AccountScan
    on TelegramProvider, ChatScan<AccountNode, AccountFolder> {
  /// The mark of each chat, and the chats whose mark could not be had: asked
  /// once a pass.
  final _signals = <TgChatId, String>{};
  final _spoiled = <TgChatId, TelegramFailure>{};
  final _asked = <TgChatId>{};

  /// The user id of the account.
  Future<int> me(
    TelegramConnection held,
    SourcePriority priority,
    CancelToken cancel,
  );

  Future<void> listChats(
    TelegramConnection held,
    SourcePriority priority,
    CancelToken cancel,
  );

  @override
  void beginScan(ScanCapabilities? stored, {required bool full}) {
    _signals.clear();
    _spoiled.clear();
    _asked.clear();
  }

  /// Whether the chat list was lately read for [chat] in vain. A scan then does
  /// not read it again; whoever opens or picks the chat does.
  bool _unopenedLately(TelegramConnection held, TgChatId chat) {
    final at = held.memory.unopened[chat];
    if (at == null) return false;
    final age = now().difference(at);
    return !age.isNegative && age < recheck;
  }

  /// A private chat other than Saved Messages, a bot among them, and a topic.
  @override
  bool unreadChat(TelegramConnection held, TgChatId chat, int? topic) =>
      topic != null ||
      chat.kind == TgChatKind.user && chat.id != held.account.me;

  @override
  Future<Result<ScanProbe, SourceError>> probe(
    String folderKey, {
    required CancelToken cancel,
  }) => TelegramProvider.result(() async {
    final parsed = parseFolderKey(folderKey);
    if (parsed == null) throw const SourceError(SourceErrorKind.protocol);
    final (chat, topic) = parsed;
    final held = await abortable(cancel, connection());
    await me(held, scanPriority, cancel);
    if (unreadChat(held, chat, topic)) {
      return const ScanProbe(caps: scanCaps, rootEtag: unreadSignal);
    }
    // A chat scanned for the first time joins the Library's: its access hash is
    // kept from now on.
    if (chat.kind == TgChatKind.channel &&
        !held.account.chats.containsKey(folderKey) &&
        !held.hashes.containsKey(chat) &&
        !_unopenedLately(held, chat)) {
      await listChats(held, scanPriority, cancel);
      if (!held.hashes.containsKey(chat)) held.memory.unopened[chat] = now();
    }
    final hash = chat.kind == TgChatKind.channel
        ? held.account.chats[folderKey] ?? held.hashes[chat]
        : 0;
    if (hash != null) {
      held.editAccount((account) => account.withChat(folderKey, hash));
    }
    try {
      return ScanProbe(
        caps: scanCaps,
        rootEtag: await _signal(held, chat, cancel),
      );
    } on TelegramFailure catch (failure) {
      // Gone: the app waits for a second pass before it believes it.
      if (failure.kind == TelegramFailureKind.notFound || !ofChat(failure)) {
        rethrow;
      }
      return const ScanProbe(caps: scanCaps, rootEtag: owingSignal);
    }
  });

  /// Told by its mark, asked for all of the Library in one request. A chat left
  /// out of it is told by its newest message and totals.
  Future<String> _signal(
    TelegramConnection held,
    TgChatId chat,
    CancelToken cancel,
  ) async {
    if (!_asked.contains(chat)) await _askMarks(held, chat, cancel);
    if (_spoiled[chat] case final failure?) throw failure;
    if (_signals[chat] case final signal?) return signal;
    try {
      var newest = 0;
      final counts = <int>[];
      for (final filter in TgFilter.values) {
        final page = await ask(
          held,
          cancel,
          (c) => c.files(chat, filter, limit: 1),
        );
        newest = page.ids.fold(newest, max);
        counts.add(page.count);
      }
      return _signals[chat] = 't$newest.${counts.join('.')}';
    } on TelegramFailure catch (failure) {
      if (ofChat(failure)) _spoiled[chat] = failure;
      rethrow;
    }
  }

  /// A chat that failed the last time is asked alone, so that it does not have
  /// the others halved again. A batch one chat spoils is halved until that chat
  /// is alone.
  Future<void> _askMarks(
    TelegramConnection held,
    TgChatId chat,
    CancelToken cancel,
  ) async {
    final wanted = {
      chat,
      ...held.account.library,
    }.where((c) => !unreadChat(held, c, null)).toSet().difference(_asked);
    final memory = held.memory;
    var alone = wanted.intersection(memory.alone);
    // Most of them: more likely a fault that was not theirs, and has passed.
    if (alone.length * 2 > wanted.length) alone = {};
    final others = [...wanted.difference(alone)];
    final batches = [
      for (var i = 0; i < others.length; i += _peers)
        others.sublist(i, min(i + _peers, others.length)),
      for (final one in alone) [one],
    ];
    while (batches.isNotEmpty) {
      final batch = batches.removeLast();
      Future<Map<TgChatId, int>> marks(TelegramClient client) =>
          client.marks(batch);
      // [ask] reads the chat list for a chat that is unknown.
      final quiet = batch.any((c) => _unopenedLately(held, c));
      try {
        final found = await (quiet
            ? held.call(scanPriority, cancel, marks, paced: true)
            : ask(held, cancel, marks));
        for (final MapEntry(:key, :value) in found.entries) {
          _signals[key] = key.kind == TgChatKind.channel
              ? 'p$value'
              : 'm$value';
        }
        _asked.addAll(batch);
        memory.alone.removeAll(batch);
      } on TelegramFailure catch (failure) {
        if (!ofChat(failure)) rethrow;
        if (batch.length == 1) {
          _spoiled[batch.single] = failure;
          _asked.add(batch.single);
          memory.alone.add(batch.single);
          if (failure.kind == TelegramFailureKind.chatUnknown && !quiet) {
            memory.unopened[batch.single] = now();
          }
        } else if (batch.any(memory.alone.contains)) {
          // It was theirs after all.
          final rest = [...batch.where((c) => !memory.alone.contains(c))];
          batches.addAll([
            if (rest.isNotEmpty) rest,
            for (final one in batch.where(memory.alone.contains)) [one],
          ]);
        } else {
          final half = batch.length ~/ 2;
          batches.addAll([batch.sublist(0, half), batch.sublist(half)]);
        }
      }
    }
  }

  @override
  AccountNode? decodeNode(String text) => AccountNode.decode(text);

  @override
  AccountFolder folderFor(
    String key,
    TgChatId chat,
    int? topic,
    AccountNode? node,
  ) => AccountFolder(key, chat, node ?? AccountNode(now()));

  @override
  void renew(AccountFolder folder) => folder.node = AccountNode(now())
    ..had = folder.node.had
    ..top = folder.node.top
    ..total = folder.node.total;

  @override
  Object walkGroup(AccountFolder folder) => folder.key;

  /// One that was cut short is likely to be cut again.
  @override
  bool longWalk(AccountFolder folder) => folder.resumed;

  @override
  bool endsQuietly(AccountFolder folder) => true;

  @override
  Future<List<TgFile>> readBlock(
    TelegramClient client,
    TgChatId chat,
    int top,
  ) => client.filesBefore(chat, top);

  /// Reads what is newer than the songs listed. A total that does not add up
  /// means a removed song: the chat then owes a walk.
  @override
  Stream<ScanBatch> catchUp(
    TelegramConnection held,
    AccountFolder folder,
    CancelToken cancel,
  ) async* {
    final node = folder.node;
    if (node._reads == null) {
      final signal = await _signal(held, folder.chat, cancel);
      if (signal == node.mark) return;
      node
        ..next = signal
        .._reads = [_Tally(), _Tally()];
    }
    try {
      await for (final batch in _read(held, folder, node.top, cancel)) {
        yield batch;
      }
    } on TelegramFailure catch (failure) {
      if (ofChat(failure)) node.giveUp();
      rethrow;
    }
    final reads = node._reads!;
    node.pending |= [0, 1].any(
      (i) =>
          reads[i].doubtful || node.total[i] + reads[i].raw != reads[i].count,
    );
    node
      ..top = [for (var i = 0; i < 2; i++) max(node.top[i], reads[i].newest)]
      ..total = [for (final tally in reads) tally.count!]
      ..mark = node.next
      ..had = node.had || folder.listedAny
      .._reads = null;
    yield ScanBatch(nodes: [folder.scanNode]);
  }

  @override
  Stream<ScanBatch> walkChats(
    TelegramConnection held,
    List<AccountFolder> group,
    CancelToken cancel,
  ) async* {
    final folder = group.single;
    final node = folder.node;
    if (node._reads == null) {
      // Taken before the walk, so that nothing posted during it is lost.
      node
        ..next = await _signal(held, folder.chat, cancel)
        .._reads = [_Tally(), _Tally()];
    }
    try {
      await for (final batch in _read(held, folder, const [0, 0], cancel)) {
        yield batch;
      }
    } on TelegramFailure catch (failure) {
      if (ofChat(failure)) node.giveUp();
      rethrow;
    }
    final reads = node._reads!;
    // Every message the server counts must be here. A search that held messages
    // and now holds none is believed at the next walk.
    folder.unanswered = [0, 1].any(
      (i) =>
          reads[i].doubtful ||
          reads[i].raw != reads[i].count ||
          reads[i].raw == 0 && node.total[i] > 0,
    );
    if (!folder.resumed && !folder.unanswered) {
      // A file that became music after the first search had passed it is under
      // neither of the two.
      final music = reads[TgFilter.music.index];
      final now = await ask(
        held,
        cancel,
        (c) => c.files(folder.chat, TgFilter.music),
      );
      final newer = now.ids.where((id) => id > music.newest).length;
      folder.unanswered = now.count != music.raw + newer;
      yield ScanBatch(entries: _songs(held, folder, now.files));
    }
    node
      ..top = [for (final tally in reads) tally.newest]
      ..total = [for (final tally in reads) tally.count!]
      ..mark = node.next
      .._reads = null;
  }

  /// Both searches down to [floor], 100 messages a request. A short page does
  /// not end one.
  Stream<ScanBatch> _read(
    TelegramConnection held,
    AccountFolder folder,
    List<int> floor,
    CancelToken cancel,
  ) async* {
    final node = folder.node;
    final chat = folder.chat;
    for (final filter in TgFilter.values) {
      final tally = node._reads![filter.index];
      while (!tally.done) {
        Future<TgFilterPage> page() => ask(
          held,
          cancel,
          (c) => c.files(chat, filter, before: tally.before),
        );
        var found = await page();
        // The server may answer with nothing for a while: asked once more. A
        // walk cannot know that there were no messages.
        if (found.ids.isEmpty &&
            tally.before == null &&
            (node.state == 'walk' || node.total[filter.index] > 0)) {
          found = await page();
        }
        tally.add(found, floor[filter.index]);
        final entries = _songs(held, folder, found.files);
        node.had |= folder.listedAny;
        yield ScanBatch(entries: entries, nodes: [folder.scanNode]);
      }
    }
  }

  List<RemoteEntry> _songs(
    TelegramConnection held,
    AccountFolder folder,
    List<TgFile> files,
  ) {
    final entries = <RemoteEntry>[];
    for (final file in files) {
      if (file.chat != folder.chat) continue;
      // Read again for its tags, 100 at a time: a large chat is not held in
      // memory, and a replaced file is not read from it.
      held.files.remove((folder.chat, file.message));
      final name = songName(file);
      if (name == null) continue;
      folder._listed = true;
      entries.add(
        remoteEntry(file, buildLocator(folder.key, file.message, name)),
      );
    }
    return entries;
  }
}
