import 'dart:async';
import 'dart:math';
import 'dart:typed_data';

import '../connection_pool.dart';
import '../post_link.dart';
import '../telegram_client.dart';

/// Telegram in memory, as strict as the real one about what the sources do.
/// A login is `{'key': <text>}`; the client of a second connection with a key
/// in use revokes that key, as `AUTH_KEY_DUPLICATED` does.
final class FakeTelegram {
  /// [schedule] is the clock by which a QR link changes.
  FakeTelegram({TelegramSchedule? schedule}) : schedule = schedule ?? Timer.new;

  static const qrLife = Duration(seconds: 30);

  final TelegramSchedule schedule;

  /// What signing in an account takes; [password] null is no two-step one.
  String phone = '9996621234';
  String code = '22222';
  bool codeExpired = false;
  String? password;
  SignInCode codeStep = const SignInCode(
    via: CodeVia.app,
    kind: CodeKind.digits,
    length: 5,
  );
  TgUser user = const TgUser(id: 1111, name: 'Fake user');

  /// The id of the bot of each token, and the tokens BotFather replaced.
  final bots = <String, int>{};
  final expiredTokens = <String>{};
  int _sessions = 0;

  /// What `cancelSignIn` answers: a session may still be open.
  bool cancelLeavesSession = false;

  /// Who signed in with each key.
  final _users = <String, TgUser>{};

  /// Calls that came after the client had closed: there must be none.
  final afterClose = <String>[];
  int _links = 0;

  final _files = <(TgChatId, int), (TgFile, Uint8List)>{};
  final _inUse = <String, FakeTelegramClient>{};
  final revoked = <String>{};
  final _stale = Set<TgFile>.identity();
  final clients = <FakeTelegramClient>[];

  /// The name of each call, in order.
  final calls = <String>[];
  final parts = <({int offset, int limit})>[];

  /// What the next calls of a method throw, in order. A `close` that throws
  /// leaves the connection open.
  final failures = <String, List<Object>>{};

  /// A call of a method, `close` included, waits for its future.
  final holds = <String, Future<void>>{};

  Uint8List? cover;
  bool duplicated = false;

  // What a bot sees.
  String botUsername = 'fake_bot';

  /// The chats of whoever is signed in: for a bot the channels and groups it
  /// belongs to, for an account its dialog list, private chats among them.
  final chats = <TgChatId, TgChat>{};

  /// The chat of each username; one not in [chats] is refused as not a member.
  final usernames = <String, TgChatId>{};

  /// Usernames and ids that name a basic group or a person.
  final basicGroups = <String>{};
  final persons = <String>{};
  final topics = <(TgChatId, int), String>{};

  /// Messages without a document, a `/start` among them.
  final _texts = <(TgChatId, int)>{};

  /// The change log of each channel, and the one box of the private chats,
  /// oldest first.
  final _logs =
      <TgChatId, List<({TgChatId chat, int message, bool deleted})>>{};

  List<({TgChatId chat, int message, bool deleted})> _log(TgChatId chat) =>
      _logs[chat.kind == TgChatKind.user
              ? const (kind: TgChatKind.user, id: 0)
              : chat] ??=
          [];

  void _note(TgChatId chat, int message, {bool deleted = false}) =>
      _log(chat).add((chat: chat, message: message, deleted: deleted));

  /// A chat whose log no longer reaches back.
  final logTooLong = <TgChatId>{};
  static const logPage = 100;

  /// Logs that leave out this many of their first entries, and that end this
  /// many before the place `mark` tells, without saying so.
  final logShort = <TgChatId, int>{};
  final logBehind = <TgChatId, int>{};

  /// Asks by id the bot may make before it is told to wait.
  /// The allowance comes back [idWait] seconds after it ran out.
  int idAsks = 10;
  int idBurst = 10;
  int idWait = 8;
  Timer? _recovery;

  /// Ids an ask by id leaves without an answer.
  final unanswered = <int>{};
  final asked = <List<int>>[];

  /// Who writes to the bot, where the default name will not do.
  final people = <int, TgUser>{};

  /// The `pts` each `startedBy` asked from.
  final askedFrom = <int>[];

  /// What [start] sent: the sender, its id, the text, its place in the box.
  final starts = <({int user, int message, String text, int at})>[];

  void join(
    TgChatId chat,
    String title, {
    bool forum = false,
    bool supergroup = false,
    String? restriction,
  }) => chats[chat] = TgChat(
    id: chat,
    title: title,
    forum: forum,
    accessHash: chat.kind == TgChatKind.channel ? 1000 + chat.id : 0,
    restriction: restriction,
    supergroup: supergroup,
  );

  // Sponsored messages.
  final ads = <TgChatId, TgSponsoredPage>{};
  final viewed = <TgSponsored>[];
  final clicked = <({TgSponsored post, bool media, bool fullscreen})>[];
  final reported = <({TgSponsored post, List<int> option})>[];

  /// The accents of each colour from 7 on. A connection asks for them once, as
  /// `peerColors`, so that `failures` can refuse them.
  final peerColors = <int, ({int light, int dark})>{};

  /// The answers to the next complaints, in order.
  final reportSteps = <TgReportStep>[];

  // What an account sees.

  /// Sessions of accounts: theirs are the only ones that may call what only an
  /// account does, and they may call nothing of a bot.
  final accountKeys = <String>{'fake-account'};

  /// Chats a fault of which fails every request about them.
  final spoiled = <TgChatId, TelegramFailureKind>{};

  /// Channels the server has no dialog for: `marks` leaves them out.
  final noDialog = <TgChatId>{};
  int chatPage = 100;

  /// Lengths the next full searches are cut to: short pages.
  final shortPages = <int>[];

  /// How many of the next searches answer with nothing, the total unchanged.
  int emptyAnswers = 0;

  /// Runs before each search is answered.
  void Function(TgChatId chat, TgFilter filter, int? before)? onSearch;

  /// How many of the next first searches of a filter say it holds nothing.
  final blankAnswers = <TgFilter, int>{};

  /// Messages the client cannot read: the page that holds one fails.
  final unreadable = <(TgChatId, int)>{};

  /// Pages start this many messages too high.
  int overlap = 0;

  /// Messages that are counted and never sent.
  final hidden = <(TgChatId, int)>{};

  /// Chats whose totals are guesses, or count this many more than they hold.
  final inexact = <TgChatId>{};
  final extraCount = <TgChatId, int>{};

  /// Ids answered as `messageEmpty`.
  final emptyMessages = <(TgChatId, int)>{};

  final searches =
      <({TgChatId chat, TgFilter filter, int? before, int limit})>[];
  final markBatches = <List<TgChatId>>[];

  /// Requests left before every one of them is refused, on any command; null
  /// is no limit. It comes back [waitSeconds] after it ran out.
  int? allowance;
  int allowanceBurst = 10;
  int waitSeconds = 8;
  Timer? _allowed;

  /// A message with no document.
  void say(TgChatId chat, int message) {
    _texts.add((chat, message));
    _note(chat, message);
  }

  /// [user] sends [text] to the bot; answers the id of the message. Ids of
  /// private chats are one row for all of them.
  int start(int user, String text, int message) {
    final chat = (kind: TgChatKind.user, id: user);
    say(chat, message);
    starts.add((
      user: user,
      message: message,
      text: text,
      at: _log(chat).length,
    ));
    return message;
  }

  bool _holds(TgChatId chat, int message) =>
      _files.containsKey((chat, message)) || _texts.contains((chat, message));

  int _newest(TgChatId chat) => [
    ..._files.keys,
    ..._texts,
  ].where((m) => m.$1 == chat).fold(0, (top, m) => max(top, m.$2));

  FakeTelegramClient client() {
    final client = FakeTelegramClient._(this);
    clients.add(client);
    return client;
  }

  /// Posts a message, or edits the one with its id.
  void post(TgFile file, List<int> bytes) {
    _files[(file.chat, file.message)] = (file, Uint8List.fromList(bytes));
    _note(file.chat, file.message);
  }

  void delete(TgChatId chat, int message) {
    final file = _files.remove((chat, message));
    if (_texts.remove((chat, message)) || file != null) {
      _note(chat, message, deleted: true);
    }
  }

  int count(String method) => calls.where((c) => c == method).length;
}

enum _Stage { start, code, password, qr, done }

final class FakeTelegramClient implements TelegramClient {
  FakeTelegramClient._(this._server);

  final FakeTelegram _server;
  final _changes = StreamController<TelegramLogin>.broadcast(sync: true);
  final _shutting = Completer<void>();
  String? _key;
  bool closed = false;
  bool _opened = false;
  _Stage _stage = _Stage.start;

  /// A client signs in as one of the two.
  bool? _bot;
  StreamController<SignInStep>? _qr;
  Timer? _rotate;

  /// What [open] was given.
  TelegramLogin? openedWith;

  /// The access hashes this connection knows.
  final _known = <TgChatId, int>{};

  Future<void> _call(String method) async {
    if (closed) _server.afterClose.add(method);
    if (closed || !_opened) throw StateError('$method: not connected');
    _server.calls.add(method);
    final hold = _server.holds[method];
    if (hold != null) await Future.any([hold, _shutting.future]);
    if (_shutting.isCompleted) {
      throw const TelegramFailure(TelegramFailureKind.closed);
    }
    if (_server.revoked.contains(_key)) {
      throw const TelegramFailure(TelegramFailureKind.loginRequired);
    }
    final failures = _server.failures[method];
    if (failures != null && failures.isNotEmpty) throw failures.removeAt(0);
    if (_server.allowance == null || method == 'open') return;
    if (_server.allowance == 0) {
      _server._allowed ??= _server.schedule(
        Duration(seconds: _server.waitSeconds),
        () {
          _server._allowed = null;
          _server.allowance = _server.allowanceBurst;
        },
      );
      throw TelegramFailure(
        TelegramFailureKind.rateLimited,
        seconds: _server.waitSeconds,
      );
    }
    _server.allowance = _server.allowance! - 1;
  }

  @override
  Future<void> open(TelegramLogin? login) async {
    if (closed || _opened) throw StateError('open: used client');
    _opened = true;
    openedWith = login;
    if (login != null) {
      _stage = _Stage.done;
      _use(login.auth['key']! as String);
    }
    await _call('open');
  }

  void _use(String key) {
    _key = key;
    if (_server._inUse.containsKey(key)) {
      _server.duplicated = true;
      _server.revoked.add(key);
    } else {
      _server._inUse[key] = this;
    }
  }

  Future<void> _signing(
    String method,
    Set<_Stage> at, {
    bool bot = false,
  }) async {
    await _call(method);
    if (!at.contains(_stage) || (_bot ?? bot) != bot) {
      throw StateError('$method: not at this step');
    }
    _bot = bot;
  }

  SignInStep _done(TgUser user) {
    _stage = _Stage.done;
    final key = 'fake-session-${++_server._sessions}';
    if (_bot != true) _server.accountKeys.add(key);
    _use(key);
    _server._users[key] = user;
    changeLogin({'key': key});
    return SignInDone(user);
  }

  SignInStep _firstFactorPassed() {
    if (_server.password == null) return _done(_server.user);
    _stage = _Stage.password;
    return const SignInPassword(hint: 'Fake hint');
  }

  @override
  Future<SignInStep> signInBot(String token) async {
    await _signing('signInBot', {_Stage.start}, bot: true);
    if (_server.expiredTokens.contains(token)) {
      throw const TelegramFailure(TelegramFailureKind.tokenExpired);
    }
    final id = _server.bots[token];
    if (id == null) throw const TelegramFailure(TelegramFailureKind.badToken);
    return _done(
      TgUser(id: id, name: 'Fake bot', username: _server.botUsername),
    );
  }

  @override
  Future<SignInStep> sendCode(String phone) async {
    await _signing('sendCode', {_Stage.start});
    if (phone != _server.phone) {
      throw const TelegramFailure(TelegramFailureKind.phoneInvalid);
    }
    _stage = _Stage.code;
    return _server.codeStep;
  }

  @override
  Future<SignInStep> resendCode() async {
    await _signing('resendCode', {_Stage.code});
    if (!_server.codeStep.canResend) throw StateError('resendCode: no next');
    _server.codeExpired = false;
    return _server.codeStep;
  }

  @override
  Future<SignInStep> submitCode(String code) async {
    await _signing('submitCode', {_Stage.code});
    if (_server.codeExpired) {
      throw const TelegramFailure(TelegramFailureKind.codeExpired);
    }
    if (code != _server.code) {
      throw const TelegramFailure(TelegramFailureKind.codeInvalid);
    }
    return _firstFactorPassed();
  }

  @override
  Future<SignInStep> submitPassword(String password) async {
    await _signing('submitPassword', {_Stage.password});
    if (password != _server.password) {
      throw const TelegramFailure(TelegramFailureKind.passwordInvalid);
    }
    return _done(_server.user);
  }

  @override
  Stream<SignInStep> qr() {
    final out = _qr = StreamController<SignInStep>();
    out.onListen = () async {
      try {
        await _signing('qr', {_Stage.start, _Stage.qr});
        _stage = _Stage.qr;
        _showLink();
      } catch (error) {
        out.addError(error);
        unawaited(out.close());
      }
    };
    return out.stream;
  }

  void _showLink() {
    if (closed) return;
    _qr!.add(
      SignInQr(
        'tg://login?token=fake-${++_server._links}',
        left: FakeTelegram.qrLife,
      ),
    );
    _rotate = _server.schedule(FakeTelegram.qrLife, _showLink);
  }

  /// Another device scans the link shown now.
  void scan() {
    if (_stage != _Stage.qr) throw StateError('scan: no link');
    _rotate?.cancel();
    _qr!.add(_firstFactorPassed());
  }

  @override
  Future<bool> cancelSignIn() async {
    await _call('cancelSignIn');
    _rotate?.cancel();
    unawaited(_qr?.close());
    return _server.cancelLeavesSession;
  }

  @override
  Stream<TelegramLogin> get loginChanges => _changes.stream;

  void changeLogin(Map<String, Object?> auth) =>
      _changes.add(TelegramLogin(auth));

  @override
  Future<TgUser> me() async {
    await _call('me');
    if (_server.accountKeys.contains(_key)) {
      return _server._users[_key] ?? _server.user;
    }
    return _server._users[_key] ??
        TgUser(
          id: _server.user.id,
          name: _server.user.name,
          username: _server.botUsername,
        );
  }

  @override
  Future<void> logOut() async {
    await _call('logOut');
    if (_key == null) throw StateError('logOut: not signed in');
    _server.revoked.add(_key!);
  }

  @override
  Future<TgFile?> file(TgChatId chat, int message) async {
    await _call('file');
    if (_server.accountKeys.contains(_key)) _open(chat);
    var f = _server._files[(chat, message)]?.$1;
    // Asked by the id alone: these chats share one row of ids.
    if (f == null && chat.kind != TgChatKind.channel) {
      for (final MapEntry(key: (of, id), value: (file, _))
          in _server._files.entries) {
        if (id == message && of.kind != TgChatKind.channel) f = file;
      }
    }
    return f == null ? null : _copy(f);
  }

  /// A new object each time: a new file reference.
  static TgFile _copy(TgFile f) => TgFile(
    chat: f.chat,
    message: f.message,
    documentId: f.documentId,
    size: f.size,
    mimeType: f.mimeType,
    restricted: f.restricted,
    noForwards: f.noForwards,
    ttlPeriod: f.ttlPeriod,
    ttlSeconds: f.ttlSeconds,
    name: f.name,
    title: f.title,
    performer: f.performer,
    duration: f.duration,
    date: f.date,
    music: f.music,
    voice: f.voice,
    topic: f.topic,
  );

  /// A bot call on a session that signed in as an account fails, as the other
  /// way round does at a sign-in.
  Future<void> _asBot(String method) async {
    await _call(method);
    if (_server.accountKeys.contains(_key)) {
      throw StateError('$method: not a bot');
    }
  }

  Future<void> _asAccount(String method) async {
    await _call(method);
    if (!_server.accountKeys.contains(_key)) {
      throw StateError('$method: not an account');
    }
  }

  /// What a request about [chat] meets before its answer.
  void _open(TgChatId chat) {
    if (_server.spoiled[chat] case final kind?) throw TelegramFailure(kind);
    if (chat.kind == TgChatKind.user) return;
    final found = _server.chats[chat];
    if (found == null || found.restriction != null) {
      throw const TelegramFailure(TelegramFailureKind.notFound);
    }
    if (chat.kind == TgChatKind.channel && _known[chat] != found.accessHash) {
      throw const TelegramFailure(TelegramFailureKind.chatUnknown);
    }
  }

  @override
  Future<TgChatPage> chats({String? token}) async {
    await _asAccount('chats');
    final all = _server.chats.values.toList();
    final from = int.parse(token ?? '0');
    final to = min(from + _server.chatPage, all.length);
    final page = all.sublist(from, to);
    remember({
      for (final chat in page)
        if (chat.id.kind == TgChatKind.channel) chat.id: chat.accessHash,
    });
    return TgChatPage(page, next: to < all.length ? '$to' : null);
  }

  @override
  void remember(Map<TgChatId, int> hashes) => _known.addAll(hashes);

  @override
  Future<Map<TgChatId, int>> marks(List<TgChatId> chats) async {
    await _asAccount('marks');
    if (chats.length > 100) throw StateError('marks: too many chats');
    _server.markBatches.add(chats);
    chats.forEach(_open);
    return {
      for (final chat in chats)
        if (!_server.noDialog.contains(chat))
          chat: chat.kind == TgChatKind.channel
              ? _server._log(chat).length + 1
              : _server._newest(chat),
    };
  }

  /// The documents of [chat] under [filter], or all of them, newest first.
  List<TgFile> _documents(TgChatId chat, [TgFilter? filter]) => [
    for (final (file, _) in _server._files.values)
      if (file.chat == chat &&
          !file.voice &&
          (filter == null || file.music == (filter == TgFilter.music)))
        file,
  ]..sort((a, b) => b.message.compareTo(a.message));

  @override
  Future<TgFilterPage> files(
    TgChatId chat,
    TgFilter filter, {
    int? before,
    int limit = 100,
  }) async {
    await _asAccount('files');
    _open(chat);
    if (limit > 100) throw StateError('files: too many');
    _server.searches.add((
      chat: chat,
      filter: filter,
      before: before,
      limit: limit,
    ));
    _server.onSearch?.call(chat, filter, before);
    final blank = _server.blankAnswers[filter] ?? 0;
    if (blank > 0 && before == null) {
      _server.blankAnswers[filter] = blank - 1;
      return const TgFilterPage(ids: [], files: [], count: 0);
    }
    final documents = {
      for (final file in _documents(chat, filter)) file.message: file,
    };
    final empty = [
      if (filter == TgFilter.document)
        for (final (of, id) in _server.emptyMessages)
          if (of == chat) id,
    ];
    final all = [...documents.keys, ...empty]..sort((a, b) => b.compareTo(a));
    final count = all.length + (_server.extraCount[chat] ?? 0);
    final inexact = _server.inexact.contains(chat);
    var older = [
      for (final id in all)
        if ((before == null || id < before) &&
            !_server.hidden.contains((chat, id)))
          id,
    ];
    if (before != null && _server.overlap > 0) {
      older = [
        ...all
            .where((id) => id >= before)
            .toList()
            .reversed
            .take(_server.overlap)
            .toList()
            .reversed,
        ...older,
      ];
    }
    if (_server.emptyAnswers > 0) {
      _server.emptyAnswers--;
      older = [];
    }
    var length = limit;
    if (limit == 100 && older.isNotEmpty && _server.shortPages.isNotEmpty) {
      length = _server.shortPages.removeAt(0);
    }
    final ids = older.take(length).toList();
    if (ids.any((id) => _server.unreadable.contains((chat, id)))) {
      throw const TelegramFailure(TelegramFailureKind.protocol);
    }
    return TgFilterPage(
      ids: ids,
      files: [
        for (final id in ids)
          if (documents[id] case final file?) _copy(file),
      ],
      count: count,
      inexact: inexact,
      empty: ids.any(empty.contains),
    );
  }

  @override
  Future<List<TgFile>> filesBefore(TgChatId chat, int message) async {
    await _asAccount('filesBefore');
    _open(chat);
    return [
      for (final file in _documents(
        chat,
      ).where((file) => file.message <= message).take(100))
        _copy(file),
    ];
  }

  @override
  Future<TgChat> chatOf(TgPostLink link) async {
    await _asBot('chatOf');
    const no = TelegramFailure(TelegramFailureKind.notMember);
    final name = link.username;
    if (_server.basicGroups.contains(name)) {
      throw const TelegramFailure(TelegramFailureKind.basicGroup);
    }
    if (_server.persons.contains(name)) {
      throw const TelegramFailure(TelegramFailureKind.notAChannel);
    }
    final id = name == null
        ? (kind: TgChatKind.channel, id: link.channel!)
        : _server.usernames[name];
    if (id == null) {
      throw const TelegramFailure(TelegramFailureKind.notFound);
    }
    return _server.chats[id] ?? (throw no);
  }

  @override
  Future<List<TgChat>> channels(List<TgChatId> chats) async {
    await _asBot('channels');
    return [for (final id in chats) ?_server.chats[id]];
  }

  @override
  Future<TgIdPage> messagesById(TgChatId chat, List<int> ids) async {
    await _asBot('messagesById');
    if (chat.kind != TgChatKind.user && !_server.chats.containsKey(chat)) {
      throw const TelegramFailure(TelegramFailureKind.notFound);
    }
    if (ids.length > 100) throw StateError('messagesById: too many ids');
    if (_server.idAsks == 0) {
      _server._recovery ??= _server.schedule(
        Duration(seconds: _server.idWait),
        () {
          _server._recovery = null;
          _server.idAsks = _server.idBurst;
        },
      );
      throw TelegramFailure(
        TelegramFailureKind.rateLimited,
        seconds: _server.idWait,
      );
    }
    _server.idAsks--;
    _server.asked.add(ids);
    final files = <TgFile>[];
    var top = 0;
    for (final id in ids) {
      if (_server.unanswered.contains(id)) continue;
      final file = _server._files[(chat, id)]?.$1;
      if (file != null) files.add(_copy(file));
      // Private chats share one row of ids.
      final held = chat.kind == TgChatKind.user
          ? _server._texts.any(
                  (m) => m.$1.kind == TgChatKind.user && m.$2 == id,
                ) ||
                _server._files.keys.any(
                  (m) => m.$1.kind == TgChatKind.user && m.$2 == id,
                )
          : _server._holds(chat, id);
      if (held && id > top) top = id;
    }
    return TgIdPage(
      files: files,
      answered: ids.where((id) => !_server.unanswered.contains(id)).length,
      top: top,
    );
  }

  void _member(TgChatId chat) {
    if (chat.kind != TgChatKind.user && !_server.chats.containsKey(chat)) {
      throw const TelegramFailure(TelegramFailureKind.notFound);
    }
  }

  /// The place after the last entry, counted from 1.
  @override
  Future<TgMark> mark([TgChatId? channel]) async {
    await _asBot('mark');
    final chat = channel ?? (kind: TgChatKind.user, id: 0);
    _member(chat);
    return TgMark(_server._log(chat).length + 1);
  }

  @override
  Future<TgChanges> changes(TgChatId chat, TgMark since) async {
    await _asBot('changes');
    _member(chat);
    final log = _server._log(chat);
    if (_server.logTooLong.contains(chat)) {
      return TgChanges(next: TgMark(log.length + 1), tooLong: true);
    }
    final end = max(0, log.length - (_server.logBehind[chat] ?? 0));
    final from = min(since.pts - 1, end);
    final to = min(from + FakeTelegram.logPage, end);
    final page = log.sublist(
      min(to, max(from, _server.logShort[chat] ?? 0)),
      to,
    );
    return TgChanges(
      files: [
        for (final entry in page)
          if (!entry.deleted)
            if (_server._files[(entry.chat, entry.message)] case final file?)
              _copy(file.$1),
      ],
      deleted: [
        for (final entry in page)
          if (entry.deleted) entry.message,
      ],
      next: TgMark(to + 1),
      done: to == end,
    );
  }

  @override
  Future<TgWriters> startedBy(String code, TgMark since) async {
    await _asBot('startedBy');
    _server.askedFrom.add(since.pts);
    const box = (kind: TgChatKind.user, id: 0);
    if (_server.logTooLong.contains(box)) {
      return (
        writers: const <TgWriter>[],
        next: TgMark(_server._log(box).length + 1),
      );
    }
    final writers = <int, TgWriter>{};
    for (final start in _server.starts) {
      if (start.at < since.pts) continue;
      final writer = TgWriter(
        user:
            _server.people[start.user] ??
            TgUser(id: start.user, name: 'Fake person'),
        message: start.message,
        code: start.text == '/start $code',
      );
      if (writer.code) return (writers: [writer], next: since);
      writers[start.user] = writer;
    }
    return (writers: [...writers.values], next: since);
  }

  @override
  Future<Map<int, String>> topicTitles(TgChatId chat, List<int> topics) async {
    await _asBot('topicTitles');
    if (!(_server.chats[chat]?.forum ?? false)) {
      throw const TelegramFailure(TelegramFailureKind.protocol);
    }
    return {for (final topic in topics) topic: ?_server.topics[(chat, topic)]};
  }

  @override
  Future<Uint8List> part(TgFile file, int offset, int limit) async {
    const expired = TelegramFailure(TelegramFailureKind.fileReferenceExpired);
    if (_server._stale.contains(file)) throw expired;
    try {
      await _call('part');
    } on TelegramFailure catch (failure) {
      if (failure.kind == expired.kind) _server._stale.add(file);
      rethrow;
    }
    _server.parts.add((offset: offset, limit: limit));
    const block = 1024 * 1024;
    if (offset < 0 ||
        offset % 1024 != 0 ||
        limit <= 0 ||
        limit % 1024 != 0 ||
        offset % block + limit > block) {
      throw const TelegramFailure(TelegramFailureKind.protocol);
    }
    final current = _server._files[(file.chat, file.message)];
    if (current == null || current.$1.documentId != file.documentId) {
      throw expired;
    }
    final bytes = current.$2;
    final from = min(offset, bytes.length);
    return bytes.sublist(from, min(offset + limit, bytes.length));
  }

  @override
  Future<Uint8List?> thumbnail(TgFile file) async {
    await _call('thumbnail');
    return _server.cover;
  }

  @override
  Future<TgSponsoredPage> sponsored(TgChatId chat) async {
    await _asAccount('sponsored');
    _open(chat);
    final page = _server.ads[chat] ?? const TgSponsoredPage();
    if (!page.ads.any((ad) => (ad.color ?? 0) >= 7)) return page;
    final colors = await (_palette ??= _peerColors());
    return TgSponsoredPage(
      ads: [for (final ad in page.ads) _painted(ad, colors[ad.color])],
      postsBetween: page.postsBetween,
      firstAfterPosts: page.firstAfterPosts,
    );
  }

  Future<Map<int, ({int light, int dark})>>? _palette;

  Future<Map<int, ({int light, int dark})>> _peerColors() async {
    try {
      await _call('peerColors');
      return _server.peerColors;
    } on TelegramFailure {
      return const {};
    }
  }

  static TgSponsored _painted(
    TgSponsored ad,
    ({int light, int dark})? accent,
  ) => accent == null
      ? ad
      : TgSponsored(
          randomId: ad.randomId,
          url: ad.url,
          title: ad.title,
          message: ad.message,
          buttonText: ad.buttonText,
          links: ad.links,
          photo: ad.photo,
          media: ad.media,
          color: ad.color,
          accent: accent.light,
          accentDark: accent.dark,
          recommended: ad.recommended,
          canReport: ad.canReport,
          sponsorInfo: ad.sponsorInfo,
          additionalInfo: ad.additionalInfo,
        );

  @override
  Future<void> sponsoredViewed(TgSponsored post) async {
    await _asAccount('sponsoredViewed');
    _server.viewed.add(post);
  }

  @override
  Future<void> sponsoredClicked(
    TgSponsored post, {
    bool media = false,
    bool fullscreen = false,
  }) async {
    await _asAccount('sponsoredClicked');
    _server.clicked.add((post: post, media: media, fullscreen: fullscreen));
  }

  @override
  Future<TgReportStep> reportSponsored(
    TgSponsored post,
    List<int> option,
  ) async {
    await _asAccount('reportSponsored');
    _server.reported.add((post: post, option: option));
    return _server.reportSteps.removeAt(0);
  }

  @override
  Future<void> close() async {
    if (closed) throw StateError('close: already closed');
    closed = true;
    _rotate?.cancel();
    _server.calls.add('close');
    if (!_shutting.isCompleted) _shutting.complete();
    await _server.holds['close'];
    final failures = _server.failures['close'];
    if (failures != null && failures.isNotEmpty) {
      closed = false;
      throw failures.removeAt(0);
    }
    if (_server._inUse[_key] == this) _server._inUse.remove(_key);
  }
}
