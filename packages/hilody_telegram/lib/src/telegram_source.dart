import 'package:hilody_source_api/hilody_source_api.dart';

import 'connection_pool.dart';
import 'telegram_client.dart';
import 'telegram_kind.dart';
import 'telegram_provider.dart';

/// What the two Telegram sources share. Keep one object per source: it holds
/// the connections.
abstract base class TelegramCloudSource implements CloudSource {
  TelegramCloudSource(
    TelegramClientFactory clientFactory, {
    TelegramSchedule? schedule,
  }) : _pool = ConnectionPool(clientFactory, schedule: schedule);

  final ConnectionPool _pool;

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
      TelegramProvider(_pool, request);

  @override
  Object? browse(StorageProvider provider, String accountUid) => null;
}

/// A Telegram account.
final class TelegramSource extends TelegramCloudSource {
  TelegramSource(super.clientFactory, {super.schedule});

  @override
  String get kind => TelegramKind.account;
}
