import 'dart:convert';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

/// Where pictures are written; none are without it.
final shotsOut = Platform.environment['BOT_SHOTS'];
const shotKey = ValueKey('shot');

Future<void> _loadFont(String family, List<String> files) async {
  final loader = FontLoader(family);
  for (final file in files) {
    loader.addFont(
      File(file).readAsBytes().then((b) => ByteData.sublistView(b)),
    );
  }
  await loader.load();
}

/// The fonts of the app, so that widths are the real ones.
Future<void> loadFonts() async {
  // This package's own config: a root in it is absolute, or relative to the file.
  final file = File('.dart_tool/package_config.json').absolute;
  final config = jsonDecode(file.readAsStringSync()) as Map<String, Object?>;
  Uri root(String name) => [
    for (final p in (config['packages']! as List).cast<Map<String, Object?>>())
      if (p['name'] == name) file.uri.resolve('${p['rootUri']}/'),
  ].single;
  // The design system comes with the whole repository of the app, fonts too.
  final fonts = root('hilody_ui').resolve('../../assets/fonts/');
  await _loadFont('Nunito', [
    for (final w in ['Regular', 'Medium', 'Bold'])
      fonts.resolve('Nunito-$w.ttf').toFilePath(),
  ]);
  await _loadFont('monospace', [
    fonts.resolve('JetBrainsMono-Regular.ttf').toFilePath(),
  ]);
  await _loadFont('packages/fluentui_system_icons/FluentSystemIcons-Regular', [
    root('fluentui_system_icons')
        .resolve('lib/fonts/FluentSystemIcons-Regular.ttf')
        .toFilePath(),
  ]);
}

Future<void> shot(WidgetTester tester, String name) async {
  final out = shotsOut;
  if (out == null) return;
  final box = tester.renderObject<RenderRepaintBoundary>(find.byKey(shotKey));
  await tester.runAsync(() async {
    final image = await box.toImage();
    final png = await image.toByteData(format: ui.ImageByteFormat.png);
    image.dispose();
    File('$out/$name.png')
      ..createSync(recursive: true)
      ..writeAsBytesSync(png!.buffer.asUint8List());
  });
}
