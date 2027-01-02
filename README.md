# hilody-cloud

The cloud sources of the [Hilody](https://github.com/hilody/hilody) music player.
Apps take packages from this repository and pin one commit.

| Package | What it does |
|---|---|
| `hilody_source_api` | Contracts of a remote source (browse, scan, sign-in, streams) and the network client they share. |
| `hilody_subsonic` | The Subsonic / OpenSubsonic source. |
| `hilody_webdav` | The WebDAV source. |
| `hilody_telegram_native` | `TelegramClient`, `TelegramSearch` and `TelegramBotChats`, the interfaces of the Telegram connection library, and its implementation over that library, built for Android and Linux. |
| `hilody_server_ui` | The sign-in form of a server of the user's own (Subsonic, WebDAV). Flutter, outside the workspace with its own lock. |

## Telegram

- `rust/telegram_core`, the connection library, and `rust/tg_probe`, a command line
  program that tries it out.
- `rust/telegram_bridge` and `hilody_telegram_native`: the library as a second native
  library of an app, the `TelegramClient` interface, and the client that implements
  it. The client takes the `api_id` and `api_hash` of the app; this repository holds
  none.

The library uses the Telegram API, through
[grammers](https://github.com/Lonami/grammers). It signs in as a bot, by its token,
or as a user account. **An account
sign-in opens the whole account**; the bot is the narrower choice.

An account's chat list includes its private chats with people and bots, and a
caller that asks for one can read its files. The library finds files by text, in one
chat or in every chat of the account, private chats included. Listing, reading and
both searches only read; which chats are shown is for the caller.

### What the library may call

[`rust/telegram_core/src/methods.rs`](rust/telegram_core/src/methods.rs) lists every
Telegram method the library may call, one list for a bot and one for an account.
Any other method is refused before it reaches the network.

- The account's list allows the methods that send a text and press a button. It
  names methods, not who they are sent to: that limit is in
  [`client/bot_chat.rs`](rust/telegram_core/src/client/bot_chat.rs), which takes
  only a bot that `findBot` or `openBot` has confirmed. Through `TelegramBotChats` a text or a
  press goes out only when the caller asks, and neither is ever repeated. The
  library sends no message to a person, a group or a channel and no file, and it
  edits and deletes no message. Besides signing in and out, the only other writes
  are the reports on sponsored messages, below. The same interface finds a bot by
  its username, or opens one again by the id and access hash kept from
  before, reads the chat with it and asks its inline mode. The bot's list
  can send nothing.
- Neither list changes account settings. Signing in and out does add and remove a
  session on the account.
- One exception to all this is for Telegram's test servers, whose throwaway
  accounts may also be registered, confirm a QR code and set a password.
- Sponsored messages come to an account only. Telegram's terms ask an app that
  shows them to report them as seen, clicked or reported: the account's list holds
  those three methods. The library sends one each time its caller asks, and never
  repeats one that may have arrived. The list also holds `help.getPeerColors`,
  which only reads the colours such a message names by number.

### Where the session is kept

A session is the sign-in itself: whoever has it can act as that bot or account.

- `tg_probe` keeps it in `~/.config/hilody-telegram/`, **not encrypted**. It refuses
  a folder that is not mode 700 or a file that is not 600.
- `TelegramClient` writes it nowhere itself: each change is handed to its caller,
  through `loginChanges`.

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

Of Telegram, this repository holds only the connection library and its client. The
sign-in pages, and what an app does with the chats it reads, are not in it. So reading
this code does not tell what an app does with what its user types before it hands that
to the library.

## Rules of a source package

- It imports no Flutter, no `dart:ui` and, of Hilody's packages, only
  `hilody_source_api` and itself.
- It has no user interface. Pages go in a package of their own, as `hilody_server_ui`
  for the sign-in form of Subsonic and WebDAV: the one exception to the first rule, it
  imports Flutter and, of Hilody's packages, only `hilody_ui`, `hilody_source_api`, its
  source package and itself.
- It holds no keys or secrets.
- It never logs addresses or sign-in data.

## Adding a source

1. A source is a new package, in this repository or in one of your own. It only needs
   `hilody_source_api`.
2. Implement `CloudSource` and `StorageProvider`, choose the traits, and add an
   optional interface (`RemoteScanProvider`, `SongRefreshProvider`, `SignOutProvider`,
   `ClosableProvider`, …) when the source can do what it says. With the trait
   `searchesOpenFolder`, what `browse` returns is also a `FolderScopedSearch`.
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
`hilody_telegram_native` and `hilody_server_ui`, which are outside the workspace and have
their own locks.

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
(cd packages/hilody_server_ui && flutter pub get && flutter analyze --fatal-infos && flutter test)
```

`hilody_server_ui` takes `hilody_ui`, the design system of the app, from one commit of
`hilody`'s `dev`, only for these checks: an app that takes the pages brings its own. To move
to a newer one, raise the `ref` in the package's `pubspec.yaml`, run `flutter pub get` there
and commit the lock. The workflow `Pages on the newest app` runs the same checks every night
on the newest `dev`; red means the pages need that.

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
