import 'package:hilody_source_api/hilody_source_api.dart';

import 'bot_browse.dart';
import 'bot_links.dart';
import 'bot_sign_in.dart';
import 'telegram_kind.dart';
import 'telegram_source.dart';

/// A bot of the user.
final class TelegramBotSource extends TelegramCloudSource {
  TelegramBotSource(
    super.clientFactory, {
    required this.ownerFolderName,
    super.schedule,
    this.now = DateTime.now,
  });

  /// The clock by which a scan walks a chat again.
  final DateTime Function() now;

  /// "Songs sent to the bot", in the words of the app.
  final String Function() ownerFolderName;

  @override
  String get kind => TelegramKind.bot;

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

  @override
  TelegramBotProvider open(CloudOpenRequest request) =>
      TelegramBotProvider(pool, request, ownerFolderName, now);

  @override
  TelegramBotBrowse? browse(StorageProvider provider, String accountUid) =>
      provider is TelegramBotProvider
      ? TelegramBotBrowse(provider, accountUid)
      : null;

  /// Adding channels and naming the owner, on a provider of this source.
  BotLinks? links(StorageProvider provider) =>
      provider is TelegramBotProvider ? BotLinks(provider) : null;

  /// A new sign-in. [account] is the one being signed in again, if any.
  TelegramBotSignIn signIn({String? account}) =>
      TelegramBotSignIn(pool, account: account);
}
