import 'package:hilody_source_api/hilody_source_api.dart';

import 'connection_pool.dart';
import 'sign_in.dart';
import 'telegram_client.dart';
import 'telegram_kind.dart';
import 'telegram_provider.dart';

/// What the two Telegram sources share. Keep one object per source: it holds
/// the connections.
abstract base class TelegramCloudSource implements CloudSource {
  TelegramCloudSource(
    TelegramClientFactory clientFactory, {
    TelegramSchedule? schedule,
  }) : pool = ConnectionPool(clientFactory, schedule: schedule);

  /// Shared with the sign-ins, so that a session is never on two connections.
  final ConnectionPool pool;

  @override
  CloudSourceTraits get traits => const CloudSourceTraits(
    browseView: CloudBrowseView.folder,
    savesCollections: false,
    scansIntoLibrary: false,
    hasFileNames: true,
    refreshesSongs: false,
    loginInKeyring: true,
    songsDirectlyInFolder: false,
  );

  /// Telegram has no address.
  @override
  Result<String, SourceAddressError> normalizeRoot(String input) =>
      const Ok('');

  @override
  bool sameServer(String rootA, String rootB) => true;

  @override
  StorageProvider open(CloudOpenRequest request) =>
      TelegramProvider(pool, request);

  @override
  Object? browse(StorageProvider provider, String accountUid) => null;
}

/// A Telegram account.
final class TelegramSource extends TelegramCloudSource {
  TelegramSource(super.clientFactory, {super.schedule});

  @override
  String get kind => TelegramKind.account;

  /// A new sign-in. [account] is the one being signed in again, if any.
  TelegramSignIn signIn({String? account}) =>
      TelegramSignIn(pool, account: account);
}
