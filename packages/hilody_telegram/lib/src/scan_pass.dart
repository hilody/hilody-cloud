/// What the scans of the two sources share: where each chat stands, when it is
/// walked again, what a pass may certify, and the reading of messages for tags.
///
/// A listing may certify a folder, which lets the app mark every unlisted song
/// of it as lost, only after a walk that listed it from the start in this very
/// run. Otherwise a folder is certified only when the app confirms it keeps
/// every song of it (`retainPresentTree`), which marks nothing.
library;

import 'package:hilody_source_api/hilody_source_api.dart';

import 'connection_pool.dart';
import 'failure_mapping.dart';
import 'locator.dart';
import 'telegram_client.dart';
import 'telegram_provider.dart';

/// Messages in one request.
const idBatch = 100;

const scanPriority = SourcePriority.scan;

const scanCaps = ScanCapabilities(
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
const recheck = Duration(hours: 6);

/// The root signal of a folder that owes a walk: it equals no mark, so every
/// pass looks at it again.
const owingSignal = '!';

/// The root signal of a chat that is never read.
const unreadSignal = 'unread';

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

/// What browsing says about [file].
CloudSongItem songItem(String accountUid, TgFile file, String locator) =>
    CloudSongItem(
      accountUid: accountUid,
      locator: locator,
      relPath: '',
      // As a scan has it, so that the two name one song.
      revision: encodeRemoteRevision(remoteEntry(file, locator)),
      sizeBytes: file.size,
      sidecarsListed: true,
      listedTitle: _said(file.title),
      listedArtist: _said(file.performer),
      listedDuration: file.duration == Duration.zero ? null : file.duration,
      listedCover: !file.restricted,
    );

String? _said(String? text) =>
    text == null || text.trim().isEmpty ? null : text;

/// Where the scan of one folder stands: the text of its scan node.
abstract base class ChatNode {
  ChatNode(this.at);

  /// When the last walk ended, or when the running one started.
  DateTime at;

  /// `walk`: not ended. `ok`. `bad`: ended with no right to certify.
  String state = 'walk';

  /// It has held a song.
  bool had = false;

  /// A song is known to have been removed.
  bool pending = false;

  /// The last walk was resumed: it could not tell what had been removed.
  bool owed = false;

  bool get flagged => pending || owed || state == 'bad';

  String encode();
}

/// One library folder of a pass.
abstract base class ChatFolder<N extends ChatNode> {
  ChatFolder(this.key, this.chat, this.node);

  final String key;
  final TgChatId chat;
  N node;

  /// This walk began in an earlier run: what it listed then is not listed now.
  bool resumed = false;
  bool gone = false;

  /// The walk did not get everything it asked for.
  bool unanswered = false;

  /// What changed cannot be followed: the chat is walked instead.
  bool again = false;

  /// The walk of this run listed a song.
  bool get listedAny;

  /// The root signal of the place its songs are current to.
  String get signal;

  ScanNode get scanNode => ScanNode(key: key, gen: 0, etag: node.encode());
}

base mixin ChatScan<N extends ChatNode, F extends ChatFolder<N>>
    on TelegramProvider
    implements RemoteScanProvider, RangeReadProvider {
  DateTime Function() get now;

  /// A chat whose folder is kept as it is and never read.
  bool unreadChat(TelegramConnection held, TgChatId chat, int? topic);

  /// Null when [text] cannot be read: the folder is walked again.
  N? decodeNode(String text);

  /// Without [node], a folder that was never walked.
  F folderFor(String key, TgChatId chat, int? topic, N? node);

  /// Gives [folder] the node of a new walk.
  void renew(F folder);

  /// Folders that are equal here share one walk.
  Object walkGroup(F folder);

  /// A walk that may take many passes: walked after the others.
  bool longWalk(F folder);

  /// A rate limit here keeps what was read, so the pass may end well.
  bool endsQuietly(F folder);

  /// Reads what changed since the folder was last listed.
  Stream<ScanBatch> catchUp(
    TelegramConnection held,
    F folder,
    CancelToken cancel,
  );

  Stream<ScanBatch> walkChats(
    TelegramConnection held,
    List<F> group,
    CancelToken cancel,
  );

  /// The walk of [folder] listed all of it in this run.
  void walkedWhole(F folder) {}

  /// The documents among the [idBatch] message ids ending at [top].
  Future<List<TgFile>> readBlock(TelegramClient client, TgChatId chat, int top);

  @override
  Future<ScanCapabilities> capabilities(
    CancelToken cancel, {
    ScanCapabilities? stored,
  }) async => scanCaps;

  Future<T> ask<T>(
    TelegramConnection held,
    CancelToken cancel,
    Future<T> Function(TelegramClient client) request,
  ) => onChat(held, scanPriority, cancel, request, paced: true);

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

  /// Before the folders of a pass are read.
  void beginPass(TelegramConnection held) {}

  /// With [covering], the app expects every folder certified or left without a
  /// checkpoint; without it, only walked folders are certified.
  Stream<ScanBatch> _scan(
    LibraryFolders scope,
    ScanStateReader state,
    CancelToken cancel, {
    required bool covering,
  }) async* {
    final held = await abortable(cancel, connection());
    beginPass(held);
    final certified = <String>{};
    final cursors = <String, FolderCursor>{};
    final ended = <ScanNode>[];
    final walks = <Object, List<F>>{};
    // A walk ran into the limit: no more listing in this pass.
    var limited = false;

    Future<bool> retained(String key) async =>
        state is ScanBranchState && await state.retainPresentTree(key, 0);

    void checkpoint(F folder) => cursors[folder.key] = FolderCursor(
      rootEtag: folder.node.flagged ? owingSignal : folder.signal,
      gen: 0,
      fullAt: folder.node.at,
    );

    // Folders of one chat at one place share the requests.
    void walk(F folder) => (walks[walkGroup(folder)] ??= []).add(folder);

    void walkAgain(F folder) {
      renew(folder);
      walk(folder);
    }

    /// Kept as last saved: a later pass goes on from there.
    bool limitHit(TelegramFailure failure, F folder) =>
        failure.kind == TelegramFailureKind.rateLimited && endsQuietly(folder);

    for (final key in scope.keys) {
      final parsed = parseFolderKey(key);
      if (parsed == null) continue;
      final (chat, topic) = parsed;
      if (unreadChat(held, chat, topic)) {
        // Its songs stay as they are.
        if (covering && await retained(key)) certified.add(key);
        cursors[key] = FolderCursor(
          rootEtag: unreadSignal,
          gen: 0,
          fullAt: now(),
        );
        continue;
      }
      final text = (await state.readNode(key))?.etag;
      final node = text == null ? null : decodeNode(text);
      final folder = folderFor(key, chat, topic, node);
      if (node == null) {
        walk(folder);
        continue;
      }
      if (node.state == 'walk') {
        walk(folder..resumed = true);
        continue;
      }
      final age = now().difference(node.at);
      if (age.isNegative || age >= (node.flagged ? recheck : _fresh)) {
        walkAgain(folder);
        continue;
      }
      try {
        // Not `yield*`: its errors would pass this `catch` by.
        await for (final batch in catchUp(held, folder, cancel)) {
          yield batch;
        }
      } on TelegramFailure catch (failure) {
        if (limitHit(failure, folder)) {
          limited = true;
          break;
        }
        if (!ofChat(failure)) rethrow;
        folder.node.state = 'bad';
        ended.add(folder.scanNode);
        checkpoint(folder);
        continue;
      }
      if (folder.again) {
        walkAgain(folder);
        continue;
      }
      if (covering && folder.node.state == 'ok') {
        if (await retained(key)) {
          certified.add(key);
        } else if (age >= recheck) {
          // A song is missing here: only a walk can certify the folder.
          walkAgain(folder);
          continue;
        }
      }
      checkpoint(folder);
    }

    // The folders whose walk ended in this run, well or not.
    final walked = <F>[];
    bool long(List<F> group) => longWalk(group.first);
    // The long ones last: one may take many passes, and a limit ends this one.
    for (final group in [
      if (!limited) ...[
        ...walks.values.where((group) => !long(group)),
        ...walks.values.where(long),
      ],
    ]) {
      try {
        await for (final batch in walkChats(held, group, cancel)) {
          yield batch;
        }
      } on TelegramFailure catch (failure) {
        if (limitHit(failure, group.first)) break;
        if (!ofChat(failure)) rethrow;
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
      final emptied = !folder.resumed && !folder.listedAny && node.had;
      final good = !folder.gone && !folder.unanswered && !emptied;
      node
        ..state = good ? 'ok' : 'bad'
        ..owed = folder.resumed
        ..had = node.had || folder.listedAny
        ..at = now();
      // A walk that lists nothing marks nothing either: it may only keep.
      if (good) {
        final whole = !folder.resumed && folder.listedAny;
        if (whole) walkedWhole(folder);
        if (whole || await retained(folder.key)) certified.add(folder.key);
      }
      ended.add(folder.scanNode);
      checkpoint(folder);
    }
    yield ScanBatch(
      nodes: ended,
      cursor: ScanCursor(caps: scanCaps, folders: cursors),
      completeScope: certified.isEmpty ? null : LibraryFolders(certified),
    );
  }

  /// A failure that ends one chat and leaves the others: it cannot be seen, or
  /// an answer about it cannot be read.
  bool ofChat(TelegramFailure failure) =>
      failure.kind == TelegramFailureKind.notFound ||
      failure.kind == TelegramFailureKind.chatUnknown ||
      failure.kind == TelegramFailureKind.protocol;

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
    if (priority != scanPriority) {
      return super.readMessage(held, at, priority, cancel);
    }
    final (chat, message) = at;
    final block = (chat, ((message - 1) ~/ idBatch + 1) * idBatch);
    final running = held.loading[block] ??= () async {
      try {
        // Others wait for it too, so no caller can cancel it.
        final files = await ask(
          held,
          CancelToken(),
          (c) => readBlock(c, chat, block.$2),
        );
        for (final file in files) {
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
