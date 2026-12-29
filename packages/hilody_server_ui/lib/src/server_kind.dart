import 'package:hilody_ui/hilody_ui.dart';
import 'package:material_ui/material_ui.dart';

import 'strings.dart';

/// The sources that sign in to a server of the user's own.
enum ServerKind {
  subsonic('Subsonic', KIcons.musicServer),
  webDav('WebDAV', KIcons.cloud);

  const ServerKind(this.shortName, this.icon);

  final String shortName;
  final IconData icon;

  /// The name shown to the user; it replaces [EnumName.name] here.
  String name(BuildContext context) {
    final s = ServerStrings.of(context);
    return this == webDav ? s.webDav : s.subsonic;
  }

  String hint(BuildContext context) {
    final s = ServerStrings.of(context);
    return this == webDav ? s.webDavDesc : s.subsonicDesc;
  }

  String emptyText(BuildContext context) {
    final s = ServerStrings.of(context);
    return this == webDav ? s.emptyWebDav : s.emptySubsonic;
  }
}
