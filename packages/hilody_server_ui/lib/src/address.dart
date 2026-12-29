import 'dart:io';

import 'package:hilody_source_api/hilody_source_api.dart';

SourceAddress? parseServer(String input) {
  final text = input.trim();
  return SourceAddress.parse(text.contains('://') ? text : 'http://$text')
      .fold((a) => a, (_) => null);
}

bool warnHttp(SourceAddress? address) {
  if (address == null || address.isHttps) return false;
  final host = address.host;
  if (host == 'localhost' || host.endsWith('.local')) return false;
  final ip = InternetAddress.tryParse(host);
  if (ip == null) return true;
  if (ip.isLoopback || ip.isLinkLocal) return false;
  final bytes = ip.rawAddress;
  if (bytes.length == 16) return bytes.first & 0xfe != 0xfc;
  final a = bytes.first, b = bytes[1];
  return !(a == 10 ||
      a == 192 && b == 168 ||
      a == 172 && b >= 16 && b <= 31 ||
      a == 100 && b >= 64 && b <= 127);
}

/// True when two normalized addresses share scheme, host and effective port.
bool sameOrigin(SourceAddress a, SourceAddress b) =>
    a.scheme == b.scheme && a.host == b.host && a.port == b.port;
