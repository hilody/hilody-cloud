import 'package:hilody_source_api/hilody_source_api.dart';

import 'bot_browse.dart';
import 'connection_pool.dart';
import 'folder_browse.dart';
import 'sign_in.dart';
import 'telegram_client.dart';
import 'telegram_kind.dart';

/// What the two Telegram sources share. Keep one object per source: it holds
/// the connections.
abstract base class TelegramCloudSource implements CloudSource {
  TelegramCloudSource(
    TelegramClientFactory clientFactory, {
    TelegramSchedule? schedule,
    int Function()? readsAtOnce,
  }) : pool = ConnectionPool(
         clientFactory,
         schedule: schedule,
         readsAtOnce: readsAtOnce,
       );

  /// Shared with the sign-ins, so that a session is never on two connections.
  final ConnectionPool pool;

  @override
  CloudSourceTraits get traits => const CloudSourceTraits(
    browseView: CloudBrowseView.folder,
    savesCollections: false,
    scansIntoLibrary: true,
    hasFileNames: true,
    refreshesSongs: false,
    loginInKeyring: true,
    songsDirectlyInFolder: true,
  );

  /// Telegram has no address.
  @override
  Result<String, SourceAddressError> normalizeRoot(String input) =>
      const Ok('');

  @override
  bool sameServer(String rootA, String rootB) => true;
}

/// A Telegram account.
final class TelegramSource extends TelegramCloudSource {
  TelegramSource(
    super.clientFactory, {
    required this.savedFolderName,
    super.schedule,
    super.readsAtOnce,
    this.now = DateTime.now,
    this.onChats,
  });

  /// Told of each page of the chat list as it is read, before the page is
  /// handed out, for Telegram is not asked a second time: the folder key of a
  /// channel does not tell it from a supergroup. Saved Messages is not among
  /// them. It must be quick and must not throw. Not told of an opening that has
  /// no account yet, which only checks a sign-in.
  final TelegramChatsSeen? onChats;

  /// The clock by which a scan walks a chat again.
  final DateTime Function() now;

  /// "Saved Messages", in the words of the app.
  final String Function() savedFolderName;

  @override
  String get kind => TelegramKind.account;

  @override
  TelegramAccountProvider open(CloudOpenRequest request) {
    final seen = onChats;
    final uid = request.accountUid;
    return TelegramAccountProvider(
      pool,
      request,
      savedFolderName,
      now,
      seen == null || uid == null ? null : (chats) => seen(uid, chats),
    );
  }

  @override
  TelegramAccountBrowse? browse(StorageProvider provider, String accountUid) =>
      provider is TelegramAccountProvider
      ? TelegramAccountBrowse(provider, accountUid)
      : null;

  /// A new sign-in. [account] is the one being signed in again, if any.
  TelegramSignIn signIn({String? account}) =>
      TelegramSignIn(pool, account: account);
}
