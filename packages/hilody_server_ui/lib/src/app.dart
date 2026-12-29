import 'package:flutter/foundation.dart';
import 'package:hilody_source_api/hilody_source_api.dart';

typedef ServerLogin = ({
  String address,
  String username,
  String password,
  String name,
});
typedef ServerPrefill = ({String address, String? username, String? password});

/// The saved account being edited.
typedef ServerAccount = ({String? address, String? username, String name});

/// What [ServerAccountApp.save] did.
sealed class ServerSaved {}

class ServerAdded extends ServerSaved {
  ServerAdded(this.uid);
  final String uid;
}

class ServerEdited extends ServerSaved {}

/// The account is already saved, as [uid].
class ServerExists extends ServerSaved {
  ServerExists(this.uid, this.name);
  final String uid, name;
}

/// The new address is another folder, without the music of the saved account.
class ServerOtherRoot extends ServerSaved {
  ServerOtherRoot(this.prefill);
  final ServerPrefill prefill;
}

class ServerNeedsPassword extends ServerSaved {}

/// Saving would drop the library folders [keys]; nothing was saved.
class ServerDropsFolders extends ServerSaved {
  ServerDropsFolders(this.keys);
  final Set<String> keys;
}

/// What the form needs from the app.
abstract interface class ServerAccountApp {
  /// Checks the server and saves. [onCommit] runs when it can no longer be
  /// cancelled. Throws a [SourceError] when the server refuses.
  Future<ServerSaved> save(
    ServerLogin login, {
    Set<String>? dropFolders,
    required CancelToken cancel,
    required VoidCallback onCommit,
  });

  /// The new account was saved, while the form still shows it is checking.
  Future<void> added(String uid);

  // The form calls the next three right after it checked `mounted`, with no
  // await between.

  /// Leaves the form after [added].
  void goOn(String uid);
  void openExisting(String uid);
  void addAsNew(ServerPrefill prefill);

  /// The server refused the login the account is saved with.
  void savedLoginRefused();
}
