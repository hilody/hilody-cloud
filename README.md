# hilody-cloud

The cloud sources of the [Hilody](https://github.com/hilody/hilody) music player.
The app takes these packages from this repository and pins one commit.

| Package | What it does |
|---|---|
| `hilody_source_api` | Contracts of a remote source (browse, scan, sign-in, streams) and the network client they share. |
| `hilody_subsonic` | The Subsonic / OpenSubsonic source. |
| `hilody_webdav` | The WebDAV source. |

## Rules of a source package

- It imports no Flutter, no `dart:ui` and, of Hilody's packages, only
  `hilody_source_api` and itself.
- It has no user interface.
- It holds no keys or secrets.
- It never logs addresses or sign-in data.

## Checks

Dart 3.13.3 and bash 4 or newer; no Flutter needed.

```bash
dart pub get
tool/check          # analyze, import and sleep rules, all tests
tool/check static   # without the tests
tool/check tests    # tests only
```

A test that really has to sleep says why on that line or the line above:
`// reuse-ok: test-real-sleep: <reason>`.

On a pull request the label `repeat-tests` runs every test 20 times.

## Changing a package

This repository's CI does not build the app, so a change that would break the app
has to show up **before** it reaches `main`.

1. Work on both at once: in a clone of `hilody` next to this one, point a
   `pubspec_overrides.yaml` at its root (git ignores it) to `../hilody-cloud/packages/…`.
   To override `hilody_subsonic` or `hilody_webdav`, override `hilody_source_api` too.

   ```yaml
   dependency_overrides:
     hilody_source_api:
       path: ../hilody-cloud/packages/hilody_source_api
     hilody_webdav:
       path: ../hilody-cloud/packages/hilody_webdav
   ```

2. Open a pull request here; CI is green.
3. If it changes `lib/`, open a draft pull request in `hilody` that pins the last
   commit of your branch. Every job passes except `Source pin` and `Gate`. Link the
   draft from your pull request here.
4. A maintainer merges the pull request here.
5. In `hilody`, pin the commit that is now on `main`, run `flutter pub get`, commit
   the lock. All jobs pass, `Source pin` included, and it can be merged.

Only commits of `main` are pinned: the app must still build from them later.

## Licence and history

Source available under the Hilody EULA ([LICENSE](LICENSE)). History from before
this repository is in [hilody/hilody](https://github.com/hilody/hilody).
