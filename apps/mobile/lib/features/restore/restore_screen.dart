import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../app/theme.dart';
import '../../core/format.dart';
import '../../core/native.dart';
import '../../data/app_controller.dart';

final _searchProvider = StateProvider<String>((ref) => '');

final versionsProvider = FutureProvider<List<Map<String, dynamic>>>((ref) async {
  final app = ref.watch(appProvider);
  if (app.phase != AppPhase.ready) return const [];
  final q = ref.watch(_searchProvider);
  final l = await ref.read(nativeProvider).core('versions', {'db': app.paths!.db, 'limit': 500, 'search': q});
  return (l as List).cast<Map<String, dynamic>>();
});

class RestoreScreen extends ConsumerWidget {
  const RestoreScreen({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final versions = ref.watch(versionsProvider);
    return Column(children: [
      Padding(
        padding: const EdgeInsets.fromLTRB(20, 16, 20, 8),
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Text('Restore', style: Theme.of(context).textTheme.headlineMedium?.copyWith(fontWeight: FontWeight.w800)),
          const SizedBox(height: 12),
          TextField(
            decoration: const InputDecoration(prefixIcon: Icon(Icons.search), hintText: 'Search file name'),
            onChanged: (v) => ref.read(_searchProvider.notifier).state = v.trim(),
          ),
        ]),
      ),
      Expanded(
        child: versions.when(
          loading: () => const Center(child: CircularProgressIndicator()),
          error: (e, _) => Center(child: Text('$e')),
          data: (l) => l.isEmpty
              ? const Center(child: Text('No backed-up files yet', style: TextStyle(color: Colors.white60)))
              : RefreshIndicator(
                  onRefresh: () async => ref.invalidate(versionsProvider),
                  child: ListView.separated(
                    padding: const EdgeInsets.fromLTRB(12, 4, 12, 24),
                    itemCount: l.length,
                    separatorBuilder: (_, __) => const SizedBox(height: 6),
                    itemBuilder: (context, i) => _VersionTile(v: l[i]),
                  ),
                ),
        ),
      ),
    ]);
  }
}

class _VersionTile extends ConsumerWidget {
  const _VersionTile({required this.v});
  final Map<String, dynamic> v;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final media = v['media_type'] as String;
    final verified = v['verified'] == true;
    final ns = (v['source_mtime_ns'] as num?)?.toInt();
    final date = ns == null ? null : DateTime.fromMicrosecondsSinceEpoch(ns ~/ 1000);
    return Card(
      child: ListTile(
        leading: Icon(media == 'video' ? Icons.videocam : (media == 'photo' ? Icons.photo : Icons.description)),
        title: Text(v['name'] as String, maxLines: 1, overflow: TextOverflow.ellipsis),
        subtitle: Text('${formatBytes(v['size'] as num)}${date != null ? ' · ${formatAgo(date)}' : ''}'),
        trailing: Icon(verified ? Icons.verified : Icons.hourglass_top, color: verified ? TvColors.ok : TvColors.warn),
        onTap: verified ? () => _restore(context, ref) : null,
      ),
    );
  }

  Future<void> _restore(BuildContext context, WidgetRef ref) async {
    final media = v['media_type'] as String;
    final choice = await showModalBottomSheet<String>(
      context: context,
      builder: (c) => SafeArea(
        child: Column(mainAxisSize: MainAxisSize.min, children: [
          ListTile(
            leading: const Icon(Icons.folder),
            title: const Text('Restore to Files'),
            subtitle: const Text('On My iPhone → TeleVault → Restored'),
            onTap: () => Navigator.pop(c, 'files'),
          ),
          if (media == 'photo' || media == 'video')
            ListTile(
              leading: const Icon(Icons.photo_library),
              title: const Text('Restore to Photos'),
              onTap: () => Navigator.pop(c, 'photos'),
            ),
        ]),
      ),
    );
    if (choice == null || !context.mounted) return;
    final messenger = ScaffoldMessenger.of(context);
    messenger.showSnackBar(const SnackBar(content: Text('Restoring and verifying…')));
    try {
      final n = ref.read(nativeProvider);
      final app = ref.read(appProvider.notifier);
      if (!await app.reconnectDestination()) throw TvError('STORAGE_UNAVAILABLE', '');
      final r = await n.core('restore', {'version_id': v['version_id'], 'out_dir': app.paths.restore}, true)
          as Map<String, dynamic>;
      if (choice == 'photos') {
        await n.saveToPhotos(r['path'] as String, media == 'video');
      }
      messenger
        ..hideCurrentSnackBar()
        ..showSnackBar(SnackBar(
          content: Text(choice == 'photos'
              ? 'Restored to Photos (SHA-256 verified)'
              : 'Restored to Files: ${(r['path'] as String).split('/').last} (SHA-256 verified)'),
        ));
    } on TvError catch (e) {
      messenger
        ..hideCurrentSnackBar()
        ..showSnackBar(SnackBar(content: Text('Restore failed: ${explainError(e.code)}')));
    }
  }
}
