import 'dart:async';

import 'package:hilody_source_api/hilody_source_api.dart';
import 'package:hilody_source_api/net.dart';
import 'package:hilody_source_api/testing.dart';
import 'package:test/test.dart';

const _songs = {'Pop/a.mp3', 'Pop/b.flac'};

enum _Fault {
  none,
  // checkSource
  directWithoutScan,
  sameObject,
  wrongBrowse,
  searchTrait,
  browsesAnything,
  scanTrait,
  refreshTrait,
  connectFails,
  connectHangs,
  noAccount,
  otherAccount,
  // checkScan
  probeFails,
  outsideFolder,
  leadingSlash,
  emptySegment,
  dotSegment,
  dotDotSegment,
  foreignNode,
  dotDotNode,
  notAudio,
  unexpected,
  missing,
  foreignScope,
  earlyScope,
  noScope,
  listFails,
  listThrows,
  listHangs,
  listForever,
  oneBatch,
  noSongs,
  earlyScopeWhenCancelled,
  otherErrorWhenCancelled,
  endsWhenCancelled,
  // checkFolderBrowse
  levelFails,
  blankName,
  sameFolder,
  songTwice,
  tokenRepeats,
  endlessPages,
  browseMissing,
  cancelIgnored,
  cancelThrows,
  // checkSignOut
  noSignOut,
  signOutThrows,
  cancelledOk,
  cancelledSignsOut,
  signOutFails,
  staysSignedIn,
  unreachableAfter,
}

class _Source implements CloudSource {
  _Source(this.fault);
  final _Fault fault;
  final log = <String>[];
  late final _one = _Provider(this);
  int accounts = 0;

  /// The token of the request that never answers.
  CancelToken? hung;

  @override
  String get kind => 'memory';

  @override
  CloudSourceTraits get traits => CloudSourceTraits(
    browseView: CloudBrowseView.folder,
    savesCollections: false,
    scansIntoLibrary: fault != _Fault.directWithoutScan,
    hasFileNames: true,
    refreshesSongs: fault == _Fault.refreshTrait,
    loginInKeyring: true,
    songsDirectlyInFolder: true,
    searchesOpenFolder: fault == _Fault.searchTrait,
  );

  @override
  Result<String, SourceAddressError> normalizeRoot(String input) =>
      const Ok('');

  @override
  bool sameServer(String rootA, String rootB) => true;

  @override
  StorageProvider open(CloudOpenRequest request) {
    if (fault == _Fault.sameObject) return _one;
    if (fault == _Fault.scanTrait) return _Plain();
    return _Provider(this);
  }

  @override
  Object? browse(StorageProvider provider, String accountUid) {
    if (fault == _Fault.wrongBrowse) return Object();
    final own = provider is _Provider || provider is _Plain;
    return own || fault == _Fault.browsesAnything ? _Browse(fault) : null;
  }
}

/// A provider with none of the optional interfaces.
class _Plain implements StorageProvider {
  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

class _Provider
    implements
        StorageProvider,
        RemoteScanProvider,
        SignOutProvider,
        ClosableProvider {
  _Provider(this.source);
  final _Source source;
  bool signedOut = false;

  _Fault get fault => source.fault;

  @override
  Future<Result<ConnectionResult, SourceError>> connect({
    required CancelToken cancel,
  }) async {
    if (fault == _Fault.connectHangs) {
      source.hung = cancel;
      await Completer<void>().future;
    }
    if (fault == _Fault.connectFails) {
      return const Err(SourceError(SourceErrorKind.unreachable));
    }
    if (signedOut) {
      return Err(
        SourceError(
          fault == _Fault.unreachableAfter
              ? SourceErrorKind.unreachable
              : SourceErrorKind.authFailed,
        ),
      );
    }
    source.accounts++;
    return Ok(
      ConnectionResult(
        auth: const {},
        account: switch (fault) {
          _Fault.noAccount => null,
          _Fault.otherAccount => 'user ${source.accounts}',
          _ => 'user',
        },
      ),
    );
  }

  @override
  void beginScan(ScanCapabilities? stored, {required bool full}) =>
      source.log.add('beginScan');

  @override
  Future<Result<ScanProbe, SourceError>> probe(
    String folderKey, {
    required CancelToken cancel,
  }) async {
    source.log.add('probe $folderKey');
    if (fault == _Fault.probeFails) {
      return const Err(SourceError(SourceErrorKind.notFound));
    }
    return const Ok(
      ScanProbe(
        caps: ScanCapabilities(
          listingMode: ListingMode.propfindDepth1,
          changeSignal: ChangeSignal.none,
          moveKey: MoveKey.none,
          childCounts: false,
          gzip: false,
          rangeReads: true,
        ),
      ),
    );
  }

  static ScanBatch _batch(
    List<String> locators, [
    List<String>? scope,
    List<String> nodes = const [],
  ]) => ScanBatch(
    nodes: [for (final key in nodes) ScanNode(key: key, gen: 0)],
    entries: [for (final at in locators) RemoteEntry(locator: at, name: at)],
    completeScope: scope == null ? null : LibraryFolders(scope),
  );

  /// One song in each of two batches, then the scope.
  @override
  Stream<ScanBatch> listAll(
    LibraryFolders scope, {
    ScanCursor? resume,
    required ScanStateReader state,
    required CancelToken cancel,
  }) async* {
    source.log.add('listAll ${scope.keys.single}');
    if (fault == _Fault.listFails) {
      throw const SourceError(SourceErrorKind.timeout);
    }
    if (fault == _Fault.listThrows) throw const FormatException('bad page');
    if (fault == _Fault.listHangs) await Completer<void>().future;
    while (fault == _Fault.listForever) {
      yield _batch(const []);
    }
    if (fault == _Fault.noSongs) {
      yield _batch(const [], ['Pop']);
      return;
    }
    if (fault == _Fault.oneBatch) {
      yield _batch(_songs.toList(), ['Pop']);
      return;
    }
    yield _batch([
      switch (fault) {
        _Fault.outsideFolder => 'Rock/a.mp3',
        _Fault.leadingSlash => '/Pop/a.mp3',
        _Fault.emptySegment => 'Pop//a.mp3',
        _Fault.dotSegment => 'Pop/./a.mp3',
        _Fault.dotDotSegment => 'Pop/../a.mp3',
        _Fault.notAudio => 'Pop/a.txt',
        _Fault.unexpected => 'Pop/c.mp3',
        _ => 'Pop/a.mp3',
      },
    ], fault == _Fault.earlyScope ? ['Pop'] : null);
    if (cancel.isCancelled) {
      source.log.add('cancelled');
      switch (fault) {
        case _Fault.earlyScopeWhenCancelled:
          yield _batch(const [], ['Pop']);
          return;
        case _Fault.otherErrorWhenCancelled:
          throw const SourceError(SourceErrorKind.unreachable);
        case _Fault.endsWhenCancelled:
          return;
        default:
          throw const SourceError(SourceErrorKind.cancelled);
      }
    }
    if (fault != _Fault.missing) yield _batch(['Pop/b.flac']);
    if (fault == _Fault.noScope) return;
    yield _batch(
      const [],
      ['Pop', if (fault == _Fault.foreignScope) 'Rock'],
      [
        'Pop',
        'Pop/sub',
        if (fault == _Fault.foreignNode) 'Rock',
        if (fault == _Fault.dotDotNode) 'Pop/..',
      ],
    );
  }

  @override
  Future<Result<void, SourceError>> signOut({
    required CancelToken cancel,
  }) async {
    if (fault == _Fault.signOutThrows) {
      throw const SourceError(SourceErrorKind.cancelled);
    }
    if (cancel.isCancelled) {
      if (fault == _Fault.cancelledSignsOut) signedOut = true;
      return fault == _Fault.cancelledOk
          ? const Ok(null)
          : const Err(SourceError(SourceErrorKind.cancelled));
    }
    if (fault == _Fault.signOutFails) {
      return const Err(SourceError(SourceErrorKind.unreachable));
    }
    if (fault != _Fault.staysSignedIn) signedOut = true;
    return const Ok(null);
  }

  @override
  Future<void> close() async => source.log.add('close');

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

/// The root holds one folder; the folder holds one song on each of two pages.
class _Browse implements FolderCloudBrowse {
  _Browse(this.fault);
  final _Fault fault;

  @override
  Future<Result<FolderBrowsePage, SourceError>> level(
    String? folderId, {
    String? pageToken,
    required CancelToken cancel,
  }) async {
    if (cancel.isCancelled && fault != _Fault.cancelIgnored) {
      const error = SourceError(SourceErrorKind.cancelled);
      if (fault == _Fault.cancelThrows) throw error;
      return const Err(error);
    }
    if (fault == _Fault.levelFails) {
      return const Err(SourceError(SourceErrorKind.protocol));
    }
    if (folderId == null) {
      return Ok(
        FolderBrowsePage(
          folders: [
            CloudFolder(
              id: 'Pop',
              name: fault == _Fault.blankName ? ' ' : 'Pop',
            ),
            if (fault == _Fault.sameFolder)
              const CloudFolder(id: 'Pop', name: 'Pop again'),
          ],
          files: const [],
        ),
      );
    }
    final second = pageToken != null;
    final locator = !second || fault == _Fault.songTwice
        ? 'Pop/a.mp3'
        : 'Pop/b.flac';
    final empty =
        fault == _Fault.endlessPages ||
        second &&
            (fault == _Fault.tokenRepeats || fault == _Fault.browseMissing);
    return Ok(
      FolderBrowsePage(
        folders: const [],
        files: [
          if (!empty)
            CloudSongItem(accountUid: 'uid', locator: locator, relPath: ''),
        ],
        nextPageToken: switch (fault) {
          _Fault.endlessPages => '${pageToken ?? ''}+',
          _Fault.tokenRepeats => 'next',
          _ => second ? null : 'next',
        },
      ),
    );
  }

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

Matcher _names(String rule) => throwsA(
  isA<StateError>().having((e) => e.message, 'message', contains(rule)),
);

void main() {
  late SourceHttpClient http;
  setUp(() {
    http = SourceHttpClient();
    addTearDown(http.close);
  });

  Future<void> source(_Source s) =>
      checkSource(s, CloudOpenRequest(http: http));
  Future<void> scan(_Source s) => checkScan(() => _Provider(s), 'Pop', _songs);
  Future<void> browse(_Fault fault) =>
      checkFolderBrowse(_Browse(fault), 'Pop', _songs);
  Future<void> signOut(_Fault fault) => checkSignOut(
    fault == _Fault.noSignOut ? _Plain() : _Provider(_Source(fault)),
  );

  test('a source that keeps the rules passes, and is closed', () async {
    final s = _Source(_Fault.none);
    await source(s);
    expect(s.log, ['close', 'close']);
  });

  test('a scan is run in the order of the app, then cancelled', () async {
    final s = _Source(_Fault.none);
    await scan(s);
    const pass = ['beginScan', 'probe Pop', 'listAll Pop'];
    expect(s.log, [...pass, 'close', ...pass, 'cancelled', 'close']);
  });

  test('a cancelled scan may just end', () async {
    await scan(_Source(_Fault.endsWhenCancelled));
  });

  test('a folder browse and a sign-out that keep the rules pass', () async {
    await browse(_Fault.none);
    await signOut(_Fault.none);
  });

  for (final (fault, rule) in [
    (_Fault.directWithoutScan, 'songsDirectlyInFolder needs'),
    (_Fault.sameObject, 'a new object on every call'),
    (_Fault.wrongBrowse, 'does not match browseView folder'),
    (_Fault.searchTrait, 'searchesOpenFolder goes with FolderScopedSearch'),
    (_Fault.browsesAnything, 'a provider of another source'),
    (_Fault.scanTrait, 'goes with RemoteScanProvider'),
    (_Fault.refreshTrait, 'goes with SongRefreshProvider'),
    (_Fault.connectFails, 'connect answers Ok'),
    (_Fault.noAccount, 'connect names account'),
    (_Fault.otherAccount, 'the same account every time'),
  ]) {
    test('checkSource names ${fault.name}', () async {
      await expectLater(source(_Source(fault)), _names(rule));
    });
  }

  for (final (fault, rule) in [
    (_Fault.probeFails, 'probe answers Ok'),
    (_Fault.outsideFolder, '"Rock/a.mp3" is not a plain path below "Pop"'),
    (_Fault.emptySegment, '"Pop//a.mp3" is not a plain path'),
    (_Fault.dotSegment, '"Pop/./a.mp3" is not a plain path'),
    (_Fault.dotDotSegment, '"Pop/../a.mp3" is not a plain path'),
    (_Fault.foreignNode, 'node "Rock" is neither'),
    (_Fault.dotDotNode, 'node "Pop/.." is neither'),
    (_Fault.notAudio, 'has no audio extension'),
    (_Fault.unexpected, 'is not an expected song'),
    (_Fault.missing, 'came before every song was listed'),
    (_Fault.foreignScope, 'only the folders asked for'),
    (_Fault.earlyScope, 'scan: completeScope came before every song'),
    (_Fault.noScope, 'completeScope never held "Pop"'),
    (_Fault.listFails, 'ended with SourceError timeout'),
    (_Fault.listThrows, 'listAll threw FormatException'),
    (_Fault.listForever, 'more than 10000 batches'),
    (_Fault.oneBatch, 'cancelled scan: the songs must come in more than one'),
    (_Fault.earlyScopeWhenCancelled, 'cancelled scan: completeScope came'),
    (_Fault.otherErrorWhenCancelled, 'ended with SourceError unreachable'),
  ]) {
    test('checkScan names ${fault.name}', () async {
      await expectLater(scan(_Source(fault)), _names(rule));
    });
  }

  test('checkScan names a leading slash, in the root folder too', () async {
    await expectLater(
      checkScan(() => _Provider(_Source(_Fault.leadingSlash)), '', _songs),
      _names('"/Pop/a.mp3" is not a plain path'),
    );
  });

  test('checkScan names a provider that cannot scan', () async {
    await expectLater(
      checkScan(_Plain.new, 'Pop', _songs),
      _names('not a RemoteScanProvider'),
    );
  });

  test('checkScan names a scan with nothing to cancel', () async {
    await expectLater(
      checkScan(() => _Provider(_Source(_Fault.noSongs)), 'Pop', const {}),
      _names('cancelled scan: the songs must come in more than one'),
    );
  });

  test('checkScan names a song that was never listed', () async {
    await expectLater(
      checkScan(() => _Provider(_Source(_Fault.noScope)), 'Pop', {
        ..._songs,
        'Pop/c.mp3',
      }),
      _names('songs not listed: {Pop/c.mp3}'),
    );
  });

  // Every timer fires at once, the limit of the check too.
  Future<void> atOnce(Future<void> Function() check) => runZoned(
    check,
    zoneSpecification: ZoneSpecification(
      createTimer: (self, parent, zone, delay, run) =>
          parent.createTimer(zone, Duration.zero, run),
    ),
  );

  test('a listing that never ends is given up', () async {
    await expectLater(
      atOnce(() => scan(_Source(_Fault.listHangs))),
      _names('listAll: no end in 10 seconds'),
    );
  }, timeout: const Timeout(Duration(seconds: 5)));

  test('a request that is given up is cancelled', () async {
    final s = _Source(_Fault.connectHangs);
    await expectLater(
      atOnce(() => source(s)),
      _names('connect: no end in 10 seconds'),
    );
    expect(s.hung!.isCancelled, isTrue);
  }, timeout: const Timeout(Duration(seconds: 5)));

  for (final (fault, rule) in [
    (_Fault.levelFails, 'level answers Ok'),
    (_Fault.blankName, 'a folder name is blank'),
    (_Fault.sameFolder, 'folder id "Pop" is listed twice'),
    (_Fault.songTwice, '"Pop/a.mp3" is listed twice'),
    (_Fault.tokenRepeats, 'page token "next" repeats'),
    (_Fault.endlessPages, 'more than 100 pages'),
    (_Fault.browseMissing, 'songs of "Pop" are {Pop/a.mp3}'),
    (_Fault.cancelIgnored, 'answers Err cancelled'),
    (_Fault.cancelThrows, 'a cancelled level threw SourceError'),
  ]) {
    test('checkFolderBrowse names ${fault.name}', () async {
      await expectLater(browse(fault), _names(rule));
    });
  }

  for (final (fault, rule) in [
    (_Fault.noSignOut, 'not a SignOutProvider'),
    (_Fault.signOutThrows, 'signOut threw SourceError'),
    (_Fault.cancelledOk, 'a cancelled signOut answers Err'),
    (_Fault.cancelledSignsOut, 'keeps the session'),
    (_Fault.signOutFails, 'signOut answers Ok'),
    (_Fault.staysSignedIn, 'connect after signOut'),
    (_Fault.unreachableAfter, 'connect after signOut'),
  ]) {
    test('checkSignOut names ${fault.name}', () async {
      await expectLater(signOut(fault), _names(rule));
    });
  }
}
