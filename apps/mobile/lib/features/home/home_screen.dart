import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../app/theme.dart';
import '../../core/format.dart';
import '../../data/app_controller.dart';
import '../../data/backup_controller.dart';

class HomeScreen extends ConsumerWidget {
  const HomeScreen({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final app = ref.watch(appProvider);
    final b = ref.watch(backupProvider);
    final dash = ref.watch(dashboardProvider).valueOrNull ?? const {};
    final lib = ref.watch(librarySummaryProvider).valueOrNull;
    final last = DateTime.tryParse((dash['last_backup_at'] as String?) ?? '')?.toLocal();
    final failedJobs = (dash['jobs_failed'] as num?)?.toInt() ?? 0;
    final totalItems = lib == null ? 0 : lib.photos + lib.videos;
    final doneItems = lib == null ? 0 : lib.photosDone + lib.videosDone;
    final protectedAll = totalItems > 0 && doneItems >= totalItems;

    return RefreshIndicator(
      onRefresh: () async {
        await ref.read(appProvider.notifier).reconnectDestination();
        ref.invalidate(dashboardProvider);
        ref.invalidate(librarySummaryProvider);
      },
      child: ListView(
        padding: const EdgeInsets.fromLTRB(20, 16, 20, 32),
        children: [
          Text('TeleVault', style: Theme.of(context).textTheme.headlineMedium?.copyWith(fontWeight: FontWeight.w800)),
          const SizedBox(height: 16),
          _StatusCard(
            protectedAll: protectedAll,
            doneItems: doneItems,
            totalItems: totalItems,
            last: last,
            running: b.running,
          ),
          const SizedBox(height: 14),
          _DestinationChip(name: app.destinationName, available: app.destinationAvailable, free: app.destinationFreeBytes),
          const SizedBox(height: 14),
          if (b.running) ...[
            Card(
              child: Padding(
                padding: const EdgeInsets.all(18),
                child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                  Text(b.stopping ? 'Stopping after the current item…' : 'Backing up ${b.processed + 1 > b.total ? b.total : b.processed + 1} of ${b.total}',
                      style: const TextStyle(fontWeight: FontWeight.w600)),
                  const SizedBox(height: 12),
                  ClipRRect(
                    borderRadius: BorderRadius.circular(8),
                    child: LinearProgressIndicator(value: b.total == 0 ? null : b.progress, minHeight: 10),
                  ),
                  const SizedBox(height: 10),
                  const Text(
                    'Keep TeleVault open. iOS pauses apps in the background; the backup continues where it stopped next time.',
                    style: TextStyle(color: Colors.white60, fontSize: 12),
                  ),
                ]),
              ),
            ),
            const SizedBox(height: 14),
          ],
          if (!b.running && b.finishedAt != null)
            Padding(
              padding: const EdgeInsets.only(bottom: 14),
              child: Text(
                'Last run: ${b.succeeded} verified, ${b.failed} failed${b.lastError != null ? ' · ${explainError(b.lastError!)}' : ''}',
                style: TextStyle(color: b.lastError != null ? TvColors.warn : Colors.white70),
              ),
            ),
          FilledButton.icon(
            onPressed: b.stopping
                ? null
                : b.running
                    ? () => ref.read(backupProvider.notifier).stop()
                    : () => ref.read(backupProvider.notifier).start(),
            icon: Icon(b.running ? Icons.stop : Icons.cloud_upload),
            label: Text(b.running ? 'Stop' : 'Back up now'),
            style: b.running ? FilledButton.styleFrom(backgroundColor: TvColors.bad) : null,
          ),
          if (failedJobs > 0 && !b.running) ...[
            const SizedBox(height: 10),
            OutlinedButton.icon(
              onPressed: () => ref.read(backupProvider.notifier).retryFailed(),
              icon: const Icon(Icons.refresh),
              label: Text('Retry $failedJobs failed'),
            ),
          ],
          const SizedBox(height: 20),
          GridView.count(
            crossAxisCount: 2,
            shrinkWrap: true,
            physics: const NeverScrollableScrollPhysics(),
            mainAxisSpacing: 12,
            crossAxisSpacing: 12,
            childAspectRatio: 1.6,
            children: [
              _Stat(Icons.photo, 'Photos', lib == null ? '–' : '${lib.photosDone} / ${lib.photos}'),
              _Stat(Icons.videocam, 'Videos', lib == null ? '–' : '${lib.videosDone} / ${lib.videos}'),
              _Stat(Icons.storage, 'Backed-up data', formatBytes((dash['original_bytes'] as num?) ?? 0)),
              _Stat(Icons.error_outline, 'Waiting / failed', '${dash['jobs_waiting'] ?? 0} / $failedJobs'),
            ],
          ),
        ],
      ),
    );
  }
}

class _StatusCard extends StatelessWidget {
  const _StatusCard({required this.protectedAll, required this.doneItems, required this.totalItems, required this.last, required this.running});
  final bool protectedAll;
  final int doneItems;
  final int totalItems;
  final DateTime? last;
  final bool running;

  @override
  Widget build(BuildContext context) {
    final color = protectedAll ? TvColors.ok : (running ? TvColors.seed : TvColors.warn);
    final title = totalItems == 0
        ? 'Ready to protect your library'
        : protectedAll
            ? 'Everything is backed up'
            : '${totalItems - doneItems} items not backed up yet';
    return Container(
      padding: const EdgeInsets.all(22),
      decoration: BoxDecoration(
        borderRadius: BorderRadius.circular(24),
        gradient: LinearGradient(
          colors: [color.withValues(alpha: 0.35), TvColors.card],
          begin: Alignment.topLeft,
          end: Alignment.bottomRight,
        ),
      ),
      child: Row(children: [
        Icon(protectedAll ? Icons.verified_user : Icons.shield_outlined, size: 48, color: color),
        const SizedBox(width: 16),
        Expanded(
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text(title, style: const TextStyle(fontSize: 18, fontWeight: FontWeight.w700)),
            const SizedBox(height: 6),
            Text('Last verified backup: ${formatAgo(last)}', style: const TextStyle(color: Colors.white70)),
            const SizedBox(height: 2),
            const Text('Counted only after the copy is read back and checked.',
                style: TextStyle(color: Colors.white38, fontSize: 11)),
          ]),
        ),
      ]),
    );
  }
}

class _DestinationChip extends StatelessWidget {
  const _DestinationChip({required this.name, required this.available, required this.free});
  final String? name;
  final bool available;
  final int? free;

  @override
  Widget build(BuildContext context) {
    return Card(
      child: ListTile(
        leading: Icon(available ? Icons.usb : Icons.usb_off, color: available ? TvColors.ok : TvColors.warn),
        title: Text(name ?? 'No destination'),
        subtitle: Text(available
            ? 'Connected${free != null ? ' · ${formatBytes(free!)} free' : ''}'
            : 'Not reachable — connect the drive or share, then pull to refresh'),
      ),
    );
  }
}

class _Stat extends StatelessWidget {
  const _Stat(this.icon, this.label, this.value);
  final IconData icon;
  final String label;
  final String value;

  @override
  Widget build(BuildContext context) {
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(14),
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, mainAxisAlignment: MainAxisAlignment.spaceBetween, children: [
          Icon(icon, color: TvColors.seed),
          Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text(value, style: const TextStyle(fontSize: 18, fontWeight: FontWeight.w700)),
            Text(label, style: const TextStyle(color: Colors.white60, fontSize: 12)),
          ]),
        ]),
      ),
    );
  }
}
