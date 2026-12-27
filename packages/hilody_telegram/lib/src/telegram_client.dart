import 'dart:typed_data';

/// The only door to the connection library. One object is one connection.
/// Every failed call throws a [TelegramFailure].
abstract interface class TelegramClient {
  /// Two connections with the key of one login make Telegram revoke it. Null
  /// signs nobody in yet: the sign-in calls follow.
  Future<void> open(TelegramLogin? login);

  /// A key or the home datacenter changed: what [open] takes next time. Every
  /// change must be delivered before [close] completes.
  Stream<TelegramLogin> get loginChanges;

  Future<TgUser> me();
  Future<void> logOut();

  // Signing in. A client signs in one way, a bot or an account, and gives the
  // new session to [loginChanges] before it answers [SignInDone].
  Future<SignInStep> signInBot(String token);
  Future<SignInStep> sendCode(String phone);
  Future<SignInStep> resendCode();
  Future<SignInStep> submitCode(String code);
  Future<SignInStep> submitPassword(String password);

  /// A [SignInQr] for each new link, then what follows the scan. May be
  /// listened to again after it failed.
  Stream<SignInStep> qr();

  /// Gives the sign-in up: what waits ends (a call whose answer is in still
  /// returns it). A session already answered as [SignInDone] stays.
  Future<void> cancelSignIn();

  /// The file of a message; null when the message is gone.
  Future<TgFile?> file(TgChatId chat, int message);

  /// One `upload.getFile`: [offset] and [limit] are multiples of 1 KB and the
  /// bytes asked stay inside one block of 1 MB.
  Future<Uint8List> part(TgFile file, int offset, int limit);
  Future<Uint8List?> thumbnail(TgFile file);

  /// Completes once the connection is fully closed; pending calls fail as
  /// `closed`. No call follows. When it throws, the key counts as still in use
  /// and it is called again.
  Future<void> close();
}

typedef TelegramClientFactory = TelegramClient Function();

/// The session of one account: whoever holds it acts as that account.
final class TelegramLogin {
  const TelegramLogin(this.auth);

  /// Written by the client and read by it; kept in the device keyring.
  final Map<String, Object?> auth;

  @override
  String toString() => 'TelegramLogin(hidden)';
}

/// Where a sign-in stands. None of these shows anything in `toString`.
sealed class SignInStep {
  const SignInStep();
}

/// Where Telegram sent the code.
enum CodeVia { app, sms, call, email, fragment }

/// [unknown] is typed in a plain text field, like the words.
enum CodeKind { digits, word, phrase, unknown }

final class SignInCode extends SignInStep {
  const SignInCode({
    required this.via,
    required this.kind,
    this.length,
    this.wait,
    this.canResend = false,
    this.target,
  });

  final CodeVia via;
  final CodeKind kind;

  /// How many digits, with [CodeKind.digits].
  final int? length;

  /// Seconds until another code may be asked for.
  final int? wait;
  final bool canResend;

  /// The masked address of an email, or the link of Fragment.
  final String? target;
}

/// The two-step password, with the hint the user gave it.
final class SignInPassword extends SignInStep {
  const SignInPassword({this.hint});
  final String? hint;
}

/// [link] signs in whoever scans it.
final class SignInQr extends SignInStep {
  const SignInQr(this.link);
  final String link;
}

final class SignInDone extends SignInStep {
  const SignInDone(this.user, [this.login]);
  final TgUser user;

  /// Set by a sign-in of this package; a client gives it to
  /// [TelegramClient.loginChanges] instead.
  final TelegramLogin? login;
}

/// The sign-in stays at the step it was on, except after `noAccount`,
/// `otherAccount`, `notKept` and `closed`: start a new one.
final class SignInFailed extends SignInStep {
  const SignInFailed(this.failure);
  final TelegramFailure failure;
}

final class TgUser {
  const TgUser({required this.id, required this.name});
  final int id;
  final String name;
}

enum TgChatKind { user, group, channel }

/// Each kind numbers its chats on its own.
typedef TgChatId = ({TgChatKind kind, int id});

final class TgFile {
  const TgFile({
    required this.chat,
    required this.message,
    required this.documentId,
    required this.size,
    required this.mimeType,
    this.restricted = false,
    this.noForwards = false,
    this.ttlPeriod = false,
    this.ttlSeconds = false,
  });

  final TgChatId chat;
  final int message;
  final int documentId;
  final int size;
  final String mimeType;

  /// Telegram forbids showing the message or its chat on this platform.
  final bool restricted;

  /// The message or its chat forbids saving.
  final bool noForwards;

  /// The message deletes itself.
  final bool ttlPeriod;

  /// The media can only be opened for a while.
  final bool ttlSeconds;
}

enum TelegramFailureKind {
  /// The session is gone: sign in again.
  loginRequired,
  rateLimited,
  timeout,
  network,

  /// The chat cannot be seen.
  notFound,
  fileReferenceExpired,
  protocol,

  /// The connection was closed, or the request given up.
  closed,

  // Signing in.
  badToken,
  tokenExpired,
  phoneInvalid,
  phoneBanned,

  /// The number has no account.
  noAccount,
  codeInvalid,
  codeExpired,
  passwordInvalid,

  /// The password was not checked: ask for it again.
  tryAgain,
  unknownPasswordAlgorithm,

  /// Too many attempts: wait, for a time not told.
  tooManyAttempts,

  /// This app is too old to sign in.
  appOutdated,

  /// The account is frozen. Not a rate limit.
  frozen,

  /// Telegram asks for a payment, or an email: done in the Telegram app.
  paymentRequired,
  emailRequired,

  /// Signed in again as someone else.
  otherAccount,

  /// Signed in, but the session was neither kept nor ended: the user ends it
  /// under Telegram › Devices.
  notKept,

  /// Not sent: another call of this sign-in still runs.
  busy,
}

/// Carries no text of the server.
final class TelegramFailure implements Exception {
  const TelegramFailure(this.kind, {this.seconds = 0});
  final TelegramFailureKind kind;

  /// How long to wait, with [TelegramFailureKind.rateLimited].
  final int seconds;

  @override
  String toString() => 'TelegramFailure(${kind.name}, $seconds s)';
}
