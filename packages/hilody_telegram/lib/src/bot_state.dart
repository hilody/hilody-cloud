import 'kept_state.dart';
import 'locator.dart';
import 'telegram_client.dart';

/// What a bot account keeps beside its session, in the same keyring entry: the
/// owner and, per folder key, the highest message id known. No name.
final class BotState implements KeptState {
  const BotState({this.owner, this.chats = const {}});

  /// The key of this part in the stored login.
  static const key = 'bot';

  @override
  String get field => key;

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

  @override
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

  /// With the library folder [key], which a new sign-in does not list yet. The
  /// private chat of another person, or of nobody known as the owner, and a key
  /// of another shape are left out.
  BotState withFolder(String key) {
    final parsed = parseFolderKey(key);
    if (parsed == null || chats.containsKey(key)) return this;
    final (chat, _) = parsed;
    if (chat.kind != TgChatKind.user) return withChat(key, 0);
    return owner == chat.id ? withOwner(chat.id, 0) : this;
  }

  /// Without [key]. The owner's chat stays, with or without a folder of its own.
  BotState without(String key) => key == ownerFolder || !chats.containsKey(key)
      ? this
      : BotState(owner: owner, chats: {...chats}..remove(key));
}
