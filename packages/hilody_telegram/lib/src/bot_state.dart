import 'locator.dart';
import 'telegram_client.dart';

/// What a bot account keeps beside its session, in the same keyring entry: the
/// owner and, per folder key, the highest message id known. No name.
final class BotState {
  const BotState({this.owner, this.chats = const {}});

  /// The key of this part in the stored login.
  static const field = 'bot';

  final int? owner;
  final Map<String, int> chats;

  static BotState? fromJson(Object? json) {
    if (json is! Map) return null;
    final owner = json['owner'];
    final chats = json['chats'];
    return BotState(
      owner: owner is int ? owner : null,
      chats: {
        if (chats is Map)
          for (final MapEntry(:key, :value) in chats.entries)
            if (key is String && value is int) key: value,
      },
    );
  }

  Map<String, Object?> toJson() => {'owner': owner, 'chats': chats};

  String? get ownerFolder =>
      owner == null ? null : folderKey((kind: TgChatKind.user, id: owner!));

  /// [top] never lowers a known one.
  BotState withChat(String key, int top) {
    final known = chats[key];
    if (known != null && known >= top) return this;
    return BotState(owner: owner, chats: {...chats, key: top});
  }

  /// The chat of an earlier owner leaves the list.
  BotState withOwner(int id, int top) {
    final kept = {...chats}..remove(ownerFolder);
    final next = BotState(owner: id, chats: kept);
    return next.withChat(next.ownerFolder!, top);
  }

  /// The list as the library folders [keys] have it: keys of another shape are
  /// left out, and a known message id stays. The owner's chat stays listed even
  /// without a folder of its own. A private chat among them is the owner only
  /// when none is known: it may be the folder of an earlier one.
  BotState fromFolders(Iterable<String> keys) {
    var next = owner == null
        ? const BotState()
        : const BotState().withOwner(owner!, chats[ownerFolder] ?? 0);
    for (final key in keys) {
      final parsed = parseFolderKey(key);
      if (parsed == null) continue;
      final (chat, _) = parsed;
      final top = chats[key] ?? 0;
      if (chat.kind != TgChatKind.user) {
        next = next.withChat(key, top);
      } else if (owner == null) {
        next = next.withOwner(chat.id, top);
      }
    }
    return next;
  }
}
