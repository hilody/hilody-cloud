import 'kept_state.dart';
import 'locator.dart';
import 'telegram_client.dart';

/// Of an account: its own user id and, per folder key, the access hash of the
/// chats in the Library. No name.
final class AccountState implements KeptState {
  const AccountState({this.me, this.chats = const {}});

  /// The key of this part in the stored login.
  static const key = 'account';

  final int? me;
  final Map<String, int> chats;

  @override
  String get field => key;

  static AccountState? fromJson(Object? json) {
    if (json is! Map) return null;
    final me = json['me'];
    final chats = json['chats'];
    return AccountState(
      me: me is int ? me : null,
      chats: {
        if (chats is Map)
          for (final MapEntry(:key, :value) in chats.entries)
            if (key is String && value is int) key: value,
      },
    );
  }

  @override
  Map<String, Object?> toJson() => {'me': me, 'chats': chats};

  /// The chats in the Library.
  Iterable<TgChatId> get library => [
    for (final folder in chats.keys)
      if (parseFolderKey(folder) case (final chat, _)?) chat,
  ];

  /// What the client needs to open its channels.
  Map<TgChatId, int> get hashes => {
    for (final MapEntry(key: folder, value: hash) in chats.entries)
      if (parseFolderKey(folder) case (final chat, _)?)
        if (chat.kind == TgChatKind.channel) chat: hash,
  };

  AccountState withMe(int id) =>
      id == me ? this : AccountState(me: id, chats: chats);

  AccountState withChat(String folder, int hash) => chats[folder] == hash
      ? this
      : AccountState(me: me, chats: {...chats, folder: hash});

  AccountState without(String folder) => chats.containsKey(folder)
      ? AccountState(me: me, chats: {...chats}..remove(folder))
      : this;
}
