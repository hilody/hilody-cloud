import 'dart:async';
import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter/foundation.dart' show visibleForTesting;
import 'package:flutter/widgets.dart'
    show AppLifecycleListener, AppLifecycleState, WidgetsBinding;
import 'package:hilody_telegram_native/telegram_client.dart';

import 'convert.dart';
import 'rust/api/client.dart';
import 'rust/api/types.dart';
import 'rust/frb_generated.dart';

/// The name of the library this package builds: `lib<name>.so`. It sits beside
/// the app's own bridge, so the two must never share a name.
const telegramBridgeLibrary = 'hilody_telegram_bridge';

Future<void>? _library;

/// Loads the library once. A failed load is tried again by the next call.
Future<void> _load() async {
  try {
    await (_library ??= TelegramRustLib.init());
  } catch (_) {
    _library = null;
    rethrow;
  }
}

/// The version of the library; calling it proves that it loads.
Future<String> telegramNativeVersion() async {
  try {
    await _load();
    return bridgeVersion();
  } catch (error) {
    throw failureOf(error);
  }
}

/// One connection to the real Telegram servers. Every failure of the library or
/// of the bindings is a `network` one: it blames no chat.
final class NativeTelegramClient
    implements TelegramClient, TelegramSearch, TelegramBotChats {
  NativeTelegramClient({required int apiId, required String apiHash})
    : this.over(() async {
        await _load();
        return BridgeClient(apiId: apiId, apiHash: apiHash);
      });

  @visibleForTesting
  NativeTelegramClient.over(this._open);

  static const _closedFailure = TelegramFailure(TelegramFailureKind.closed);

  final Future<BridgeClient> Function() _open;
  Future<BridgeClient>? _starting;
  BridgeClient? _bridge;

  /// Hashes remembered before the library was loaded.
  final _hashes = <TgChatId, int>{};

  /// One listener; what comes before it listens is kept for it.
  final _logins = StreamController<TelegramLogin>();

  /// Completes once the bridge has sent its last change.
  final _drained = Completer<void>();

  /// Where the bytes of each file are. Shared by all clients, so that a file
  /// from an earlier client of the same account can still be read.
  static final _handles = Expando<HandleDto>();

  bool _closed = false;
  Future<void>? _closing;

  /// Holds [qr] while the app is out of sight: true once it shows again, false
  /// when the wait is given up.
  Completer<bool>? _wake;
  int _givenUp = 0;

  void _rouse(bool shown) {
    final wake = _wake;
    _wake = null;
    wake?.complete(shown);
  }

  /// `detached`: the window is gone while the app plays on.
  static bool _seen(AppLifecycleState? state) => switch (state) {
    AppLifecycleState.hidden ||
    AppLifecycleState.paused ||
    AppLifecycleState.detached => false,
    _ => true,
  };

  /// No new link is asked for while nobody can see it.
  Future<bool> _shown() async {
    if (_seen(WidgetsBinding.instance.lifecycleState)) return true;
    final wake = _wake = Completer<bool>();
    // Not `onShow`: a new window goes from `detached` straight to `resumed`.
    final app = AppLifecycleListener(
      onStateChange: (state) {
        if (_seen(state)) _rouse(true);
      },
    );
    try {
      return await wake.future;
    } finally {
      app.dispose();
    }
  }

  Future<BridgeClient> _start() async {
    try {
      // `sync`: a factory that throws at once still fails after `_starting` is set.
      final bridge = await Future.sync(_open);
      bridge.changes().listen(_changed, onDone: _drained.complete);
      if (_hashes.isNotEmpty) bridge.remember(hashes: hashesOf(_hashes));
      return _bridge = bridge;
    } catch (_) {
      _starting = null;
      rethrow;
    }
  }

  void _changed(Uint8List stored) => _logins.add(
    TelegramLogin(jsonDecode(utf8.decode(stored)) as Map<String, Object?>),
  );

  Future<T> _run<T>(Future<T> Function(BridgeClient bridge) call) async {
    try {
      if (_closed) throw _closedFailure;
      final bridge = await (_starting ??= _start());
      if (_closed) throw _closedFailure;
      return await call(bridge);
    } catch (error) {
      throw failureOf(error);
    }
  }

  Future<SignInStep> _step(
    Future<SignInStepDto> Function(BridgeClient bridge) call,
  ) => _run((bridge) async => stepOf(await call(bridge)));

  TgFile _file(FileDto dto) {
    final file = fileOf(dto);
    _handles[file] = dto.handle;
    return file;
  }

  List<TgFile> _files(List<FileDto> files) => [
    for (final file in files) _file(file),
  ];

  /// A file from elsewhere has no handle: as with an old reference, the caller
  /// reads its message again.
  HandleDto _handle(TgFile file) =>
      _handles[file] ??
      (throw const TelegramFailure(TelegramFailureKind.fileReferenceExpired));

  @override
  Future<void> open(TelegramLogin? login) => _run(
    (bridge) => bridge.open(
      login: login == null ? null : utf8.encode(jsonEncode(login.auth)),
    ),
  );

  @override
  Stream<TelegramLogin> get loginChanges => _logins.stream;

  @override
  Future<TgUser> me() => _run((bridge) async => userOf(await bridge.me()));

  @override
  Future<void> logOut() => _run((bridge) => bridge.logOut());

  @override
  Future<SignInStep> signInBot(String token) =>
      _step((bridge) => bridge.signInBot(token: token));

  @override
  Future<SignInStep> sendCode(String phone) =>
      _step((bridge) => bridge.sendCode(phone: phone));

  @override
  Future<SignInStep> resendCode() => _step((bridge) => bridge.resendCode());

  @override
  Future<SignInStep> submitCode(String code) =>
      _step((bridge) => bridge.submitCode(code: code));

  @override
  Future<SignInStep> submitPassword(String password) =>
      _step((bridge) => bridge.submitPassword(password: password));

  @override
  Stream<SignInStep> qr() {
    late final StreamController<SignInStep> out;
    var listening = true;
    out = StreamController(
      onListen: () async {
        final given = _givenUp;
        try {
          while (listening && await _shown() && given == _givenUp) {
            final step = await _step((bridge) => bridge.qrNext());
            out.add(step);
            if (step is! SignInQr) break;
          }
        } catch (error) {
          if (listening) out.addError(error);
        }
        unawaited(out.close());
      },
      // The call that waits runs out by itself; no other is made.
      onCancel: () {
        listening = false;
        _rouse(false);
      },
    );
    return out.stream;
  }

  @override
  Future<bool> cancelSignIn() async {
    _givenUp++;
    _rouse(false);
    // Nothing was ever started.
    if (_starting == null && !_closed) return false;
    return _run((bridge) => bridge.cancelSignIn());
  }

  @override
  Future<TgFile?> file(TgChatId chat, int message) => _run((bridge) async {
    final file = await bridge.file(chat: chatIdDto(chat), message: message);
    return file == null ? null : _file(file);
  });

  @override
  Future<Uint8List> part(TgFile file, int offset, int limit) => _run(
    (bridge) =>
        bridge.readPart(handle: _handle(file), offset: offset, limit: limit),
  );

  @override
  Future<Uint8List?> thumbnail(TgFile file) =>
      _run((bridge) => bridge.thumbnail(handle: _handle(file)));

  @override
  Future<TgChat> chatOf(TgPostLink link) => _run(
    (bridge) async => chatFrom(
      await bridge.chatOf(username: link.username, channel: link.channel),
    ),
  );

  @override
  Future<List<TgChat>> channels(List<TgChatId> chats) => _run(
    (bridge) async => [
      for (final chat in await bridge.channels(chats: chatIdDtos(chats)))
        chatFrom(chat),
    ],
  );

  @override
  Future<TgIdPage> messagesById(TgChatId chat, List<int> ids) =>
      _run((bridge) async {
        final page = await bridge.messagesById(chat: chatIdDto(chat), ids: ids);
        return TgIdPage(
          files: _files(page.files),
          answered: page.answered,
          top: page.top,
        );
      });

  @override
  Future<TgMark> mark([TgChatId? channel]) => _run(
    (bridge) async => markOf(
      await bridge.mark(channel: channel == null ? null : chatIdDto(channel)),
    ),
  );

  @override
  Future<TgChanges> changes(TgChatId chat, TgMark since) =>
      _run((bridge) async {
        final changes = await bridge.changesSince(
          chat: chatIdDto(chat),
          since: markDto(since),
        );
        return TgChanges(
          files: _files(changes.files),
          deleted: changes.deleted,
          next: markOf(changes.next),
          done: changes.done,
          tooLong: changes.tooLong,
        );
      });

  @override
  Future<TgWriters> startedBy(String code, TgMark since) =>
      _run((bridge) async {
        final found = await bridge.startedBy(code: code, since: markDto(since));
        return (
          writers: [
            for (final writer in found.writers)
              TgWriter(
                user: userOf(writer.user),
                message: writer.message,
                code: writer.code,
              ),
          ],
          next: markOf(found.next),
        );
      });

  @override
  Future<Map<int, String>> topicTitles(TgChatId chat, List<int> topics) => _run(
    (bridge) => bridge.topicTitles(chat: chatIdDto(chat), topics: topics),
  );

  @override
  Future<TgChatPage> chats({String? token}) => _run((bridge) async {
    final page = await bridge.chats(token: token);
    return TgChatPage([
      for (final chat in page.chats) chatFrom(chat),
    ], next: page.next);
  });

  @override
  void remember(Map<TgChatId, int> hashes) {
    final bridge = _bridge;
    if (bridge == null) {
      _hashes.addAll(hashes);
    } else if (!_closed) {
      try {
        bridge.remember(hashes: hashesOf(hashes));
      } catch (error) {
        throw failureOf(error);
      }
    }
  }

  @override
  Future<Map<TgChatId, int>> marks(List<TgChatId> chats) => _run(
    (bridge) async => {
      for (final (chat, number) in await bridge.marks(chats: chatIdDtos(chats)))
        chatIdOf(chat): number,
    },
  );

  @override
  Future<TgFilterPage> files(
    TgChatId chat,
    TgFilter filter, {
    int? before,
    int limit = 100,
    String query = '',
  }) => _run((bridge) async {
    final page = await bridge.files(
      chat: chatIdDto(chat),
      filter: filterDto(filter),
      before: before,
      limit: limit,
      query: query,
    );
    return TgFilterPage(
      ids: page.ids,
      files: _files(page.files),
      count: page.count,
      inexact: page.inexact,
      empty: page.empty,
    );
  });

  @override
  Future<TgSearchPage> searchAll(
    String query,
    TgFilter filter, {
    String? token,
    int limit = 100,
  }) => _run((bridge) async {
    final page = await bridge.searchAll(
      query: query,
      filter: filterDto(filter),
      token: token,
      limit: limit,
    );
    final oldest = page.oldest;
    return TgSearchPage(
      _files(page.files),
      [for (final chat in page.chats) chatFrom(chat)],
      oldest: oldest == null ? null : timeOf(oldest),
      next: page.next,
    );
  });

  @override
  Future<List<TgFile>> filesBefore(TgChatId chat, int message) => _run(
    (bridge) async => _files(
      await bridge.filesBefore(chat: chatIdDto(chat), message: message),
    ),
  );

  @override
  Future<TgSponsoredPage> sponsored(TgChatId chat) => _run((bridge) async {
    final page = await bridge.sponsored(chat: chatIdDto(chat));
    return TgSponsoredPage(
      ads: [
        for (final ad in page.ads)
          sponsoredOf(
            ad,
            photo: ad.photo == null ? null : _file(ad.photo!),
            media: ad.media == null
                ? null
                : TgAdMedia(
                    adMediaKindOf(ad.media!.kind),
                    _file(ad.media!.file),
                  ),
          ),
      ],
      postsBetween: page.postsBetween,
      firstAfterPosts: page.firstAfterPosts,
    );
  });

  @override
  Future<void> sponsoredViewed(TgSponsored post) =>
      _run((bridge) => bridge.sponsoredViewed(randomId: post.randomId));

  @override
  Future<void> sponsoredClicked(
    TgSponsored post, {
    bool media = false,
    bool fullscreen = false,
  }) => _run(
    (bridge) => bridge.sponsoredClicked(
      randomId: post.randomId,
      media: media,
      fullscreen: fullscreen,
    ),
  );

  @override
  Future<TgReportStep> reportSponsored(TgSponsored post, List<int> option) =>
      _run(
        (bridge) async => reportStepOf(
          await bridge.reportSponsored(randomId: post.randomId, option: option),
        ),
      );

  TgBotMessage _botMessage(BotMessageDto dto) {
    final file = dto.file;
    return botMessageOf(dto, file: file == null ? null : _file(file));
  }

  @override
  Future<TgBot> findBot(String username) =>
      _run((bridge) async => botOf(await bridge.findBot(username: username)));

  @override
  Future<TgBot> openBot(int id, int accessHash) => _run(
    (bridge) async =>
        botOf(await bridge.openBot(id: id, accessHash: accessHash)),
  );

  @override
  Future<({List<TgBotMessage> messages, bool cut})> botMessages(
    TgBot bot, {
    int after = 0,
  }) => _run((bridge) async {
    final (messages, cut) = await bridge.botMessages(bot: bot.id, after: after);
    return (messages: [for (final m in messages) _botMessage(m)], cut: cut);
  });

  @override
  Future<TgBotMessage?> botMessage(TgBot bot, int id) => _run((bridge) async {
    final message = await bridge.botMessage(bot: bot.id, id: id);
    return message == null ? null : _botMessage(message);
  });

  @override
  Future<TgInlinePage?> askInline(
    TgBot bot,
    String text, {
    String offset = '',
  }) => _run((bridge) async {
    final page = await bridge.askInline(
      bot: bot.id,
      text: text,
      offset: offset,
    );
    return page == null ? null : inlinePageOf(page);
  });

  @override
  Future<TgSent> sendText(TgBot bot, String text) => _run((bridge) async {
    final sent = await bridge.sendText(bot: bot.id, text: text);
    return TgSent(sent.message, timeOf(sent.date));
  });

  @override
  Future<String?> press(TgBot bot, int message, List<int> data) =>
      _run((bridge) => bridge.press(bot: bot.id, message: message, data: data));

  @override
  Future<void> close() {
    _rouse(false);
    return _closing ??= _close();
  }

  Future<void> _close() async {
    _closed = true;
    BridgeClient? bridge;
    try {
      bridge = await _starting;
    } catch (_) {
      // Nothing was opened.
    }
    if (bridge != null) {
      try {
        await bridge.close();
      } catch (error) {
        // The key counts as still in use: the next call asks again.
        _closing = null;
        throw failureOf(error);
      }
      await _drained.future;
    }
    // Completes once the listener has had every change.
    final done = _logins.close();
    if (_logins.hasListener) {
      await done;
    } else {
      unawaited(done);
    }
  }
}
