import 'package:hilody_source_api/hilody_source_api.dart';
import 'package:hilody_ui/hilody_ui.dart';
import 'package:logging/logging.dart';
import 'package:material_ui/material_ui.dart';

import 'address.dart';
import 'app.dart';
import 'notice.dart';
import 'server_kind.dart';
import 'strings.dart';

final _log = Logger('cloud.account_form');

/// Adds or edits an account of a server. A saved password is never sent to
/// another server, nor is one that came filled in for another address.
class ServerAccountForm extends StatefulWidget {
  const ServerAccountForm({
    super.key,
    required this.kind,
    required this.app,
    required this.frame,
    this.account,
    this.prefill,
    this.needsLogin = false,
    this.status,
    this.below,
  }) : assert(account == null || prefill == null);
  final ServerKind kind;
  final ServerAccountApp app;

  /// The page around the form.
  final Widget Function(List<Widget> children) frame;

  /// Null to add an account.
  final ServerAccount? account;
  final ServerPrefill? prefill;
  final bool needsLogin;

  /// Above the form when editing, where the intro is when adding.
  final Widget? status;

  /// Under the form, told whether it is busy.
  final List<Widget> Function({required bool busy})? below;

  @override
  State<ServerAccountForm> createState() => _FormState();
}

class _FormState extends State<ServerAccountForm> {
  final address = TextEditingController(),
      user = TextEditingController(),
      password = TextEditingController(),
      name = TextEditingController();
  final notice = GlobalKey();
  bool customName = false,
      invalid = false,
      needPassword = false,
      committing = false,
      cancelling = false,
      _onPrefillOrigin = false;
  String? _prefillSecret;
  SourceAddress? _prefillOrigin;
  CancelToken? checking;
  ({SourceErrorKind? kind})? failure;
  ServerPrefill? different;
  bool get busy => checking != null;
  bool get dav => widget.kind == ServerKind.webDav;
  bool get editing => widget.account != null;
  bool _originChanged(SourceAddress? url) {
    final root = widget.account?.address;
    if (root == null || url == null) return false;
    final saved = parseServer(root);
    return saved != null && !sameOrigin(saved, url);
  }

  bool _samePrefillOrigin(SourceAddress? url) =>
      url != null && _prefillOrigin != null && sameOrigin(_prefillOrigin!, url);

  bool get enabled {
    final a = widget.account;
    if (busy || address.text.trim().isEmpty || user.text.trim().isEmpty) {
      return false;
    }
    if (a == null) return password.text.isNotEmpty;
    return address.text.trim() != a.address ||
        user.text.trim() != a.username ||
        password.text.isNotEmpty ||
        name.text.trim() != a.name;
  }

  @override
  void initState() {
    super.initState();
    final a = widget.account, p = widget.prefill;
    address.text = a?.address ?? p?.address ?? '';
    user.text = a?.username ?? p?.username ?? '';
    password.text = p?.password ?? '';
    if (a == null && (p?.password?.isNotEmpty ?? false)) {
      _prefillSecret = p!.password;
      _prefillOrigin = parseServer(p.address);
      _onPrefillOrigin = true;
    }
    customName = a != null;
    name.text = a?.name ?? parseServer(address.text)?.host ?? '';
  }

  @override
  void dispose() {
    checking?.cancel();
    for (final field in [address, user, password, name]) {
      field.dispose();
    }
    super.dispose();
  }

  void _changed(String _) => setState(() {
    failure = null;
    if (editing) needPassword = false;
    if (different != null) {
      different = (
        address: different!.address,
        username: user.text.trim(),
        password: password.text.isEmpty ? different!.password : password.text,
      );
    }
  });
  void _passwordChanged(String value) => setState(() {
    failure = null;
    needPassword = false;
    if (different != null) {
      different = (
        address: different!.address,
        username: user.text.trim(),
        password: password.text.isEmpty ? different!.password : password.text,
      );
    }
  });

  void _addressChanged(String value) => setState(() {
    failure = null;
    invalid = false;
    different = null;
    final next = parseServer(value);
    if (_prefillSecret != null) {
      if (next != null) {
        if (!_samePrefillOrigin(next) &&
            (_onPrefillOrigin || password.text == _prefillSecret)) {
          password.clear();
          _onPrefillOrigin = false;
          needPassword = true;
        } else if (_samePrefillOrigin(next)) {
          _onPrefillOrigin = true;
        }
      }
    } else if (editing) {
      needPassword = false;
    }
    if (!customName) name.text = next?.host ?? '';
  });
  void _finishCheck() => setState(() {
    checking = null;
    committing = false;
    cancelling = false;
  });
  void _cancel() {
    if (committing || cancelling) return;
    checking?.cancel();
    setState(() => cancelling = true);
  }

  void _reveal() {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      final target = notice.currentContext;
      if (target != null) Scrollable.ensureVisible(target);
    });
  }

  Future<void> _submit([Set<String>? drop]) async {
    if (!enabled) return;
    final url = parseServer(address.text);
    if (url == null) {
      setState(() => invalid = true);
      _reveal();
      return;
    }
    final a = widget.account;
    final submittedPassword = password.text;
    if (a != null && submittedPassword.isEmpty && _originChanged(url)) {
      setState(() => needPassword = true);
      _reveal();
      return;
    }
    if (a == null &&
        _prefillSecret != null &&
        !_samePrefillOrigin(url) &&
        (_onPrefillOrigin || submittedPassword == _prefillSecret)) {
      password.clear();
      setState(() {
        _onPrefillOrigin = false;
        needPassword = true;
      });
      _reveal();
      return;
    }
    final s = ServerStrings.of(context);
    final route = ModalRoute.of(context);
    final nav = Navigator.of(context);
    final messenger = ScaffoldMessenger.maybeOf(context);
    final token = CancelToken();
    setState(() {
      checking = token;
      committing = false;
      cancelling = false;
      needPassword = false;
      failure = null;
      different = null;
      address.text = url.toString();
    });
    final label = name.text.trim().isEmpty ? url.host : name.text.trim();
    final login = user.text.trim();
    void markCommit() {
      if (mounted && checking == token && !committing) {
        setState(() => committing = true);
      }
    }

    try {
      final result = await widget.app.save(
        (
          address: url.toString(),
          username: login,
          password: submittedPassword,
          name: label,
        ),
        dropFolders: drop,
        cancel: token,
        onCommit: markCommit,
      );
      if (!mounted || checking != token) return;
      if (token.isCancelled && !committing) {
        _finishCheck();
        return;
      }
      switch (result) {
        case ServerAdded(:final uid):
          await widget.app.added(uid);
          if (!mounted || checking != token) return;
          _finishCheck();
          if (messenger != null && messenger.mounted) {
            showAppSnackBarOn(
              messenger,
              dav ? s.addedDav(label) : s.added(label),
            );
          }
          if (route?.isCurrent != true) return;
          widget.app.goOn(uid);
        case ServerEdited():
          _finishCheck();
          if (messenger != null && messenger.mounted) {
            showAppSnackBarOn(messenger, s.saved(label));
          }
          if (route?.isCurrent == true && nav.mounted) nav.pop();
        case ServerExists(:final uid, name: final existing):
          if (token.isCancelled) {
            _finishCheck();
            return;
          }
          _finishCheck();
          if (route?.isCurrent != true) return;
          if (messenger != null && messenger.mounted) {
            showAppSnackBarOn(messenger, s.duplicate(existing));
          }
          widget.app.openExisting(uid);
        case ServerOtherRoot(:final prefill):
          setState(() {
            checking = null;
            committing = false;
            cancelling = false;
            different = prefill;
          });
          _reveal();
        case ServerNeedsPassword():
          setState(() {
            checking = null;
            committing = false;
            cancelling = false;
            needPassword = true;
          });
          _reveal();
        case ServerDropsFolders(:final keys):
          _finishCheck();
          if (route?.isCurrent != true) return;
          final parts = url.path.split('/');
          final path = parts.length > 3
              ? '…/${parts.sublist(parts.length - 2).join('/')}'
              : url.path;
          final names = keys.map(
            (key) => key.isEmpty ? '/' : key.split('/').last,
          );
          if (await confirmAction(
                context,
                title: s.drop(keys.length),
                message: s.dropDetail(names.join('”, “'), path),
                details: Text(s.rebase(a!.name)),
                confirmLabel: s.dropSave,
                cancelLabel: s.cancel,
                destructive: true,
              ) &&
              mounted) {
            await _submit(keys);
          }
      }
    } on Object catch (e) {
      final kind = e is SourceError ? e.kind : null;
      if (e is! SourceError) {
        final op = a == null ? 'add' : 'edit';
        _log.warning('cloud account $op failed: ${e.runtimeType}');
      }
      if (!mounted || checking != token) return;
      if (token.isCancelled || kind == SourceErrorKind.cancelled) {
        _finishCheck();
        return;
      }
      token.cancel();
      final saved = a?.address == null ? null : parseServer(a!.address!);
      if (a != null &&
          submittedPassword.isEmpty &&
          saved == url &&
          login == a.username &&
          kind == SourceErrorKind.authFailed) {
        widget.app.savedLoginRefused();
      }
      setState(() {
        checking = null;
        committing = false;
        cancelling = false;
        failure = (kind: kind);
      });
      _reveal();
    }
  }

  void _addNew() => widget.app.addAsNew(different!);

  @override
  Widget build(BuildContext context) {
    final a = widget.account;
    final s = ServerStrings.of(context);
    final theme = Theme.of(context);
    final url = parseServer(address.text);
    final warning = warnHttp(url);
    final bad = failure?.kind == SourceErrorKind.authFailed;
    final rejected = widget.needsLogin && password.text.isEmpty;
    final helper = [
      if (dav) s.appPassword,
      if (editing && !_originChanged(url)) s.keep,
    ].join(' ');
    void submit(String _) => _submit();
    final button = FilledButton(
      onPressed: enabled ? () => _submit() : null,
      child: Text(editing ? s.checkSave : s.checkAdd),
    );
    return PopScope(
      canPop: !committing,
      onPopInvokedWithResult: (didPop, _) {
        if (didPop && !committing) {
          checking?.cancel();
          checking = null;
        }
      },
      child: widget.frame([
        if (a == null)
          Text(
            dav ? s.davIntro : s.subIntro,
            style: theme.textTheme.bodyMedium?.copyWith(
              color: theme.colorScheme.onSurfaceVariant,
            ),
          )
        else
          ?widget.status,
        KGap(key: notice, KSpace.x4),
        if (different != null || failure != null && !bad) ...[
          FormNotice(
            error: failure?.kind,
            kind: widget.kind,
            host: url?.host ?? '',
            addNew: different == null ? null : _addNew,
          ),
          const KGap(KSpace.x3),
        ],
        SetupCard(
          children: [
            Padding(
              padding: const EdgeInsets.all(KSpace.x4),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                spacing: KSpace.x4,
                children: [
                  KTextFieldRow(
                    label: s.address,
                    controller: address,
                    latin: KLatinInput.url,
                    enabled: !busy,
                    onChanged: _addressChanged,
                    next: true,
                    onSubmitted: submit,
                    invalid: different != null,
                    error: invalid ? s.invalid : null,
                    warning: warning ? s.http : null,
                    helper: warning
                        ? null
                        : dav
                        ? s.davHelp
                        : s.subHelp,
                  ),
                  KTextFieldRow(
                    label: s.user,
                    controller: user,
                    latin: KLatinInput.code,
                    enabled: !busy,
                    onChanged: _changed,
                    next: true,
                    onSubmitted: submit,
                    invalid: bad,
                  ),
                  KTextFieldRow(
                    label: s.password,
                    controller: password,
                    enabled: !busy,
                    obscure: true,
                    visibilityLabels: (show: s.show, hide: s.hide),
                    onSubmitted: submit,
                    onChanged: _passwordChanged,
                    helper: helper.isEmpty ? null : helper,
                    error: needPassword
                        ? s.originPassword
                        : bad
                        ? s.badPassword
                        : rejected
                        ? s.rejected
                        : null,
                  ),
                  KTextFieldRow(
                    label: s.name,
                    controller: name,
                    enabled: !busy,
                    onSubmitted: submit,
                    onChanged: (v) {
                      customName = true;
                      _changed(v);
                    },
                    helper: editing ? null : s.auto,
                  ),
                ],
              ),
            ),
          ],
        ),
        const KGap(KSpace.x4),
        if (busy)
          Row(
            spacing: KSpace.x3,
            children: [
              Expanded(
                child: KStatusLine(
                  leading: const KSpinner(size: 18),
                  text: s.checking,
                ),
              ),
              TextButton(
                onPressed: committing || cancelling ? null : _cancel,
                child: Text(s.cancel),
              ),
            ],
          )
        else if (FormFactor.of(context) == FormFactor.desktop)
          Align(alignment: Alignment.centerRight, child: button)
        else
          button,
        ...?widget.below?.call(busy: busy),
      ]),
    );
  }
}
