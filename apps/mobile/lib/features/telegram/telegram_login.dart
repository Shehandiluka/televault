import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../app/theme.dart';
import '../../data/telegram_controller.dart';

/// Step-by-step Telegram sign-in (phone → code → 2-step password / email).
/// Calls [onReady] once the account is signed in.
class TelegramLoginPanel extends ConsumerStatefulWidget {
  const TelegramLoginPanel({super.key, required this.onReady});
  final VoidCallback onReady;

  @override
  ConsumerState<TelegramLoginPanel> createState() => _TelegramLoginPanelState();
}

class _TelegramLoginPanelState extends ConsumerState<TelegramLoginPanel> {
  final _field = TextEditingController();
  final _apiId = TextEditingController();
  final _apiHash = TextEditingController();
  bool _notified = false;

  @override
  void initState() {
    super.initState();
    Future.microtask(() async {
      final tg = ref.read(telegramProvider.notifier);
      await tg.refresh();
      if (ref.read(telegramProvider).state == 'not_started' ||
          ref.read(telegramProvider).state == 'closed' ||
          ref.read(telegramProvider).state == 'not_configured') {
        await tg.start();
      }
    });
  }

  @override
  void dispose() {
    _field.dispose();
    _apiId.dispose();
    _apiHash.dispose();
    super.dispose();
  }

  Future<void> _submit(TgState s) async {
    final v = _field.text;
    if (v.trim().isEmpty) return;
    final tg = ref.read(telegramProvider.notifier);
    switch (s.state) {
      case 'wait_phone':
        await tg.phone(v);
      case 'wait_code':
        await tg.code(v);
      case 'wait_password':
        await tg.password(v);
      case 'wait_email':
        await tg.email(v);
      case 'wait_email_code':
        await tg.emailCode(v);
    }
    if (ref.read(telegramProvider).error == null) _field.clear();
  }

  @override
  Widget build(BuildContext context) {
    final s = ref.watch(telegramProvider);
    if (s.ready && !_notified) {
      _notified = true;
      WidgetsBinding.instance.addPostFrameCallback((_) => widget.onReady());
    }

    Widget body;
    switch (s.state) {
      case 'not_configured':
        body = Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          const Text('This build has no Telegram API ID. Create one at my.telegram.org → API development tools and enter it here.',
              style: TextStyle(color: Colors.white70)),
          const SizedBox(height: 12),
          TextField(controller: _apiId, keyboardType: TextInputType.number, decoration: const InputDecoration(hintText: 'api_id')),
          const SizedBox(height: 8),
          TextField(controller: _apiHash, autocorrect: false, decoration: const InputDecoration(hintText: 'api_hash')),
          const SizedBox(height: 12),
          FilledButton(
            onPressed: () async {
              final id = int.tryParse(_apiId.text.trim()) ?? 0;
              if (id <= 0 || _apiHash.text.trim().isEmpty) return;
              final tg = ref.read(telegramProvider.notifier);
              await tg.setApiCredentials(id, _apiHash.text.trim());
              await tg.start();
            },
            child: const Text('Save and continue'),
          ),
        ]);
      case 'wait_phone':
      case 'wait_code':
      case 'wait_password':
      case 'wait_email':
      case 'wait_email_code':
        final (label, hint, kb, obscure) = switch (s.state) {
          'wait_phone' => ('Your Telegram phone number', '+94 77 123 4567', TextInputType.phone, false),
          'wait_code' => (
              s.codeType == 'authenticationCodeTypeTelegramMessage'
                  ? 'Enter the code Telegram sent to your Telegram app'
                  : 'Enter the code sent to you by SMS or call',
              '12345',
              TextInputType.number,
              false
            ),
          'wait_password' => (
              'Your Telegram two-step verification password${(s.hint ?? '').isNotEmpty ? ' (hint: ${s.hint})' : ''}',
              'Password',
              TextInputType.visiblePassword,
              true
            ),
          'wait_email' => ('Telegram asks for an email address for this login', 'you@example.com', TextInputType.emailAddress, false),
          _ => ('Enter the code sent to your email', '123456', TextInputType.number, false),
        };
        body = Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Text(label, style: const TextStyle(color: Colors.white70)),
          const SizedBox(height: 10),
          TextField(
            key: ValueKey(s.state),
            controller: _field,
            keyboardType: kb,
            obscureText: obscure,
            autocorrect: false,
            enableSuggestions: false,
            onSubmitted: (_) => _submit(s),
            decoration: InputDecoration(hintText: hint),
          ),
          const SizedBox(height: 12),
          FilledButton(
            onPressed: s.busy ? null : () => _submit(s),
            child: s.busy
                ? const SizedBox(width: 22, height: 22, child: CircularProgressIndicator(strokeWidth: 2.5))
                : const Text('Continue'),
          ),
        ]);
      case 'wait_registration':
        body = const Text('This number has no Telegram account. Create one in the Telegram app first, then come back.');
      case 'ready':
        final me = s.me;
        body = Row(children: [
          const Icon(Icons.check_circle, color: TvColors.ok),
          const SizedBox(width: 10),
          Expanded(child: Text('Signed in${me != null ? ' as ${me['first_name'] ?? ''} ${me['last_name'] ?? ''}'.trimRight() : ''}')),
        ]);
      default:
        body = const Row(children: [
          SizedBox(width: 20, height: 20, child: CircularProgressIndicator(strokeWidth: 2.5)),
          SizedBox(width: 12),
          Text('Connecting to Telegram…'),
        ]);
    }

    return Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
      body,
      if (s.error != null) ...[
        const SizedBox(height: 10),
        Text(s.error!, style: const TextStyle(color: TvColors.bad)),
      ],
    ]);
  }
}
