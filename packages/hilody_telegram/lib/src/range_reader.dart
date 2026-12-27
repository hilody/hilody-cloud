import 'dart:async';
import 'dart:math';
import 'dart:typed_data';

import 'package:hilody_source_api/hilody_source_api.dart';

import 'failure_mapping.dart';
import 'telegram_client.dart';

const _align = 1024;
const _block = 1024 * 1024;
const _firstSize = 128 * 1024;
const _maxSize = 512 * 1024;

/// Bytes [start] up to [end] (not included) of [file] as a 206. [fetch] is one
/// `upload.getFile`. The first one is answered before this returns, so its
/// failure is thrown here; after that one request runs ahead of the reader.
Future<SourceStreamResponse> readRange(
  TgFile file, {
  required int start,
  required int end,
  required CancelToken cancel,
  required Future<Uint8List> Function(int offset, int limit) fetch,
}) async {
  var pos = start;
  var size = _firstSize;
  ({int skip, int take, Future<Uint8List> bytes}) ask() {
    final offset = pos - pos % _align;
    final want = (min(end - offset, size) + _align - 1) ~/ _align * _align;
    final limit = min(want, _block - offset % _block);
    final skip = pos - offset;
    final take = min(end, offset + limit) - pos;
    pos += take;
    size = min(size * 2, _maxSize);
    return (skip: skip, take: take, bytes: fetch(offset, limit)..ignore());
  }

  var current = ask();
  await current.bytes;

  var stopped = false;
  Completer<void>? resumed;
  void wake() {
    resumed?.complete();
    resumed = null;
  }

  // Sync, so that a pause made by the reader is seen right after `add`.
  final body = StreamController<List<int>>(sync: true);
  Future<void> pump() async {
    try {
      while (true) {
        final bytes = await current.bytes;
        if (stopped) break;
        if (cancel.isCancelled) {
          throw const TelegramFailure(TelegramFailureKind.closed);
        }
        if (bytes.length < current.skip + current.take) {
          throw const TelegramFailure(TelegramFailureKind.protocol);
        }
        final chunk = Uint8List.sublistView(
          bytes,
          current.skip,
          current.skip + current.take,
        );
        final next = pos < end ? ask() : null;
        body.add(chunk);
        if (next == null) break;
        current = next;
        while (body.isPaused && !stopped) {
          await (resumed = Completer<void>()).future;
        }
        if (stopped) break;
      }
    } on TelegramFailure catch (failure) {
      body.addError(toSourceError(failure));
    } catch (error, stack) {
      body.addError(error, stack);
    }
    unawaited(body.close());
  }

  body
    ..onListen = pump
    ..onResume = wake
    ..onCancel = () {
      stopped = true;
      wake();
    };
  return SourceStreamResponse(
    status: 206,
    headers: {
      'content-type': file.mimeType,
      'content-length': '${end - start}',
      'content-range': 'bytes $start-${end - 1}/${file.size}',
      'etag': '${file.documentId}',
    },
    body: body.stream,
    close: () => stopped = true,
  );
}
