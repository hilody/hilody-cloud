import 'dart:async';
import 'dart:convert';
import 'dart:math';

import 'package:hilody_source_api/hilody_source_api.dart';
import 'package:logging/logging.dart';

import 'bot_read.dart';
import 'connection_pool.dart';
import 'failure_mapping.dart';
import 'file_name.dart';
import 'locator.dart';
import 'post_link.dart';
import 'telegram_client.dart';
import 'telegram_provider.dart';

/// Why a link was not taken.
enum ChannelRefusal {
  badLink,
  inviteLink,

  /// Also a public channel the bot could read but was not added to.
  notMember,
  basicGroup,
  notAChannel,

  /// Nobody has the username, or there is no such post.
  noSuchPost,
}

sealed class AddChannelOutcome {
  const AddChannelOutcome();
}

final class ChannelRefused extends AddChannelOutcome {
  const ChannelRefused(this.reason);
  final ChannelRefusal reason;
}

/// In the list: the app adds [folderKey] to the Library under [name].
final class ChannelAdded extends AddChannelOutcome {
  const ChannelAdded(this.folderKey, this.name, {this.topic, this.songs});
  final String folderKey;

  /// Of a topic, the group's name before the topic's own.
  final String name;

  /// The own name of a topic of [ChannelTopics].
  final String? topic;

  /// Of a topic of [ChannelTopics]. Null when not known: the log no longer
  /// reaches back, or the chat was added without being read.
  final int? songs;
}

/// A group with topics: the user picks, then [BotLinks.addTopic].
final class ChannelTopics extends AddChannelOutcome {
  const ChannelTopics(
    this.group,
    this.topics, {
    this.selected,
    required this.top,
  });

  /// The name of the group.
  final String group;

  /// Those that hold songs, the most songs first; by topic id when the songs
  /// are not known.
  final List<ChannelAdded> topics;

  /// The folder key of the topic of the link, when it is among them.
  final String? selected;

  /// The message of the link.
  final int top;
}

/// A group with topics that was not read to its end: the link is good.
final class ChannelUnread extends AddChannelOutcome {
  const ChannelUnread(this.name, this.error);
  final String name;
  final SourceError error;
}

/// The bot's own links: a channel to add, and the chat with its owner.
final class OwnerLink {
  const OwnerLink(this.url, this.owner, this._accept);

  /// Opens the bot; pressing Start there names the owner.
  final Uri url;

  /// Ends when the owner pressed Start, when [accept] named them, or when the
  /// call is cancelled. The folder key of the private chat.
  final Future<Result<String, SourceError>> owner;

  final void Function(TgUser writer) _accept;

  /// The user says [writer], one of those `onWriters` told, is them. Nothing
  /// once [owner] has ended or its call is cancelled.
  void accept(TgUser writer) => _accept(writer);
}

/// Who a link heard from, and whom [OwnerLink.accept] picked among them.
final class _Heard {
  final writers = <int, TgWriter>{};
  final woken = Completer<void>();
  TgWriter? picked;

  void pick(TgUser user) {
    final writer = writers[user.id];
    if (writer == null || picked != null) return;
    picked = writer;
    woken.complete();
  }
}

/// A name is whatever its holder typed: nothing that breaks the line, hides or
/// reorders text, and not too long.
final _unshown = RegExp(
  r'[\x00-\x1F\x7F-\x9F\u061C\u200B\u200E\u200F\u2028-\u202E\u2060-\u2069\uFEFF]',
);
String _clean(String text) =>
    String.fromCharCodes(text.replaceAll(_unshown, '').trim().runes.take(64));

TgUser _shown(TgUser user) {
  final username = _clean(user.username ?? '');
  return TgUser(
    id: user.id,
    name: _clean(user.name),
    username: username.isEmpty ? null : username,
  );
}

// No code, link, name, id or text of a message goes in it.
final _log = Logger('TelegramOwner');

const _refusals = {
  TelegramFailureKind.notMember: ChannelRefusal.notMember,
  TelegramFailureKind.basicGroup: ChannelRefusal.basicGroup,
  TelegramFailureKind.notAChannel: ChannelRefusal.notAChannel,
  TelegramFailureKind.notFound: ChannelRefusal.noSuchPost,
};

/// Run on the connection the account already has: a playing song goes on.
final class BotLinks {
  BotLinks(this._provider);

  static const pollEvery = Duration(seconds: 2);
  static const _priority = SourcePriority.interactive;

  final TelegramProvider _provider;

  /// [onRead] is called while a group with topics is read, with its name, the
  /// entries of its log read so far (messages, edits, removals) and the songs
  /// among them.
  Future<Result<AddChannelOutcome, SourceError>> addChannel(
    String link, {
    void Function(String group, int messages, int songs)? onRead,
    required CancelToken cancel,
  }) => TelegramProvider.result(() async {
    final TgPostLink post;
    switch (parsePostLink(link)) {
      case PostLinkInvite():
        return const ChannelRefused(ChannelRefusal.inviteLink);
      case PostLinkInvalid():
        return const ChannelRefused(ChannelRefusal.badLink);
      case PostLinkRead(:final link):
        post = link;
    }
    final connection = await abortable(cancel, _provider.connection());
    Future<T> call<T>(Future<T> Function(TelegramClient client) request) =>
        connection.call(_priority, cancel, request);

    final TgChat chat;
    try {
      chat = await call((c) => c.chatOf(post));
    } on TelegramFailure catch (failure) {
      final refusal = _refusals[failure.kind];
      if (refusal == null) rethrow;
      return ChannelRefused(refusal);
    }
    // A made-up message id would cost a scan millions of asks.
    final at = await call((c) => c.messagesById(chat.id, [post.message]));
    if (at.top != post.message) {
      return const ChannelRefused(ChannelRefusal.noSuchPost);
    }
    if (chat.supergroup) connection.supergroups.add(chat.id);
    if (!chat.forum) {
      final key = folderKey(chat.id);
      connection.names[key] = chat.title;
      connection.editBot((bot) => bot.withChat(key, post.message));
      return ChannelAdded(key, chat.title);
    }

    try {
      // The topic of each song, by message: edited, it counts once.
      final songs = <int, int>{};
      void take(List<TgFile> files) {
        for (final file in files) {
          if (file.chat != chat.id) continue;
          songName(file) == null
              ? songs.remove(file.message)
              : songs[file.message] = file.topic;
        }
      }

      var whole = true;
      await for (final page in readLog(
        (since) => call((c) => c.changes(chat.id, since)),
        const TgMark(1),
      )) {
        take(page.files);
        page.deleted.forEach(songs.remove);
        if (page.tooLong) {
          whole = false;
          // shortcut: only the topics around the link are offered then.
          take(
            (await call((c) => c.messagesById(chat.id, idsBelow(post.message))))
                .files,
          );
        } else {
          onRead?.call(chat.title, page.next.pts - 1, songs.length);
        }
      }
      final counts = <int, int>{};
      for (final topic in songs.values) {
        counts[topic] = (counts[topic] ?? 0) + 1;
      }
      final titles = counts.isEmpty
          ? const <int, String>{}
          : await call(
              (c) => c.topicTitles(chat.id, counts.keys.toList()..sort()),
            );
      final ids = titles.keys.toList()
        ..sort((a, b) {
          final more = whole ? counts[b]!.compareTo(counts[a]!) : 0;
          return more != 0 ? more : a.compareTo(b);
        });
      final topics = [
        for (final topic in ids)
          ChannelAdded(
            folderKey(chat.id, topic),
            '${chat.title} – ${titles[topic]}',
            topic: titles[topic],
            songs: whole ? counts[topic] : null,
          ),
      ];
      for (final topic in topics) {
        connection.names[topic.folderKey] = topic.name;
      }
      final linked = post.topic ?? at.files.firstOrNull?.topic;
      final selected = linked == null ? null : folderKey(chat.id, linked);
      return ChannelTopics(
        chat.title,
        topics,
        selected: topics.any((t) => t.folderKey == selected) ? selected : null,
        top: post.message,
      );
    } on TelegramFailure catch (failure) {
      // A login that ended, or a call given up, is told as anywhere else.
      if (failure.kind == TelegramFailureKind.loginRequired ||
          failure.kind == TelegramFailureKind.closed) {
        rethrow;
      }
      return ChannelUnread(chat.title, toSourceError(failure));
    }
  });

  /// Puts a topic of [ChannelTopics] in the list.
  Future<Result<void, SourceError>> addTopic(
    ChannelAdded topic,
    ChannelTopics of, {
    required CancelToken cancel,
  }) => TelegramProvider.result(() async {
    final connection = await abortable(cancel, _provider.connection());
    connection.editBot((bot) => bot.withChat(topic.folderKey, of.top));
  });

  /// The `@username` of the bot, without the `@`.
  Future<Result<String, SourceError>> username({required CancelToken cancel}) =>
      TelegramProvider.result(() async {
        final connection = await abortable(cancel, _provider.connection());
        return _username(connection, cancel);
      });

  Future<String> _username(
    TelegramConnection connection,
    CancelToken cancel,
  ) async {
    final bot = connection.self ??= await connection.call<TgUser>(
      _priority,
      cancel,
      (c) => c.me(),
    );
    final username = bot.username;
    if (username == null) throw const SourceError(SourceErrorKind.protocol);
    return username;
  }

  /// The link names the owner of the bot. Its code is used once, and is worth
  /// nothing once [cancel] is called: cancel when the page is left.
  ///
  /// Whoever writes to the bot without the code is not the owner yet:
  /// [onWriters] is told all of them, by their first message, each time one is
  /// new, and [OwnerLink.accept] names one.
  Future<Result<OwnerLink, SourceError>> linkOwner({
    void Function(List<TgUser> writers)? onWriters,
    required CancelToken cancel,
  }) => TelegramProvider.result(() async {
    final connection = await abortable(cancel, _provider.connection());
    final username = await _username(connection, cancel);
    // Before the link exists, so that no Start is missed.
    final since = await connection.call(_priority, cancel, (c) => c.mark());
    final random = Random.secure();
    final code = base64Url.encode(
      List.generate(24, (_) => random.nextInt(256)),
    );
    final heard = _Heard();
    return OwnerLink(
      Uri.https('t.me', '/$username', {'start': code}),
      _owner(connection, code, since, heard, onWriters, cancel),
      (writer) {
        if (!cancel.isCancelled) heard.pick(writer);
      },
    );
  });

  Future<Result<String, SourceError>> _owner(
    TelegramConnection connection,
    String code,
    TgMark since,
    _Heard heard,
    void Function(List<TgUser> writers)? onWriters,
    CancelToken cancel,
  ) => TelegramProvider.result(() async {
    var from = since;
    var failed = 0;
    TelegramFailureKind? failing;
    TgWriter? owner;
    _log.info('waiting for the owner, pts is zero: ${since.pts == 0}');
    try {
      while (owner == null) {
        var wait = pollEvery;
        try {
          final found = await connection.call(
            _priority,
            cancel,
            (c) => c.startedBy(code, from),
          );
          if (failed > 0) _log.info('asking works after $failed failures');
          failed = 0;
          failing = null;
          if (found.next.pts != from.pts) {
            _log.warning('a part of the private box is gone');
          }
          from = found.next;
          owner = found.writers.where((w) => w.code).firstOrNull;
          if (owner != null) break;
          final known = heard.writers.length;
          for (final writer in found.writers) {
            heard.writers[writer.user.id] = writer;
          }
          if (heard.writers.length > known) {
            _log.info('wrote to the bot: ${heard.writers.length}');
            onWriters?.call([
              for (final writer in heard.writers.values) _shown(writer.user),
            ]);
          }
        } on TelegramFailure catch (failure) {
          // Pressing Start leaves this app, and a phone may cut its network.
          const passing = {
            TelegramFailureKind.rateLimited,
            TelegramFailureKind.network,
            TelegramFailureKind.timeout,
          };
          failed++;
          if (failure.kind != failing) {
            _log.warning('asking for the owner fails: ${failure.kind.name}');
          }
          failing = failure.kind;
          if (!passing.contains(failure.kind)) rethrow;
          if (failure.seconds > 0) wait = Duration(seconds: failure.seconds);
        }
        await Future.any([connection.pause(wait, cancel), heard.woken.future]);
        owner = heard.picked;
      }
    } finally {
      _log.info(
        owner == null
            ? 'waiting ended without an owner, after $failed failures'
            : 'owner ${owner.code ? 'by the code' : 'accepted'}',
      );
    }
    final named = owner;
    connection.editBot((b) => b.withOwner(named.user.id, named.message));
    return connection.bot.ownerFolder!;
  });
}
