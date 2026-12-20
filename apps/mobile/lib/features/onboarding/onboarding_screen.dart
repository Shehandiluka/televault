import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../app/theme.dart';
import '../../core/format.dart';
import '../../core/native.dart';
import '../../data/app_controller.dart';
import '../../data/telegram_controller.dart';
import '../telegram/telegram_login.dart';

enum _Mode { none, telegram, folder }

/// First run: choose where backups go (Telegram or a folder/drive), then
/// create a new vault or join an existing one found there.
class OnboardingScreen extends ConsumerStatefulWidget {
  const OnboardingScreen({super.key});

  @override
  ConsumerState<OnboardingScreen> createState() => _OnboardingScreenState();
}

class _OnboardingScreenState extends ConsumerState<OnboardingScreen> {
  _Mode _mode = _Mode.none;
  FolderRef? _folder;
  bool? _hasVault;
  bool _tgReady = false;
  List<Map<String, dynamic>>? _tgVaults;
  int? _joinChat;
  final _pw = TextEditingController();
  final _pw2 = TextEditingController();
  bool _understood = false;
  bool _busy = false;
  String? _error;

  @override
  void dispose() {
    _pw.dispose();
    _pw2.dispose();
    super.dispose();
  }

  bool get _joining => _mode == _Mode.folder ? _hasVault == true : _joinChat != null;
  bool get _readyForPassword => _mode == _Mode.folder ? _folder != null : (_tgReady && _tgVaults != null);

  Future<void> _pick() async {
    setState(() => _error = null);
    try {
      final f = await ref.read(nativeProvider).pickFolder();
      if (f == null) return;
      final has = await ref.read(appProvider.notifier).folderHasVault(f);
      setState(() {
        _folder = f;
        _hasVault = has;
      });
    } on TvError catch (e) {
      setState(() => _error = explainError(e.code));
    }
  }

  Future<void> _telegramReady() async {
    setState(() {
      _tgReady = true;
      _error = null;
    });
    try {
      final v = await ref.read(telegramProvider.notifier).findVaults();
      setState(() {
        _tgVaults = v;
        _joinChat = v.isNotEmpty ? (v.first['chat_id'] as num).toInt() : null;
      });
    } on TvError catch (e) {
      setState(() {
        _tgVaults = const [];
        _error = e.message;
      });
    }
  }

  Future<void> _submit() async {
    final pw = _pw.text;
    if (!_joining) {
      if (pw.length < 8) {
        setState(() => _error = 'Use at least 8 characters.');
        return;
      }
      if (pw != _pw2.text) {
        setState(() => _error = 'Passwords do not match.');
        return;
      }
      if (!_understood) {
        setState(() => _error = 'Please confirm you understand the password warning.');
        return;
      }
    }
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final c = ref.read(appProvider.notifier);
      if (_mode == _Mode.folder) {
        _joining ? await c.joinVault(_folder!, pw) : await c.createVault(_folder!, pw);
      } else {
        _joining ? await c.joinVaultOnTelegram(_joinChat!, pw) : await c.createVaultOnTelegram(pw);
      }
      await ref.read(nativeProvider).requestPhotoAuth();
    } on TvError catch (e) {
      setState(() => _error = explainError(e.code) == e.code ? e.message : explainError(e.code));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context).textTheme;
    return Scaffold(
      body: SafeArea(
        child: ListView(
          padding: const EdgeInsets.all(24),
          children: [
            const SizedBox(height: 16),
            const Icon(Icons.shield, size: 60, color: TvColors.seed),
            const SizedBox(height: 14),
            Text('TeleVault', style: t.headlineLarge?.copyWith(fontWeight: FontWeight.w800)),
            const SizedBox(height: 8),
            Text(
              'Encrypted backups of your original photos and videos. Nothing is compressed or converted, '
              'and only you hold the key.',
              style: t.bodyLarge?.copyWith(color: Colors.white70),
            ),
            const SizedBox(height: 28),
            _Step(
              n: 1,
              title: 'Where should backups go?',
              done: _mode != _Mode.none,
              child: Column(children: [
                _Choice(
                  icon: Icons.send,
                  title: 'Telegram',
                  subtitle: 'No extra hardware. Encrypted files go to a private channel in your Telegram account.',
                  selected: _mode == _Mode.telegram,
                  onTap: _busy ? null : () => setState(() => _mode = _Mode.telegram),
                ),
                const SizedBox(height: 10),
                _Choice(
                  icon: Icons.usb,
                  title: 'Drive or PC folder',
                  subtitle: 'External drive, your PC\'s shared folder (Files → Connect to Server) or iCloud Drive.',
                  selected: _mode == _Mode.folder,
                  onTap: _busy ? null : () => setState(() => _mode = _Mode.folder),
                ),
              ]),
            ),
            if (_mode == _Mode.folder) ...[
              const SizedBox(height: 14),
              _Step(
                n: 2,
                title: 'Choose the folder',
                done: _folder != null,
                subtitle: _folder == null
                    ? null
                    : '${_folder!.name}${_hasVault == true ? ' · existing TeleVault found' : ' · new'}',
                child: OutlinedButton.icon(
                  onPressed: _busy ? null : _pick,
                  icon: const Icon(Icons.folder_open),
                  label: Text(_folder == null ? 'Choose folder' : 'Change folder'),
                ),
              ),
            ],
            if (_mode == _Mode.telegram) ...[
              const SizedBox(height: 14),
              _Step(
                n: 2,
                title: 'Sign in to Telegram',
                done: _tgReady,
                subtitle: 'TeleVault signs in like a Telegram app. Your password and keys never go to Telegram.',
                child: TelegramLoginPanel(onReady: _telegramReady),
              ),
              if (_tgReady && _tgVaults == null)
                const Padding(padding: EdgeInsets.all(16), child: Center(child: CircularProgressIndicator())),
              if (_tgVaults != null && _tgVaults!.isNotEmpty) ...[
                const SizedBox(height: 14),
                Card(
                  child: Column(children: [
                    for (final v in _tgVaults!)
                      RadioListTile<int?>(
                        value: (v['chat_id'] as num).toInt(),
                        groupValue: _joinChat,
                        onChanged: (x) => setState(() => _joinChat = x),
                        title: Text('Use existing: ${v['title']}'),
                        subtitle: const Text('Backups from your other devices'),
                      ),
                    RadioListTile<int?>(
                      value: null,
                      groupValue: _joinChat,
                      onChanged: (x) => setState(() => _joinChat = null),
                      title: const Text('Create a new vault'),
                    ),
                  ]),
                ),
              ],
            ],
            if (_readyForPassword) ...[
              const SizedBox(height: 14),
              _Step(
                n: 3,
                title: _joining ? 'Enter your vault password' : 'Create your vault password',
                subtitle: _joining
                    ? 'The password you set when this vault was created.'
                    : 'This password encrypts everything. It is never stored or sent anywhere.',
                done: false,
                child: Column(children: [
                  TextField(
                    controller: _pw,
                    obscureText: true,
                    autocorrect: false,
                    enableSuggestions: false,
                    decoration: const InputDecoration(hintText: 'Vault password'),
                  ),
                  if (!_joining) ...[
                    const SizedBox(height: 10),
                    TextField(
                      controller: _pw2,
                      obscureText: true,
                      autocorrect: false,
                      enableSuggestions: false,
                      decoration: const InputDecoration(hintText: 'Repeat password'),
                    ),
                    const SizedBox(height: 6),
                    CheckboxListTile(
                      value: _understood,
                      onChanged: (v) => setState(() => _understood = v ?? false),
                      contentPadding: EdgeInsets.zero,
                      controlAffinity: ListTileControlAffinity.leading,
                      title: const Text(
                        'I understand: if I forget this password, nobody can recover my backups.',
                        style: TextStyle(fontSize: 13),
                      ),
                    ),
                  ],
                ]),
              ),
              const SizedBox(height: 20),
              FilledButton(
                onPressed: _busy ? null : _submit,
                child: _busy
                    ? const SizedBox(width: 22, height: 22, child: CircularProgressIndicator(strokeWidth: 2.5))
                    : Text(_joining ? 'Unlock & join' : 'Create vault'),
              ),
            ],
            if (_error != null) ...[
              const SizedBox(height: 16),
              Text(_error!, style: const TextStyle(color: TvColors.bad)),
            ],
            const SizedBox(height: 24),
          ],
        ),
      ),
    );
  }
}

class _Choice extends StatelessWidget {
  const _Choice({required this.icon, required this.title, required this.subtitle, required this.selected, required this.onTap});
  final IconData icon;
  final String title;
  final String subtitle;
  final bool selected;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    return InkWell(
      borderRadius: BorderRadius.circular(16),
      onTap: onTap,
      child: Container(
        padding: const EdgeInsets.all(14),
        decoration: BoxDecoration(
          borderRadius: BorderRadius.circular(16),
          border: Border.all(color: selected ? TvColors.seed : Colors.white12, width: selected ? 2 : 1),
          color: selected ? TvColors.seed.withValues(alpha: 0.12) : Colors.transparent,
        ),
        child: Row(children: [
          Icon(icon, color: selected ? TvColors.seed : Colors.white70),
          const SizedBox(width: 12),
          Expanded(
            child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
              Text(title, style: const TextStyle(fontWeight: FontWeight.w700)),
              const SizedBox(height: 2),
              Text(subtitle, style: const TextStyle(color: Colors.white60, fontSize: 12)),
            ]),
          ),
        ]),
      ),
    );
  }
}

class _Step extends StatelessWidget {
  const _Step({required this.n, required this.title, this.subtitle, required this.done, required this.child});
  final int n;
  final String title;
  final String? subtitle;
  final bool done;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(18),
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Row(children: [
            CircleAvatar(
              radius: 14,
              backgroundColor: done ? TvColors.ok : TvColors.seed,
              child: done ? const Icon(Icons.check, size: 16, color: Colors.white) : Text('$n'),
            ),
            const SizedBox(width: 12),
            Expanded(child: Text(title, style: const TextStyle(fontWeight: FontWeight.w700, fontSize: 16))),
          ]),
          if (subtitle != null) ...[
            const SizedBox(height: 8),
            Text(subtitle!, style: const TextStyle(color: Colors.white70)),
          ],
          const SizedBox(height: 14),
          child,
        ]),
      ),
    );
  }
}
