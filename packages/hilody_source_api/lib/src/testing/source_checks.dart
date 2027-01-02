import '../../hilody_source_api.dart';

/// No step of a check waits longer than this.
const _limit = Duration(seconds: 10);
const _maxPages = 100;
const _maxBatches = 10000;

/// [cancel] is the token [future] runs on: cancelled when the step is given up.
Future<T> _within<T>(Future<T> future, String step, [CancelToken? cancel]) =>
    future.timeout(
      _limit,
      onTimeout: () {
        cancel?.cancel();
        throw StateError('$step: no end in ${_limit.inSeconds} seconds');
      },
    );

Future<T> _call<T>(
  String step,
  Future<T> Function(CancelToken cancel) run, [
  CancelToken? token,
]) {
  final cancel = token ?? CancelToken();
  return _within(run(cancel), step, cancel);
}

/// The paths the app accepts in a listing of the folder [key]: no leading `/`,
/// no empty, `.` or `..` segment, and below [key].
bool _inListing(String key, String path) =>
    !path.startsWith('/') &&
    !path.split('/').any((s) => s == '..' || s == '.' || s.isEmpty) &&
    (key.isEmpty || path.startsWith('$key/'));

Future<void> _close(Object provider) async {
  if (provider is ClosableProvider) await _within(provider.close(), 'close');
}

/// Checks what the app takes for granted of any source, and throws a
/// [StateError] that names the broken rule. [request] opens a signed-in
/// account: a `loginInKeyring` source is connected, twice.
Future<void> checkSource(CloudSource source, CloudOpenRequest request) async {
  Never broken(String rule) => throw StateError('source ${source.kind}: $rule');
  final traits = source.traits;
  if (traits.songsDirectlyInFolder && !traits.scansIntoLibrary) {
    broken('songsDirectlyInFolder needs scansIntoLibrary');
  }
  final opened = <StorageProvider>[];
  try {
    opened.add(source.open(request));
    opened.add(source.open(request));
    final [first, second] = opened;
    if (identical(first, second)) {
      broken('open returns a new object on every call');
    }
    final browse = source.browse(first, 'uid');
    final matches = switch (traits.browseView) {
      CloudBrowseView.library => browse is LibraryCloudBrowse,
      CloudBrowseView.folder => browse is FolderCloudBrowse,
    };
    if (!matches) {
      broken('browse does not match browseView ${traits.browseView.name}');
    }
    if (source.browse(_OtherProvider(), 'uid') != null) {
      broken('browse is null for a provider of another source');
    }
    if (traits.searchesOpenFolder && browse is! FolderScopedSearch) {
      broken('searchesOpenFolder goes with FolderScopedSearch');
    }
    if (traits.scansIntoLibrary != (first is RemoteScanProvider)) {
      broken('scansIntoLibrary goes with RemoteScanProvider');
    }
    if (traits.refreshesSongs != (first is SongRefreshProvider)) {
      broken('refreshesSongs goes with SongRefreshProvider');
    }
    if (traits.loginInKeyring) {
      final accounts = <String>[];
      for (final provider in opened) {
        switch (await _call(
          'connect',
          (cancel) => provider.connect(cancel: cancel),
        )) {
          case Err(:final error):
            broken('connect answers Ok, got Err(${error.kind.name})');
          case Ok(:final value):
            accounts.add(
              value.account ?? broken('loginInKeyring: connect names account'),
            );
        }
      }
      if (accounts.first != accounts.last) {
        broken('connect names the same account every time');
      }
    }
  } finally {
    for (final provider in opened.toSet()) {
      await _close(provider);
    }
  }
}

/// Scans [folderKey] twice, each time on a new opening from [open]: to the end,
/// and cancelled after the first songs. [locators] are all the songs below the
/// folder: enough of them to come in more than one batch, or the check fails.
Future<void> checkScan(
  StorageProvider Function() open,
  String folderKey,
  Set<String> locators,
) async {
  await _scan(open(), folderKey, locators, stop: false);
  await _scan(open(), folderKey, locators, stop: true);
}

Future<void> _scan(
  StorageProvider provider,
  String folderKey,
  Set<String> locators, {
  required bool stop,
}) async {
  Never broken(String rule) =>
      throw StateError('${stop ? 'cancelled scan' : 'scan'}: $rule');
  const tooSmall =
      'the songs must come in more than one batch, or nothing is left to '
      'cancel: give the source more songs';
  final cancel = CancelToken();
  try {
    final Object scan = provider;
    if (scan is! RemoteScanProvider) broken('not a RemoteScanProvider');
    // The order the app keeps: see `RemoteScanProvider` and `ProbedScanState`.
    scan.beginScan(null, full: true);
    final probe = await _call(
      'probe',
      (cancel) => scan.probe(folderKey, cancel: cancel),
      cancel,
    );
    if (probe case Err(:final error)) {
      broken('probe answers Ok, got Err(${error.kind.name})');
    }
    final listed = <String>{};
    var complete = false;
    Future<void> read() async {
      var batches = 0;
      await for (final batch in scan.listAll(
        LibraryFolders([folderKey]),
        state: _NoState(),
        cancel: cancel,
      )) {
        // A stream that only runs microtasks never lets the time limit fire.
        if (++batches > _maxBatches) broken('more than $_maxBatches batches');
        for (final RemoteEntry(:locator) in batch.entries) {
          if (!_inListing(folderKey, locator)) {
            broken('"$locator" is not a plain path below "$folderKey"');
          }
          if (!isAudioPath(locator)) {
            broken('"$locator" has no audio extension');
          }
          if (!locators.contains(locator)) {
            broken('"$locator" is not an expected song');
          }
          listed.add(locator);
        }
        for (final ScanNode(:key) in batch.nodes) {
          if (key != folderKey && !_inListing(folderKey, key)) {
            broken('node "$key" is neither "$folderKey" nor a path below it');
          }
        }
        if (batch.completeScope case LibraryFolders(:final keys)) {
          if (keys.any((key) => key != folderKey)) {
            broken('completeScope holds only the folders asked for: $keys');
          }
          if (keys.contains(folderKey)) {
            if (listed.length < locators.length) {
              broken('completeScope came before every song was listed');
            }
            complete = true;
          }
        }
        if (stop && !cancel.isCancelled && listed.isNotEmpty) {
          if (listed.length == locators.length) broken(tooSmall);
          cancel.cancel();
        }
      }
    }

    try {
      await _within(read(), 'listAll', cancel);
    } on SourceError catch (e) {
      if (stop && e.kind == SourceErrorKind.cancelled) return;
      broken('listAll ended with SourceError ${e.kind.name}');
    } on Exception catch (e) {
      broken('listAll threw ${e.runtimeType}');
    }
    if (stop) {
      if (!cancel.isCancelled) broken(tooSmall);
      return;
    }
    final missing = locators.difference(listed);
    if (missing.isNotEmpty) broken('songs not listed: $missing');
    if (!complete) broken('completeScope never held "$folderKey"');
  } finally {
    cancel.cancel();
    await _close(provider);
  }
}

/// Reads every page of the root and of [folderId]. [locators] are the songs
/// directly in that folder; folders below it are not entered.
Future<void> checkFolderBrowse(
  FolderCloudBrowse browse,
  String folderId,
  Set<String> locators,
) async {
  Never broken(String rule) => throw StateError('folder browse: $rule');

  Future<Set<String>> read(String? id) async {
    final songs = <String>{};
    final folders = <String>{};
    final tokens = <String>{};
    String? token;
    for (var page = 0; page < _maxPages; page++) {
      switch (await _call(
        'level',
        (cancel) => browse.level(id, pageToken: token, cancel: cancel),
      )) {
        case Err(:final error):
          broken('level answers Ok, got Err(${error.kind.name})');
        case Ok(:final value):
          for (final folder in value.folders) {
            if (folder.name.trim().isEmpty) broken('a folder name is blank');
            if (!folders.add(folder.id)) {
              broken('folder id "${folder.id}" is listed twice');
            }
          }
          for (final song in value.files) {
            if (!songs.add(song.locator)) {
              broken('"${song.locator}" is listed twice');
            }
          }
          token = value.nextPageToken;
      }
      if (token == null) return songs;
      if (!tokens.add(token)) broken('page token "$token" repeats');
    }
    broken('more than $_maxPages pages');
  }

  await read(null);
  final songs = await read(folderId);
  if (songs.length != locators.length || !songs.containsAll(locators)) {
    broken('songs of "$folderId" are $songs, expected $locators');
  }
  final Result<FolderBrowsePage, SourceError> cancelled;
  try {
    cancelled = await _call(
      'level',
      (cancel) => browse.level(folderId, cancel: cancel),
      CancelToken()..cancel(),
    );
  } on Exception catch (e) {
    broken('a cancelled level threw ${e.runtimeType}');
  }
  if (cancelled case Err(error: SourceError(kind: SourceErrorKind.cancelled))) {
    return;
  }
  broken('a cancelled level answers Err cancelled');
}

/// Signs [provider] out: cancelled first, which keeps the session, then for
/// real. The caller closes [provider].
Future<void> checkSignOut(StorageProvider provider) async {
  Never broken(String rule) => throw StateError('sign-out: $rule');
  final Object session = provider;
  if (session is! SignOutProvider) broken('not a SignOutProvider');

  Future<Result<void, SourceError>> signOut(CancelToken cancel) async {
    try {
      return await _call(
        'signOut',
        (cancel) => session.signOut(cancel: cancel),
        cancel,
      );
    } on Exception catch (e) {
      broken('signOut threw ${e.runtimeType}');
    }
  }

  Future<Result<ConnectionResult, SourceError>> connect() =>
      _call('connect', (cancel) => provider.connect(cancel: cancel));

  if (await signOut(CancelToken()..cancel()) is! Err) {
    broken('a cancelled signOut answers Err');
  }
  if (await connect() is! Ok) broken('a cancelled signOut keeps the session');
  if (await signOut(CancelToken()) case Err(:final error)) {
    broken('signOut answers Ok, got Err(${error.kind.name})');
  }
  if (await connect() case Err(
    error: SourceError(kind: SourceErrorKind.authFailed),
  )) {
    return;
  }
  broken('connect after signOut answers Err authFailed');
}

final class _OtherProvider implements StorageProvider {
  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

/// A first scan: nothing is kept from an earlier one.
final class _NoState implements ProbedScanState {
  @override
  Future<ScanNode?> readNode(String key) async => null;

  @override
  Future<bool> retainPresentTree(String key, int gen) async => false;

  @override
  Future<List<String>?> listedChildren(String key, int gen) async => null;

  @override
  void recordSidecar(RemoteEntry entry) {}
}
