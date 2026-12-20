import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../app/theme.dart';
import '../../data/app_controller.dart';
import '../../data/backup_controller.dart';

class LibraryScreen extends ConsumerWidget {
  const LibraryScreen({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final lib = ref.watch(librarySummaryProvider);
    final store = ref.read(appProvider.notifier).store;
    ref.watch(appProvider);
    return ListView(
      padding: const EdgeInsets.fromLTRB(20, 16, 20, 32),
      children: [
        Text('Library', style: Theme.of(context).textTheme.headlineMedium?.copyWith(fontWeight: FontWeight.w800)),
        const SizedBox(height: 16),
        lib.when(
          loading: () => const Padding(padding: EdgeInsets.all(32), child: Center(child: CircularProgressIndicator())),
          error: (e, _) => Text('$e'),
          data: (s) {
            if (s.status != 'authorized' && s.status != 'limited') {
              return Card(
                child: Padding(
                  padding: const EdgeInsets.all(18),
                  child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                    const Text('Photos access needed', style: TextStyle(fontWeight: FontWeight.w700, fontSize: 16)),
                    const SizedBox(height: 8),
                    Text(s.status == 'denied'
                        ? 'Access was denied. Open iOS Settings → TeleVault → Photos and choose Full Access.'
                        : 'Allow TeleVault to read your original photos and videos.'),
                    const SizedBox(height: 12),
                    FilledButton(
                      onPressed: () async {
                        await ref.read(nativeProvider).requestPhotoAuth();
                        ref.invalidate(librarySummaryProvider);
                      },
                      child: const Text('Allow access'),
                    ),
                  ]),
                ),
              );
            }
            return Column(children: [
              _Row(Icons.photo, 'Photos', s.photosDone, s.photos),
              const SizedBox(height: 12),
              _Row(Icons.videocam, 'Videos', s.videosDone, s.videos),
              if (s.status == 'limited') ...[
                const SizedBox(height: 12),
                Card(
                  child: ListTile(
                    leading: const Icon(Icons.info_outline, color: TvColors.warn),
                    title: const Text('Limited access'),
                    subtitle: const Text('Only the photos you selected are visible to TeleVault.'),
                    trailing: TextButton(
                      onPressed: () async {
                        await ref.read(nativeProvider).presentLimitedPicker();
                        ref.invalidate(librarySummaryProvider);
                      },
                      child: const Text('Manage'),
                    ),
                  ),
                ),
              ],
            ]);
          },
        ),
        const SizedBox(height: 24),
        const Text('Include in backup', style: TextStyle(fontWeight: FontWeight.w700)),
        const SizedBox(height: 8),
        Card(
          child: Column(children: [
            SwitchListTile(
              value: store.includePhotos,
              onChanged: (v) => ref.read(appProvider.notifier).setIncludes(photos: v),
              title: const Text('Photos'),
              subtitle: const Text('Original HEIC/JPEG/RAW + Live Photo video'),
            ),
            SwitchListTile(
              value: store.includeVideos,
              onChanged: (v) => ref.read(appProvider.notifier).setIncludes(videos: v),
              title: const Text('Videos'),
              subtitle: const Text('Original quality, no transcoding'),
            ),
          ]),
        ),
        const SizedBox(height: 16),
        const Text(
          'TeleVault backs up the original files exactly as captured. Edits made in the Photos app are not included in this version.',
          style: TextStyle(color: Colors.white54, fontSize: 12),
        ),
      ],
    );
  }
}

class _Row extends StatelessWidget {
  const _Row(this.icon, this.label, this.done, this.total);
  final IconData icon;
  final String label;
  final int done;
  final int total;

  @override
  Widget build(BuildContext context) {
    final p = total == 0 ? 0.0 : done / total;
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(18),
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Row(children: [
            Icon(icon, color: TvColors.seed),
            const SizedBox(width: 10),
            Text(label, style: const TextStyle(fontWeight: FontWeight.w700, fontSize: 16)),
            const Spacer(),
            Text('$done / $total'),
          ]),
          const SizedBox(height: 12),
          ClipRRect(
            borderRadius: BorderRadius.circular(6),
            child: LinearProgressIndicator(
              value: p,
              minHeight: 8,
              color: p >= 1 ? TvColors.ok : TvColors.seed,
              backgroundColor: Colors.white10,
            ),
          ),
        ]),
      ),
    );
  }
}
