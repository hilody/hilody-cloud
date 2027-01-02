/// The interface `TelegramClient` and its types. `NativeTelegramClient` is in
/// `hilody_telegram_native.dart`.
///
/// A new ability goes in a small interface of its own, which
/// `NativeTelegramClient` implements too, with its method listed in
/// `rust/telegram_core/src/methods.rs`. Do not add a member to [TelegramClient]:
/// every other implementation of it would stop compiling. A new enum value or
/// subclass of a sealed class can break an exhaustive `switch` of a caller too.
library;

import 'dart:typed_data';

/// One message of a channel: [username] or [channel] names it, never both.
final class TgPostLink {
  const TgPostLink({
    this.username,
    this.channel,
    this.topic,
    required this.message,
  });
  final String? username;
  final int? channel;

  /// The forum topic, when the link names one.
  final int? topic;
  final int message;

  /// A link names a channel: nothing of it is shown.
  @override
  String toString() => 'TgPostLink(hidden)';
}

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
  /// returns it). A session already answered as [SignInDone] stays. True: a
  /// session may still be open at Telegram, under Devices.
  Future<bool> cancelSignIn();

  /// The file of a message; null when the message is gone.
  Future<TgFile?> file(TgChatId chat, int message);

  /// One `upload.getFile`: [offset] and [limit] are multiples of 1 KB and the
  /// bytes asked stay inside one block of 1 MB. [file] may come from an earlier
  /// client of the same account.
  Future<Uint8List> part(TgFile file, int offset, int limit);
  Future<Uint8List?> thumbnail(TgFile file);

  // Reading as a bot. It needs no [remember]: the client asks for the hash of a
  // channel it does not know before the first request about it.

  /// The channel or supergroup of [link], which the bot must belong to. Fails as
  /// `notMember` (also for a public channel it could read), `basicGroup`,
  /// `notAChannel`, or `notFound` for a username nobody has.
  Future<TgChat> chatOf(TgPostLink link);

  /// Those of [chats] the bot still sees: one `channels.getChannels`.
  Future<List<TgChat>> channels(List<TgChatId> chats);

  /// At most 100 ids. In the private chat of a user only its messages are
  /// files, while every message counts for the `top` of the page.
  Future<TgIdPage> messagesById(TgChatId chat, List<int> ids);

  /// Where the change log of [channel] stands now; without one, the box of the
  /// private chats. Fails as `notFound` once the bot no longer sees it.
  Future<TgMark> mark([TgChatId? channel]);

  /// The next part of the change log of a channel, about 100 messages. A private
  /// chat has none of its own: the box holds the messages of every person.
  Future<TgChanges> changes(TgChatId chat, TgMark since);

  /// Who wrote to the bot in a private chat after [since], each once, by their
  /// first message. Only the sender of `/start <code>` once that is there.
  Future<TgWriters> startedBy(String code, TgMark since);

  /// The titles of the forum topics the server still knows.
  Future<Map<int, String>> topicTitles(TgChatId chat, List<int> topics);

  // Reading as an account. A channel, a supergroup or a private chat is asked
  // with the access hash the client learnt from [chats], a search or
  // [remember]; without it the call fails as `chatUnknown`. Saved Messages needs
  // none. A chat Telegram forbids on this platform fails as
  // `notFound`, and its messages and files are marked `restricted` with the
  // reasons the account ignores left out.

  /// One page of the chats of the account. Private chats with people and bots are
  /// among them: the caller picks what it shows, by [TgChat.id]. Saved Messages
  /// is not.
  Future<TgChatPage> chats({String? token});

  /// The access hashes kept from an earlier connection, of people too. One opens
  /// a chat for reading, never for a message to a person.
  void remember(Map<TgChatId, int> hashes);

  /// A number that moves when a chat changes, for at most 100 chats: one
  /// request (`messages.getPeerDialogs`). Of a channel or supergroup it is the
  /// `pts`, which posts, edits and removals move. Of Saved Messages or a basic
  /// group it is the id of the newest message: editing or removing an older one
  /// does not move it. A chat without a dialog is absent from the result. A
  /// fault of one chat fails the whole call; a basic group the account is no
  /// longer in is such a fault, `notFound`, unless it is absent.
  Future<Map<TgChatId, int>> marks(List<TgChatId> chats);

  /// One `messages.search`, newest first, of the messages older than [before].
  /// [query]: only those Telegram finds by this text; empty takes all.
  Future<TgFilterPage> files(
    TgChatId chat,
    TgFilter filter, {
    int? before,
    int limit = 100,
    String query = '',
  });

  /// The documents among the newest 100 messages of [chat] up to [message].
  Future<List<TgFile>> filesBefore(TgChatId chat, int message);

  // Sponsored messages, of an account only.

  /// `messages.getSponsoredMessages` of a channel; empty where it has none.
  Future<TgSponsoredPage> sponsored(TgChatId chat);
  Future<void> sponsoredViewed(TgSponsored post);

  /// [media]: the media was tapped. [fullscreen]: in the full screen video.
  Future<void> sponsoredClicked(
    TgSponsored post, {
    bool media = false,
    bool fullscreen = false,
  });

  /// An empty [option] starts; a [TgReportChoose] names the ones that follow.
  /// `AD_EXPIRED` and `PREMIUM_ACCOUNT_REQUIRED` are steps, not failures.
  Future<TgReportStep> reportSponsored(TgSponsored post, List<int> option);

  /// Completes once the connection is fully closed; pending calls fail as
  /// `closed`. No call follows. When it throws, the key may still be in use:
  /// call it again.
  Future<void> close();
}

/// Searching every chat, beside [TelegramClient]. Of an account only.
abstract interface class TelegramSearch {
  /// One `messages.searchGlobal`: the files of every chat that Telegram finds by
  /// [query], at most 100 messages a call. Private chats, bots included, are
  /// among them: [TgChat.id] tells the kind, and Saved Messages is the one with
  /// the id of [TelegramClient.me]. A chat Telegram forbids on this platform is
  /// left out, as is a group the account left or that moved on, and the direct
  /// messages of a channel. The hashes of the chats are remembered. [token] is
  /// [TgSearchPage.next] of the page before. A blank [query] fails and sends
  /// nothing.
  Future<TgSearchPage> searchAll(
    String query,
    TgFilter filter, {
    String? token,
    int limit = 100,
  });
}

/// An account talking to one bot, beside [TelegramClient]: that of a bot
/// session has none of this. A [TgBot] comes from [findBot] or [openBot] of the
/// same connection; a call with another fails as `chatUnknown`.
///
/// Of [sendText] and [press], which are never sent twice: only `refused`,
/// `rateLimited`, `frozen`, `loginRequired` and `chatUnknown` say it was not
/// done. After any other kind, `protocol` and `closed` among them, it may have
/// been done.
abstract interface class TelegramBotChats {
  /// Fails as `notFound` unless [username], without `@`, is that of a bot, and
  /// for one Telegram marks as support.
  Future<TgBot> findBot(String username);

  /// A bot kept from an earlier connection, by its [TgBot.id] and
  /// [TgBot.accessHash], without asking for its username. Fails as
  /// `chatUnknown` when Telegram no longer takes the hash: [findBot] it again.
  /// Fails as `notFound` for what [findBot] would refuse.
  Future<TgBot> openBot(int id, int accessHash);

  /// The messages of the chat from [after] on, itself included, newest first,
  /// as they are now: an edited one has its [TgBotMessage.editDate]. Files are
  /// read by [TelegramClient.part].
  ///
  /// Reads back as far as [after], 100 messages a request and 5 requests at
  /// most: `cut` says that stopped short of it, and older ones from [after] on
  /// are left out. An [after] of 0 reads the newest 100 only.
  Future<({List<TgBotMessage> messages, bool cut})> botMessages(
    TgBot bot, {
    int after = 0,
  });

  /// Null when the message is gone, or is not one of this bot's chat. Also
  /// how the file of one is read again.
  Future<TgBotMessage?> botMessage(TgBot bot, int id);

  /// One page of the bot's inline results, [offset] empty for the first. Null
  /// when the bot did not answer.
  Future<TgInlinePage?> askInline(TgBot bot, String text, {String offset = ''});

  Future<TgSent> sendText(TgBot bot, String text);

  /// Presses the callback button with [data] under [message], and returns what
  /// the bot shows for it. Null when it shows nothing, or did not answer: it
  /// often acts all the same.
  Future<String?> press(TgBot bot, int message, List<int> data);
}

typedef TelegramClientFactory = TelegramClient Function();

/// The session of one account: whoever holds it acts as that account.
final class TelegramLogin {
  const TelegramLogin(this.auth);

  /// Written by the client and read by it; where it is kept is up to the app.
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
  const SignInQr(this.link, {this.left});
  final String link;

  /// How long from now until the next link is asked for, when the client tells.
  final Duration? left;
}

final class SignInDone extends SignInStep {
  const SignInDone(this.user, [this.login]);
  final TgUser user;

  /// Left null by a client, which gives the session to
  /// [TelegramClient.loginChanges].
  final TelegramLogin? login;
}

/// A failed step. The client throws instead: this is for a caller that lists
/// steps.
final class SignInFailed extends SignInStep {
  const SignInFailed(this.failure);
  final TelegramFailure failure;
}

final class TgUser {
  const TgUser({required this.id, required this.name, this.username});
  final int id;
  final String name;
  final String? username;
}

enum TgChatKind { user, group, channel }

/// Each kind numbers its chats on its own.
typedef TgChatId = ({TgChatKind kind, int id});

final class TgChat {
  const TgChat({
    required this.id,
    required this.title,
    this.forum = false,
    this.accessHash = 0,
    this.restriction,
    this.supergroup = false,
    this.bot = false,
  });
  final TgChatId id;
  final String title;

  /// A group with topics.
  final bool forum;

  /// Of [TgChatKind.channel]: a group, not a broadcast channel.
  final bool supergroup;

  /// A private chat with a bot.
  final bool bot;

  /// What an account opens a channel, a supergroup or a private chat with. 0:
  /// not known, [TelegramClient.chats] tells it.
  final int accessHash;

  /// What Telegram says of a chat it forbids on this platform, else null.
  final String? restriction;
}

final class TgChatPage {
  const TgChatPage(this.chats, {this.next});
  final List<TgChat> chats;

  /// Null on the last page.
  final String? next;
}

final class TgSearchPage {
  const TgSearchPage(this.files, this.chats, {this.oldest, this.next});
  final List<TgFile> files;

  /// The chat of every file.
  final List<TgChat> chats;

  /// When the oldest message of the page was sent, one that gave no file too.
  /// Null on an empty page.
  final DateTime? oldest;

  /// Null on the last page.
  final String? next;
}

/// The two searches that hold songs. A message is in one of them only.
enum TgFilter { music, document }

final class TgFilterPage {
  const TgFilterPage({
    required this.ids,
    required this.files,
    required this.count,
    this.inexact = false,
    this.empty = false,
  });

  /// Every message of the page, a song or not. Only an empty page is the end.
  final List<int> ids;
  final List<TgFile> files;

  /// The messages the filter holds in the whole chat.
  final int count;

  /// [count] is a guess.
  final bool inexact;

  /// A `messageEmpty` is among [ids].
  final bool empty;
}

/// A place in a change log.
final class TgMark {
  const TgMark(this.pts, {this.qts = 0, this.date = 0});
  final int pts;
  final int qts;
  final int date;
}

/// What an ask by ids brought.
final class TgIdPage {
  const TgIdPage({
    required this.files,
    required this.answered,
    required this.top,
  });

  /// Every document among them, a song or not.
  final List<TgFile> files;

  /// Ids that got an answer: a message, a service one or none.
  final int answered;

  /// The highest id asked that holds a message, 0 if none does.
  final int top;
}

final class TgChanges {
  const TgChanges({
    this.files = const [],
    this.deleted = const [],
    required this.next,
    this.done = false,
    this.tooLong = false,
  });

  /// Documents added or edited.
  final List<TgFile> files;

  /// Ids of removed messages. Those of the box name no chat.
  final List<int> deleted;
  final TgMark next;
  final bool done;

  /// The log no longer reaches back to the place asked from.
  final bool tooLong;
}

/// Who wrote to the bot. [user] holds what they typed, not cleaned.
final class TgWriter {
  const TgWriter({
    required this.user,
    required this.message,
    this.code = false,
  });
  final TgUser user;

  /// The newest of their messages; with [code], the one that holds it.
  final int message;

  /// Sent the code of the link.
  final bool code;
}

/// [next] is where the next ask starts.
typedef TgWriters = ({List<TgWriter> writers, TgMark next});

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
    this.name,
    this.title,
    this.performer,
    this.duration,
    this.date,
    this.music = false,
    this.voice = false,
    this.topic = 1,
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

  /// The file name, the title and the performer, where the message has them.
  final String? name;
  final String? title;
  final String? performer;

  /// The length the message states, for music.
  final Duration? duration;

  /// When it was posted; an edit does not move it.
  final DateTime? date;

  /// Sent as music, not as a plain document.
  final bool music;
  final bool voice;

  /// The forum topic; 1 is the general one, and every chat without topics.
  final int topic;
}

/// A link inside the text of a sponsored message: [offset] and [length] count
/// UTF-16 units, as a Dart string does.
final class TgTextLink {
  const TgTextLink(this.offset, this.length, this.url);
  final int offset;
  final int length;
  final String url;
}

/// Only [video] has sound.
enum TgAdMediaKind { photo, silentVideo, video }

/// The media of a sponsored message. [file] is a handle the client reads by
/// [TelegramClient.part] and [TelegramClient.thumbnail].
final class TgAdMedia {
  const TgAdMedia(this.kind, this.file);
  final TgAdMediaKind kind;
  final TgFile file;
}

/// One sponsored message.
final class TgSponsored {
  const TgSponsored({
    required this.randomId,
    required this.url,
    required this.title,
    required this.message,
    required this.buttonText,
    this.links = const [],
    this.photo,
    this.media,
    this.color,
    this.accent,
    this.accentDark,
    this.recommended = false,
    this.canReport = false,
    this.sponsorInfo,
    this.additionalInfo,
  });

  /// Names the message when a view, a click or a complaint is reported.
  final List<int> randomId;
  final String url;
  final String title;
  final String message;
  final String buttonText;
  final List<TgTextLink> links;

  /// The small picture, read by [TelegramClient.part].
  final TgFile? photo;
  final TgAdMedia? media;

  /// The number of the accent colour in Telegram's palette.
  final int? color;

  /// The accent as 24 bit RGB, in a light theme and in a dark one. Null for the
  /// colours 0 to 6, which the app picks itself, and when Telegram did not tell.
  final int? accent;
  final int? accentDark;

  /// Labelled "recommended" rather than "sponsored".
  final bool recommended;
  final bool canReport;
  final String? sponsorInfo;
  final String? additionalInfo;
}

/// The sponsored messages of one channel.
final class TgSponsoredPage {
  const TgSponsoredPage({
    this.ads = const [],
    this.postsBetween,
    this.firstAfterPosts,
  });
  final List<TgSponsored> ads;

  /// Posts between two of them; without it only the first is shown.
  final int? postsBetween;

  /// Posts above the first one. Null until the client reads a layer with it.
  final int? firstAfterPosts;
}

/// What a complaint about a sponsored message was answered with.
sealed class TgReportStep {
  const TgReportStep();
}

final class TgReportOption {
  const TgReportOption(this.text, this.option);
  final String text;
  final List<int> option;
}

/// Ask the user to pick one, under [title]; both are Telegram's words.
final class TgReportChoose extends TgReportStep {
  const TgReportChoose(this.title, this.options);
  final String title;
  final List<TgReportOption> options;
}

enum TgReportOutcome {
  reported,

  /// Sponsored messages are hidden for the account, in every chat.
  adsHidden,

  /// Too old, or not found: it cannot be reported any more.
  expired,

  /// Hiding sponsored messages takes Telegram Premium.
  needsPremium,
}

final class TgReportDone extends TgReportStep {
  const TgReportDone(this.outcome);
  final TgReportOutcome outcome;
}

enum TelegramFailureKind {
  /// The session is gone: sign in again.
  loginRequired,
  rateLimited,
  timeout,
  network,

  /// The chat cannot be seen.
  notFound,

  /// The access hash of the chat is missing or old: read the chat list again.
  chatUnknown,

  // Adding a channel to a bot.
  notMember,

  /// A group of the old kind: its messages have no ids of their own.
  basicGroup,

  /// The link names a person or a bot.
  notAChannel,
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

  /// Never returned by the library: for its caller.
  otherAccount,

  /// Never returned by the library: for its caller.
  notKept,

  /// Not sent: another call of this sign-in still runs.
  busy,

  /// Telegram refused what [TelegramBotChats] asked: nothing was done.
  refused,
}

/// Carries no text of the server.
final class TelegramFailure implements Exception {
  const TelegramFailure(this.kind, {this.seconds = 0, this.code = 0});
  final TelegramFailureKind kind;

  /// How long to wait, with [TelegramFailureKind.rateLimited].
  final int seconds;

  /// The number of the server's error, 0 without one.
  final int code;

  @override
  String toString() => 'TelegramFailure(${kind.name}, $seconds s, $code)';
}

/// A user Telegram says is a bot.
final class TgBot {
  const TgBot({
    required this.id,
    required this.accessHash,
    required this.name,
    this.username,
  });
  final int id;

  /// With [id], what [TelegramBotChats.openBot] takes. A secret of the account:
  /// never print or log it.
  final int accessHash;
  final String name;
  final String? username;
}

/// A message of the chat with a bot.
final class TgBotMessage {
  const TgBotMessage({
    required this.id,
    required this.fromBot,
    required this.text,
    required this.date,
    this.editDate,
    this.file,
    this.buttons = const [],
  });
  final int id;

  /// Sent by the bot, not by the account.
  final bool fromBot;
  final String text;
  final DateTime date;

  /// When it was last edited.
  final DateTime? editDate;
  final TgFile? file;

  /// Row by row.
  final List<List<TgButton>> buttons;
}

enum TgButtonKind { callback, url, buy, phone, webApp, switchInline, other }

final class TgButton {
  const TgButton(this.text, this.kind, {this.data});
  final String text;
  final TgButtonKind kind;

  /// What [TelegramBotChats.press] sends; of [TgButtonKind.callback] only.
  final List<int>? data;
}

final class TgInlineResult {
  const TgInlineResult({
    required this.id,
    this.title,
    this.description,
    this.text,
    this.photo,
  });
  final String id;
  final String? title;
  final String? description;

  /// What choosing it would send.
  final String? text;

  /// The link of its picture.
  final String? photo;
}

final class TgInlinePage {
  const TgInlinePage(this.results, {this.next});
  final List<TgInlineResult> results;

  /// The `offset` of the next page; null on the last one.
  final String? next;
}

/// The message a text became.
final class TgSent {
  const TgSent(this.message, this.date);
  final int message;
  final DateTime date;
}
