# Contributing

Thanks for helping. Read [README.md](README.md) for what the packages do, the rules
of a source package and how a change reaches the app.

## Before a pull request

Run the gate and fix everything it reports:

```bash
dart pub get
tool/check
```

It runs `dart analyze`, the import and sleep rules and all Dart tests of the
workspace. CI runs the same, and also checks `hilody_telegram_native` and `rust/`
with the commands in [README.md](README.md#checks).

- Add tests for new logic (main path and failures).
- Keep pull requests focused: one change, with its docs.

## Commits

Conventional commits: `type(scope): summary`, with types such as `feat`, `fix`,
`refactor`, `test`, `docs`, `ci`. Keep each commit focused.

## Contributor License Agreement

Contributions from outside the project need a signed Contributor License
Agreement before they can be merged. The project is source available under
the Hilody EULA ([LICENSE](LICENSE)); a maintainer will provide the agreement
on your first pull request.
