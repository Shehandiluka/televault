import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

import '../../app/theme.dart';
import '../../core/format.dart';
import '../../core/native.dart';
import '../../data/app_controller.dart';
import '../../data/backup_controller.dart';

final _infoProvider = FutureProvider<Map<String, dynamic>>((ref) async =>
    Map<String, dynamic>.from(await ref.read(nativeProvider).core('info') as Map));

class SettingsScreen extends ConsumerWidget {
  const SettingsScreen({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final app = ref.watch(appProvider);
    final info = ref.watch(_infoProvider).valueOrNull;
    final running = ref.watch(backupProvider).running;
    return ListView(
      padding: const EdgeInsets.fromLTRB(20, 16, 20, 32),
      children: [
        Text('Settings', style: Theme.of(context).textTheme.headlineMedium?.copyWith(fontWeight: FontWeight.w800)),
        const SizedBox(height: 16),
        const _Header('Backup destinations'),
        Card(
          child: Column(children: [
            for (final d in app.destinations)
              ListTile(
                leading: Icon(d['type'] == 'telegram' ? Icons.send : Icons.usb,
                    color: d['available'] == true ? TvColors.ok : TvColors.warn),
                title: Text('${d['name']}'),
                subtitle: Text(d['available'] == true
                    ? 'Connected${d['free_bytes'] != null ? ' · ${formatBytes(d['free_bytes'] as num)} free' : ''}'
                    : 'Not reachable · ${d['message'] ?? ''}'),
              ),
            ListTile(
              leading: const Icon(Icons.refresh),
              title: const Text('Check connections'),
              onTap: () => ref.read(appProvider.notifier).reconnectDestination(),
            ),
            if (!app.destinations.any((d) => d['type'] == 'telegram'))
              ListTile(
                leading: const Icon(Icons.add),
                title: const Text('Add Telegram destination'),
                subtitle: const Text('Keeps a second encrypted copy in your Telegram account'),
                onTap: running ? null : () => context.push('/telegram-add'),
              ),
            if (app.destinations.any((d) => d['type'] != 'telegram'))
              ListTile(
                leading: const Icon(Icons.drive_folder_upload),
                title: const Text('Locate destination folder again'),
                subtitle: const Text('Use if the drive or share was renamed or moved'),
                onTap: running
                    ? null
                    : () async {
                        try {
                          await ref.read(appProvider.notifier).relocateDestination();
                        } on TvError catch (e) {
                          if (context.mounted) {
                            ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(e.message)));
                          }
                        }
                      },
              ),
            ListTile(
              leading: const Icon(Icons.cloud_sync),
              title: const Text('Load backups from other devices'),
              subtitle: const Text('Reads the encrypted file lists at your destinations'),
              onTap: running
                  ? null
                  : () async {
                      final messenger = ScaffoldMessenger.of(context);
                      try {
                        final n = await ref.read(appProvider.notifier).refreshCatalog();
                        messenger.showSnackBar(SnackBar(content: Text('$n new files found')));
                      } on TvError catch (e) {
                        messenger.showSnackBar(SnackBar(content: Text(e.message)));
                      }
                    },
            ),
          ]),
        ),
        const SizedBox(height: 20),
        const _Header('Security'),
        Card(
          child: Column(children: [
            const ListTile(
              leading: Icon(Icons.lock_outline),
              title: Text('Encryption'),
              subtitle: Text('AES-256-GCM per chunk · Argon2id password key · files and names encrypted before they leave this iPhone'),
            ),
            ListTile(
              leading: const Icon(Icons.lock),
              title: const Text('Lock now'),
              enabled: !running,
              onTap: () => ref.read(appProvider.notifier).lock(),
            ),
            const ListTile(
              leading: Icon(Icons.warning_amber, color: TvColors.warn),
              title: Text('Recovery'),
              subtitle: Text(
                  'Your backups can be restored on any device from the destination folder with your password '
                  '(PC: televault recover). If the password is lost, nobody can decrypt them.'),
            ),
          ]),
        ),
        const SizedBox(height: 20),
        const _Header('About'),
        Card(
          child: ListTile(
            leading: const Icon(Icons.info_outline),
            title: const Text('TeleVault for iPhone'),
            subtitle: Text(info == null
                ? '…'
                : 'Core ${info['crate_version']} · protocol v${info['protocol_version']} · FFI v${info['ffi_version']}'),
          ),
        ),
      ],
    );
  }
}

class _Header extends StatelessWidget {
  const _Header(this.text);
  final String text;

  @override
  Widget build(BuildContext context) => Padding(
        padding: const EdgeInsets.only(left: 4, bottom: 8),
        child: Text(text.toUpperCase(), style: const TextStyle(color: Colors.white54, fontSize: 12, letterSpacing: 1.1)),
      );
}
