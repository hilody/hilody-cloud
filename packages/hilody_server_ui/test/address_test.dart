import 'package:flutter_test/flutter_test.dart';
import 'package:hilody_server_ui/hilody_server_ui.dart';

void main() {
  test('HTTP warning excludes private addresses and loopback', () {
    for (final host in [
      '192.168.1.1',
      '10.0.0.2',
      '172.30.0.1',
      '100.64.2.1',
      '127.0.0.1',
      'nas.local',
      '[::1]',
      'https://music.example.org',
    ]) {
      expect(warnHttp(parseServer(host)), false, reason: host);
    }
    expect(warnHttp(parseServer('100.128.1.2')), true);
    expect(parseServer('ftp://example.org'), isNull);
  });

  test('the same server is the same scheme, host and port', () {
    final base = parseServer('https://nas.local/music')!;
    for (final other in [
      'http://nas.local/music',
      'https://other.local/music',
      'https://nas.local:8443/music',
    ]) {
      expect(sameOrigin(base, parseServer(other)!), false, reason: other);
    }
    for (final other in ['https://nas.local', 'https://NAS.local:443/else']) {
      expect(sameOrigin(base, parseServer(other)!), true, reason: other);
    }
  });
}
