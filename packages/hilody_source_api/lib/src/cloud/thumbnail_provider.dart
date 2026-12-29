import 'dart:typed_data';

import '../cancel_token.dart';
import '../net/source_priority.dart';
import '../result.dart';
import 'source_error.dart';
import 'storage_provider.dart';

/// Optional, for a source that holds a small picture of a file: `fetchCover` of
/// a song's locator answers it (or null when there is none) without reading
/// the file. Without it the app never asks `fetchCover` about a song.
abstract interface class ThumbnailProvider implements StorageProvider {
  /// A scan asks for one of nearly every song: at [SourcePriority.scan] it
  /// waits for its turn like the reads of the scan.
  @override
  Future<Result<Uint8List?, SourceError>> fetchCover(
    String locator, {
    SourcePriority priority = SourcePriority.interactive,
    required CancelToken cancel,
  });
}
