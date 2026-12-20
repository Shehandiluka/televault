import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../app/theme.dart';
import '../../core/format.dart';
import '../../core/native.dart';
import '../../data/app_controller.dart';

/// First run: choose where backups go, then create a new vault or join the
/// vault that already lives in that folder (e.g. created on the PC).
class OnboardingScreen extends ConsumerStatefulWidget {
  const OnboardingScreen({super.key});

  @override
  ConsumerState<OnboardingScreen> createState() => _OnboardingScreenState();
}

class _OnboardingScreenState extends ConsumerState<OnboardingScreen> {
  FolderRef? _folder;
  bool? _hasVault;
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

  Future<void> _submit() async {
    final pw = _pw.text;
    if (_hasVault != true) {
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
      if (_hasVault == true) {
        await c.joinVault(_folder!, pw);
      } else {
        await c.createVault(_folder!, pw);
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
            const SizedBox(height: 24),
            const Icon(Icons.shield, size: 64, color: TvColors.seed),
            const SizedBox(height: 16),
            Text('TeleVault', style: t.headlineLarge?.copyWith(fontWeight: FontWeight.w800)),
            const SizedBox(height: 8),
            Text(
              'Encrypted backups of your original photos and videos, on storage you own. '
              'Nothing is compressed or converted.',
              style: t.bodyLarge?.copyWith(color: Colors.white70),
            ),
            const SizedBox(height: 32),
            _Step(
              n: 1,
              title: 'Choose the backup destination',
              subtitle: _folder == null
                  ? 'An external drive, your PC\'s shared folder (Files → Connect to Server) or iCloud Drive.'
                  : '${_folder!.name}${_hasVault == true ? ' · existing TeleVault found' : ' · new'}',
              done: _folder != null,
              child: OutlinedButton.icon(
                onPressed: _busy ? null : _pick,
                icon: const Icon(Icons.folder_open),
                label: Text(_folder == null ? 'Choose folder' : 'Change folder'),
              ),
            ),
            if (_folder != null) ...[
              const SizedBox(height: 16),
              _Step(
                n: 2,
                title: _hasVault == true ? 'Enter your vault password' : 'Create your vault password',
                subtitle: _hasVault == true
                    ? 'The same password you set on the device that created this vault.'
                    : 'This password encrypts everything. It is never stored or sent anywhere.',
                done: false,
                child: Column(children: [
                  TextField(
                    controller: _pw,
                    obscureText: true,
                    autocorrect: false,
                    enableSuggestions: false,
                    decoration: const InputDecoration(hintText: 'Password'),
                  ),
                  if (_hasVault != true) ...[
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
            ],
            if (_error != null) ...[
              const SizedBox(height: 16),
              Text(_error!, style: const TextStyle(color: TvColors.bad)),
            ],
            const SizedBox(height: 24),
            if (_folder != null)
              FilledButton(
                onPressed: _busy ? null : _submit,
                child: _busy
                    ? const SizedBox(width: 22, height: 22, child: CircularProgressIndicator(strokeWidth: 2.5))
                    : Text(_hasVault == true ? 'Unlock & join' : 'Create vault'),
              ),
          ],
        ),
      ),
    );
  }
}

class _Step extends StatelessWidget {
  const _Step({required this.n, required this.title, required this.subtitle, required this.done, required this.child});
  final int n;
  final String title;
  final String subtitle;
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
          const SizedBox(height: 8),
          Text(subtitle, style: const TextStyle(color: Colors.white70)),
          const SizedBox(height: 14),
          child,
        ]),
      ),
    );
  }
}
