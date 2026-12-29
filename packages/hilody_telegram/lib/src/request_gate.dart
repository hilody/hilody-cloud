import 'dart:async';

import 'package:hilody_source_api/hilody_source_api.dart';

/// Playback and the user go at once. A scan has a few requests out at a time, at
/// most one of them paced, and starts none while one of those is waited for.
final class RequestGate {
  RequestGate(this._atOnce);

  /// How many scan requests may be out at once, read at each turn.
  final int Function() _atOnce;
  int _ahead = 0;
  int _scans = 0;
  bool _pacing = false;
  bool _slowed = false;
  Completer<void>? _changed;

  /// Telegram said to slow down: one scan request at a time from now on.
  void slowDown() => _slowed = true;

  /// Until none but a scan is out: for a scan that waited after its turn came.
  Future<void> clear() async {
    while (_ahead > 0) {
      await (_changed ??= Completer<void>()).future;
    }
  }

  Future<T> run<T>(
    SourcePriority priority,
    Future<T> Function() request, {
    bool paced = false,
  }) async {
    final scan = priority == SourcePriority.scan;
    if (scan) {
      while (_ahead > 0 ||
          paced && _pacing ||
          _scans >= (_slowed ? 1 : _atOnce().clamp(1, 4))) {
        await (_changed ??= Completer<void>()).future;
      }
      _scans++;
      if (paced) _pacing = true;
    } else {
      _ahead++;
    }
    try {
      return await request();
    } finally {
      if (scan) {
        _scans--;
        if (paced) _pacing = false;
      } else {
        _ahead--;
      }
      _changed?.complete();
      _changed = null;
    }
  }
}
