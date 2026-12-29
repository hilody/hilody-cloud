import 'package:hilody_source_api/hilody_source_api.dart';
import 'package:hilody_ui/hilody_ui.dart';
import 'package:material_ui/material_ui.dart';

import 'server_kind.dart';
import 'strings.dart';

class FormNotice extends StatelessWidget {
  const FormNotice({
    super.key,
    required this.error,
    required this.kind,
    required this.host,
    this.addNew,
  });
  final SourceErrorKind? error;
  final ServerKind kind;
  final String host;
  final VoidCallback? addNew;
  @override
  Widget build(BuildContext context) {
    final s = ServerStrings.of(context);
    final dav = kind == ServerKind.webDav;
    if (addNew != null) {
      return KInlineNotice(
        icon: KIcons.folderOff,
        message: s.different,
        tone: KInlineNoticeTone.error,
        actionLabel: s.asNew,
        onAction: addNew,
        prominentAction: true,
      );
    }
    final (title, body) = switch (error) {
      SourceErrorKind.authUnsupported => (s.digest, s.digestDetail),
      SourceErrorKind.notThisProtocol ||
      SourceErrorKind.protocol ||
      SourceErrorKind.notFound =>
        dav ? (s.notDav, s.davDetail) : (s.notSub, s.subDetail),
      null => (null, s.actionFailed),
      SourceErrorKind.rateLimited => (s.actionFailed, s.busy),
      _ => (s.failed(host), s.checkNetwork),
    };
    return KInlineNotice(
      icon: KIcons.serverUnreachable,
      title: title,
      message: body,
      tone: KInlineNoticeTone.error,
    );
  }
}
