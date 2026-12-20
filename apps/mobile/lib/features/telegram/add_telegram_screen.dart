import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

import '../../app/theme.dart';
import '../../core/native.dart';
import '../../data/app_controller.dart';
import 'telegram_login.dart';

/// Settings → add Telegram as an additional backup destination.
class AddTelegramScreen extends ConsumerStatefulWidget {
  const AddTelegramScreen({super.key});

  @override
  ConsumerState<AddTelegramScreen> createState() => _AddTelegramScreenState();
}

class _AddTelegramScreenState extends ConsumerState<AddTelegramScreen> {
  bool _ready = false;
  bool _busy = false;
  String? _error;

  Future<void> _add() async {
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await ref.read(appProvider.notifier).addTelegramDestination();
      if (mounted) context.go('/settings');
    } on TvError catch (e) {
      setState(() => _error = e.message);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: const Text('Add Telegram')),
      body: ListView(padding: const EdgeInsets.all(20), children: [
        const Text(
          'TeleVault creates a private channel "TeleVault Backup" in your Telegram account and stores only encrypted pieces there. '
          'Do not delete or forward messages in that channel.',
          style: TextStyle(color: Colors.white70),
        ),
        const SizedBox(height: 16),
        Card(child: Padding(padding: const EdgeInsets.all(18), child: TelegramLoginPanel(onReady: () => setState(() => _ready = true)))),
        const SizedBox(height: 20),
        if (_ready)
          FilledButton(
            onPressed: _busy ? null : _add,
            child: _busy
                ? const SizedBox(width: 22, height: 22, child: CircularProgressIndicator(strokeWidth: 2.5))
                : const Text('Create backup channel'),
          ),
        if (_error != null) ...[
          const SizedBox(height: 12),
          Text(_error!, style: const TextStyle(color: TvColors.bad)),
        ],
      ]),
    );
  }
}
