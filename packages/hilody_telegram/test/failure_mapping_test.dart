import 'package:hilody_source_api/hilody_source_api.dart';
import 'package:hilody_telegram/hilody_telegram.dart';
import 'package:hilody_telegram/src/failure_mapping.dart';
import 'package:test/test.dart';

void main() {
  test('only a network failure carries a status, and only a harmless one', () {
    for (final (code, status) in [
      (500, 500),
      (-503, 503),
      (599, 599),
      (429, 429),
      (400, 400),
      (0, null),
      (401, 401),
      (404, 404),
      (50, null),
      (403, null),
      (410, null),
      (416, null),
    ]) {
      final error = toSourceError(
        TelegramFailure(TelegramFailureKind.network, code: code),
      );
      expect(error.kind, SourceErrorKind.unreachable);
      expect(error.statusCode, status, reason: '$code');
    }
    expect(
      toSourceError(
        const TelegramFailure(TelegramFailureKind.protocol, code: 500),
      ).statusCode,
      isNull,
    );
  });
}
