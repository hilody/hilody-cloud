/// One audio file from a listing, before tag enrichment.
final class RemoteEntry {
  const RemoteEntry({
    required this.locator,
    required this.name,
    this.size,
    this.etag,
    this.fileId,
    this.modifiedAt,
    this.title,
    this.artist,
    this.duration,
  });
  final String locator;
  final String name;
  final int? size;
  final String? etag;
  final String? fileId;
  final DateTime? modifiedAt;

  /// What the listing itself says about the song, where it says anything:
  /// stand-ins until the tags of the file are read, which replace them.
  final String? title;
  final String? artist;
  final Duration? duration;
}
