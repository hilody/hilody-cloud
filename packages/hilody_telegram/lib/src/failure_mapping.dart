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

/// As the app reads and logs it: -503 is 503. Without the ones it takes
/// for an answer about one file: 50 and 403 refused, 410 gone, 416 past its end.
int? _statusOf(int code) => switch (code.abs()) {
  0 || 50 || 403 || 410 || 416 => null,
  final status => status,
};
