/// What a source keeps beside a session, in the same keyring entry, under a
/// field of its own. The client neither reads nor writes it.
abstract interface class KeptState {
  String get field;
  Map<String, Object?> toJson();
}
