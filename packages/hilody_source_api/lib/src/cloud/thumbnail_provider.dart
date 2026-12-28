import 'storage_provider.dart';

/// Optional, for a source that holds a small picture of a file: `fetchCover` of
/// a song's locator answers it (or null when there is none) without reading
/// the file. Without it the app never asks `fetchCover` about a song.
abstract interface class ThumbnailProvider implements StorageProvider {}
