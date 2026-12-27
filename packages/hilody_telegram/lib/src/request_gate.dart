import 'dart:async';

import 'package:hilody_source_api/hilody_source_api.dart';

/// Playback and the user go at once. A scan has one request out at a time and
/// starts none while one of those is waited for.
final class RequestGate {
  int _ahead = 0;
  bool _scanning = false;
  Completer<void>? _changed;

  /// Until none but a scan is out: for a scan that waited after its turn came.
  Future<void> clear() async {
    while (_ahead > 0) {
      await (_changed ??= Completer<void>()).future;
    }
  }

  Future<T> run<T>(
    SourcePriority priority,
    Future<T> Function() request,
  ) async {
    final scan = priority == SourcePriority.scan;
    if (scan) {
      while (_scanning || _ahead > 0) {
        await (_changed ??= Completer<void>()).future;
      }
      _scanning = true;
    } else {
      _ahead++;
    }
    try {
      return await request();
    } finally {
      scan ? _scanning = false : _ahead--;
      _changed?.complete();
      _changed = null;
    }
  }
}
