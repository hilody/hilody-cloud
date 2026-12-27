import 'package:hilody_source_api/hilody_source_api.dart';

import 'telegram_client.dart';

/// Anything else a client throws is a fault of its own.
TelegramFailure asFailure(Object error) => error is TelegramFailure
    ? error
    : const TelegramFailure(TelegramFailureKind.protocol);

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
  TelegramFailureKind.notFound => const SourceError(SourceErrorKind.notFound),
  TelegramFailureKind.fileReferenceExpired ||
  TelegramFailureKind.protocol => const SourceError(SourceErrorKind.protocol),
  TelegramFailureKind.closed => const SourceError(SourceErrorKind.cancelled),
};
