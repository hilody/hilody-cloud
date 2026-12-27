import 'dart:io';

import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:two_libs/hilody/api/native_info.dart' as app_api;
import 'package:two_libs/hilody/frb_generated.dart' as app;
import 'package:two_libs/probe/api.dart' as probe_api;
import 'package:two_libs/probe/frb_generated.dart' as probe;

/// args: path of libfrb_probe.so, path of libhilody_bridge.so.
Future<void> main(List<String> args) async {
  await probe.RustLib.init(externalLibrary: ExternalLibrary.open(args[0]));
  await app.RustLib.init(externalLibrary: ExternalLibrary.open(args[1]));
  for (var round = 1; round <= 100; round++) {
    final ours = probe_api.probeVersion();
    final theirs = app_api.nativeVersions();
    final core = await probe_api.probeCore();
    if (!ours.startsWith('probe ') || !theirs.startsWith('bridge ') || !core) {
      stderr.writeln('round $round: "$ours" / "$theirs" / $core');
      exit(1);
    }
    if (round == 100) stdout.writeln('100 rounds ok: $ours | $theirs');
  }
  probe.RustLib.dispose();
  app.RustLib.dispose();
}
