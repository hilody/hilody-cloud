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
  TelegramFailureKind.network => const SourceError(SourceErrorKind.unreachable),
  TelegramFailureKind.notFound || TelegramFailureKind.chatUnknown =>
    const SourceError(SourceErrorKind.notFound),
  TelegramFailureKind.closed => const SourceError(SourceErrorKind.cancelled),
  // Those of a sign-in do not reach a source.
  _ => const SourceError(SourceErrorKind.protocol),
};
