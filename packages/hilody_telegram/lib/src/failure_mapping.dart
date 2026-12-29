import 'package:hilody_source_api/hilody_source_api.dart';

import 'telegram_client.dart';

/// Anything else a client throws is a fault of its own, never of a chat: a scan
/// takes `protocol` for one of the chat it reads.
TelegramFailure asFailure(Object error) => error is TelegramFailure
    ? error
    : const TelegramFailure(TelegramFailureKind.network);

/// The one place where a failure becomes an error of the source contract.
SourceError toSourceError(TelegramFailure failure) => switch (failure.kind) {
  TelegramFailureKind.loginRequired => const SourceError(
    SourceErrorKind.authFailed,
  ),
  TelegramFailureKind.rateLimited => SourceError(
    SourceErrorKind.rateLimited,
    retryAfter: Duration(seconds: failure.seconds),
  ),
  TelegramFailureKind.timeout => const SourceError(SourceErrorKind.timeout),
  TelegramFailureKind.network => SourceError(
    SourceErrorKind.unreachable,
    statusCode: _statusOf(failure.code),
  ),
  TelegramFailureKind.notFound || TelegramFailureKind.chatUnknown =>
    const SourceError(SourceErrorKind.notFound),
  TelegramFailureKind.closed => const SourceError(SourceErrorKind.cancelled),
  // Those of a sign-in do not reach a source.
  _ => const SourceError(SourceErrorKind.protocol),
};

/// The server's own faults as the app reads them (-503 is 503), and 400 and 429
/// for the log. No other: the app takes a 403 for a refusal of one file.
int? _statusOf(int code) => switch (code.abs()) {
  final status && >= 500 && < 600 => status,
  _ when code == 400 || code == 429 => code,
  _ => null,
};
