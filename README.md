# hilody-cloud

The cloud sources of the [Hilody](https://github.com/hilody/hilody) music player.
The app takes these packages from this repository and pins one commit.

| Package | What it does |
|---|---|
| `hilody_source_api` | Contracts of a remote source (browse, scan, sign-in, streams) and the network client they share. |
| `hilody_subsonic` | The Subsonic / OpenSubsonic source. |
| `hilody_webdav` | The WebDAV source. |
| `hilody_telegram` | The two Telegram sources. Sign-in, browsing, scanning, playing and the rules of sponsored messages over a test double, see [Telegram](#telegram). |
| `hilody_telegram_native` | Builds the Telegram connection library for Android and Linux, and is the `TelegramClient` over it. |
| `hilody_telegram_ui` | The pages of the Telegram sources. Flutter, outside the workspace with its own lock. |
| `hilody_server_ui` | The sign-in form of a server of the user's own (Subsonic, WebDAV). Flutter, outside the workspace with its own lock. The app does not take it yet. |

## Telegram

**Not in the app yet**: no released Hilody can sign in to Telegram. Here are:

- `rust/telegram_core`, the connection library, and `rust/tg_probe`, a command line
  program that tries it out.
- `hilody_telegram`: signs in, plays a song of a message, browses and scans the chats
  of a bot or an account, and holds the rules of the sponsored messages of a channel,
  all over a `TelegramClient`. Its tests use a test double.
- `rust/telegram_bridge` and `hilody_telegram_native`: the library as a second native
  library of an app, and the `TelegramClient` over it. It takes the `api_id` and
  `api_hash` of the app; this repository holds none. It has not been tried against
  the Telegram servers yet.

### What the two sources will do

| Source | Signs in with | Plays |
|---|---|---|
| Telegram Bot | The token of a bot you create | Audio from channels you add the bot to, and files sent to the bot |
| Telegram | Your Telegram account | Audio from your channels, groups and Saved Messages |

Telegram has no sign-in that only allows listening to music: **an account sign-in
opens the whole account**. The bot is the narrower choice.

The app will connect through the Telegram API.

### For the app's pages

- `readsAtOnce:`, of either source: how many requests of a scan may be out at
  once, 1 to 4, two when not given. It is read at each turn. Listing is still one
  request at a time, and no scan request starts while one of playing or of the user
  is out. After a rate limit a scan goes one request at a time for an hour, and when
  it was reading files, no file is read for it until the wait is over.
- `sponsoredThumbnail(file)` of an account: the still picture of
  `TgSponsored.media.file`, or null.
- `SignInQr.left`: how long until the next link is asked for. No link is asked for
  while the app is hidden, paused or without a window; the client goes on when it
  shows again.
- A sponsored message of one of the colours 0 to 6 has its number in `color`, for
  the app to paint. Any other colour comes as `accent` and `accentDark`, 24 bit RGB;
  both are null when Telegram did not tell.
- `linkOwner(onWriters:)` of a bot: who sends `/start` with the code of the link is
  the owner at once. Anyone else who writes to the bot is only told to `onWriters`,
  with a cleaned name and username (either may be empty), and becomes the owner only
  by `OwnerLink.accept`.
- `removeFolder`, of either source, and the adding of a chat to a bot change the
  list at once and write it to the keyring later. `saved()` writes it now and fails
  when the keyring refuses. Do not await it while holding the login of that account.
- `TelegramSource(onChats:)` says of each chat of an account, page by page as the
  list is read, whether it is a channel, a supergroup or a group, and what Telegram
  says of one it forbids. Its first argument is the account, for what Telegram
  forbids differs from one account to another.
- `SponsoredCard.viewed()` reports a message once while the answer of its channel
  is kept (5 minutes), however often the channel is opened in that time.
- The bot's folders are listed as added (the songs sent to the bot first), and
  `chatTypes()` says which is a channel, a supergroup or a private chat. A new
  sign-in starts the list again, in the order of the scan.

### What the library may call

[`rust/telegram_core/src/methods.rs`](rust/telegram_core/src/methods.rs) lists every
Telegram method the library may call, one list for a bot and one for an account.
Any other method is refused before it reaches the network.

- Neither list can send, edit or delete a message, or change account settings.
  Signing in and out does add and remove a session on the account.
- One exception is for Telegram's test servers, whose throwaway accounts may
  also be registered, confirm a QR code and set a password.
- The other exception is sponsored messages, which only an account gets. Telegram's
  terms ask an app that shows them to report them as seen, clicked or reported:
  the account's list holds those three methods, and each is sent once. It also
  holds `help.getPeerColors`, which only reads the colours such a message names by
  number.

### Where the session is kept

A session is the sign-in itself: whoever has it can act as that bot or account.

- `tg_probe` keeps it in `~/.config/hilody-telegram/`, **not encrypted**. It refuses
  a folder that is not mode 700 or a file that is not 600.
- The app is planned to keep it in the system keyring, never in its database. That
  code does not exist yet.

### Running the probe

Linux, Rust 1.89 or newer. You need your own `api_id` and `api_hash` from
[my.telegram.org](https://my.telegram.org): this repository holds none. Sign in with
a spare account, not your own: the probe keeps the session unencrypted, and Telegram
can restrict an account that signs in from an unofficial client.

```bash
mkdir -m 700 -p ~/.config/hilody-telegram
(umask 077; touch ~/.config/hilody-telegram/dev.env)
# Put in dev.env: TG_API_ID=…, TG_API_HASH=… and, for a bot, TG_BOT_TOKEN=…
cargo build --release --manifest-path rust/Cargo.toml -p tg_probe
tool/tg             # lists the commands
tool/tg bot-login   # or: tool/tg login
```

For a bot, `bot-add` reads `~/.config/hilody-telegram/links.txt` (mode 600), one link
to a channel post per line. `tool/tg logout` ends a bot session,
`tool/tg logout --as account` an account session. The account commands speak
Vietnamese.

### Upgrading grammers

The library speaks to Telegram through [grammers](https://github.com/Lonami/grammers).
Its crates are pinned to exact versions, because it can still panic and changes its
API between minor versions.

1. Raise `grammers-*` together: in `rust/Cargo.toml` and, for `grammers-crypto`, in
   the `Cargo.toml` of `telegram_core` and `tg_probe`.
2. `cargo update` in `rust/`, then `cargo test --locked` and `cargo deny check`.
3. Read the changes for methods that were renamed or replaced, and check that the
   lists in `methods.rs` still say what they should.
4. Sign in and play with the probe against the real servers: the tests only talk to
   a stand-in.

### What reading the code cannot prove

This code shows what the library does when built from it. It does not prove that an
installed app was built from exactly this code.

## Rules of a source package

- It imports no Flutter, no `dart:ui` and, of Hilody's packages, only
  `hilody_source_api` and itself.
- It has no user interface. Pages go in a package of their own, `hilody_telegram_ui` for
  the Telegram sources and `hilody_server_ui` for the sign-in form of Subsonic and WebDAV:
  the one exception to the first rule, they import Flutter and, of Hilody's packages, only
  `hilody_ui`, `hilody_source_api`, their source package and themselves.
- It holds no keys or secrets.
- It never logs addresses or sign-in data.

## Adding a source

1. A source is a new package, in this repository or in one of your own. It only needs
   `hilody_source_api`.
2. Implement `CloudSource` and `StorageProvider`, choose the traits, and add an
   optional interface (`RemoteScanProvider`, `SongRefreshProvider`, `SignOutProvider`,
   `ClosableProvider`, …) when the source can do what it says.
3. The shape of a locator is at `scansIntoLibrary` and `songsDirectlyInFolder` in
   [`cloud_source.dart`](packages/hilody_source_api/lib/src/cloud/cloud_source.dart).
4. Call these from the tests, from `package:hilody_source_api/testing.dart`. Each
   throws a `StateError` that names the broken rule.

   | Your source | Check |
   |---|---|
   | Any | `checkSource`, `checkOpenRange` |
   | `scansIntoLibrary` | `checkScan` |
   | `browseView` is `folder` | `checkFolderBrowse` |
   | Has `SignOutProvider` | `checkSignOut` |

   `checkScan` needs enough songs for the listing to take more than one batch.

5. Pages of its own go in a separate Flutter package that uses `hilody_ui`.
6. A build registers it with
   `ExtensionRegistry.addCloudSource(CloudSourceEntry(...))`. Set the seven required
   fields; the comment of each optional one says when a source needs it.
7. The app has to change only when a hook is missing, or when the source shows a bug
   in the shared scanning, playing or browsing.

## Checks

Dart 3.13.3 and bash 4 or newer; no Flutter needed, except for
`hilody_telegram_native`, `hilody_telegram_ui` and `hilody_server_ui`, which are outside
the workspace and have their own locks.

After changing `rust/telegram_bridge/src/api`, run `flutter_rust_bridge_codegen generate`
(2.13.0) in `packages/hilody_telegram_native` and commit what it makes; CI compares.
The native libraries are built only by CI, or by an app that takes the package.

```bash
dart pub get
tool/check          # analyze, import and sleep rules, all tests
tool/check static   # without the tests
tool/check tests    # tests only

(cd packages/hilody_telegram_native && flutter pub get && flutter analyze && flutter test)
(cd rust && cargo fmt --check && cargo clippy --locked --all-targets -- -D warnings &&
  cargo test --locked && cargo deny --locked check)
(cd packages/hilody_telegram_ui && flutter pub get && flutter analyze --fatal-infos && flutter test)
(cd packages/hilody_server_ui && flutter pub get && flutter analyze --fatal-infos && flutter test)
```

`hilody_telegram_ui` and `hilody_server_ui` take `hilody_ui`, the design system of the app,
from one commit of `hilody`'s `dev`, only for these checks: an app that takes the pages
brings its own. To move to a newer one, raise the `ref` in the package's `pubspec.yaml`, run
`flutter pub get` there and commit the lock. The workflow `Pages on the newest app` runs
the same checks of both every night on the newest `dev`; red means the pages need that.

In a debug build, which `cargo test` and CI use, no test contacts Telegram. With
`cargo test --release` the `tg_probe` test `secrets.rs` pings the real servers. A test that
has to contact Telegram is marked `#[ignore]`.

A test that really has to sleep says why on that line or the line above:
`// reuse-ok: test-real-sleep: <reason>`.

On a pull request the label `repeat-tests` runs every Dart test of the workspace 20
times; the Rust and Flutter tests are not repeated.

## Changing a package

This repository's CI does not build the app, so a change that would break the app
has to show up **before** it reaches `main`.

1. Work on both at once: in a clone of `hilody` next to this one, point a
   `pubspec_overrides.yaml` at its root (git ignores it) to `../hilody-cloud/packages/…`.
   To override `hilody_subsonic`, `hilody_webdav` or `hilody_server_ui`, override
   `hilody_source_api` too.

   ```yaml
   dependency_overrides:
     hilody_source_api:
       path: ../hilody-cloud/packages/hilody_source_api
     hilody_webdav:
       path: ../hilody-cloud/packages/hilody_webdav
   ```

2. Open a pull request here; CI is green.
3. If it changes `lib/` of `hilody_source_api`, `hilody_subsonic`, `hilody_webdav` or
   `hilody_server_ui`, the packages the app uses, open a draft pull request in `hilody` that pins the last
   commit of your branch. Every job passes except `Source pin` and `Gate`. Link the
   draft from your pull request here.
4. A maintainer merges the pull request here.
5. In `hilody`, pin the commit that is now on `main`, run `flutter pub get`, commit
   the lock. All jobs pass, `Source pin` included, and it can be merged.

Only commits of `main` are pinned: the app must still build from them later.

## Licence and history

Source available under the Hilody EULA ([LICENSE](LICENSE)). History from before
this repository is in [hilody/hilody](https://github.com/hilody/hilody).
