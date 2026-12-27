/// The two ways a bot reads a chat: by message ids and by its change log. Both
/// serve browsing and the scan.
library;

import 'dart:math';

import 'telegram_client.dart';

/// Ids in one request.
const idBatch = 100;

typedef AskIds = Future<TgIdPage> Function(List<int> ids);

/// The highest id that holds a message, looking up from [hint]: 100 ids 100
/// apart, then every id of the [sweep] right above. With [maxRequests] it stops
/// there with the highest found.
Future<int> findTop(
  AskIds ask,
  int hint, {
  int sweep = 500,
  int? maxRequests,
}) async {
  var top = hint;
  var asked = 0;

  /// Whether something higher than [top] is among [ids]; [top] moves to it.
  Future<bool> higher(List<int> ids) async {
    asked++;
    final found = (await ask(ids)).top;
    if (found <= top) return false;
    top = found;
    return true;
  }

  bool spent() => maxRequests != null && asked >= maxRequests;

  climb:
  while (!spent()) {
    if (await higher([for (var i = 1; i <= idBatch; i++) top + i * idBatch])) {
      continue;
    }
    for (var start = 0; start < sweep && !spent(); start += idBatch) {
      if (await higher([for (var i = 1; i <= idBatch; i++) top + start + i])) {
        continue climb;
      }
    }
    break;
  }
  return top;
}

/// The ids from [high] down, at most [idBatch] of them.
List<int> idsBelow(int high) => [
  for (var id = high; id > max(0, high - idBatch); id--) id,
];

/// Every page of the change log of [chat] from [since], oldest first. The last
/// one is `done`, or `tooLong` when the log does not reach that far back. The
/// `next` of a page is where to go on after it.
Stream<TgChanges> readLog(
  Future<TgChanges> Function(TgMark since) ask,
  TgMark since,
) async* {
  var mark = since;
  while (true) {
    final page = await ask(mark);
    yield page;
    if (page.done || page.tooLong) return;
    mark = page.next;
  }
}
