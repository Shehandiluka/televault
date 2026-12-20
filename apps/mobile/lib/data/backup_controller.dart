import 'dart:io';

import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../core/format.dart';
import '../core/native.dart';
import 'app_controller.dart';

class BackupState {
  const BackupState({
    this.running = false,
    this.total = 0,
    this.processed = 0,
    this.succeeded = 0,
    this.failed = 0,
    this.lastError,
    this.finishedAt,
    this.stopping = false,
  });

  final bool running;
  final int total;
  final int processed;
  final int succeeded;
  final int failed;
  final String? lastError;
  final DateTime? finishedAt;
  final bool stopping;

  double get progress => total == 0 ? 0 : processed / total;

  BackupState copyWith({
    bool? running,
    int? total,
    int? processed,
    int? succeeded,
    int? failed,
    String? lastError,
    DateTime? finishedAt,
    bool? stopping,
    bool clearError = false,
  }) =>
      BackupState(
        running: running ?? this.running,
        total: total ?? this.total,
        processed: processed ?? this.processed,
        succeeded: succeeded ?? this.succeeded,
        failed: failed ?? this.failed,
        lastError: clearError ? null : (lastError ?? this.lastError),
        finishedAt: finishedAt ?? this.finishedAt,
        stopping: stopping ?? this.stopping,
      );
}

final dashboardProvider = FutureProvider<Map<String, dynamic>>((ref) async {
  final app = ref.watch(appProvider);
  if (app.phase != AppPhase.ready) return const {};
  final d = await ref.read(nativeProvider).core('dashboard', {'db': app.paths!.db});
  return Map<String, dynamic>.from(d as Map);
});

class LibrarySummary {
  LibrarySummary(this.status, this.photos, this.videos, this.photosDone, this.videosDone);
  final String status;
  final int photos;
  final int videos;
  final int photosDone;
  final int videosDone;
}

final librarySummaryProvider = FutureProvider<LibrarySummary>((ref) async {
  ref.watch(backupProvider.select((s) => s.processed));
  final n = ref.read(nativeProvider);
  final status = await n.photoAuthStatus();
  if (status != 'authorized' && status != 'limited') return LibrarySummary(status, 0, 0, 0, 0);
  final assets = await n.listAssets();
  final done = ref.read(appProvider.notifier).store.done;
  var p = 0, v = 0, pd = 0, vd = 0;
  for (final a in assets) {
    if (a.isVideo) {
      v++;
      if (done.contains(a.id)) vd++;
    } else {
      p++;
      if (done.contains(a.id)) pd++;
    }
  }
  return LibrarySummary(status, p, v, pd, vd);
});

final backupProvider = NotifierProvider<BackupController, BackupState>(BackupController.new);

/// Runs a backup of the Photos library: one item at a time, export the
/// original(s) to a private staging folder, hand them to the Rust engine
/// (encrypt + upload + verify), and only mark the item done when the engine
/// reports every destination verified. Staging copies are deleted after each
/// item, so extra space needed is one item at a time.
class BackupController extends Notifier<BackupState> {
  bool _stopRequested = false;

  @override
  BackupState build() => const BackupState();

  NativeApi get _n => ref.read(nativeProvider);

  Future<void> stop() async {
    if (!state.running) return;
    _stopRequested = true;
    state = state.copyWith(stopping: true);
    await _n.stop();
  }

  Future<void> start() async {
    if (state.running) return;
    final app = ref.read(appProvider.notifier);
    _stopRequested = false;
    state = const BackupState(running: true);
    await _n.keepAwake(true);
    await _n.beginBackground();
    try {
      if (!await app.reconnectDestination()) {
        throw TvError('STORAGE_UNAVAILABLE', 'destination not reachable');
      }
      final auth = await _n.photoAuthStatus();
      if (auth != 'authorized' && auth != 'limited') {
        throw TvError('ACCESS_DENIED', 'Allow Photos access in Settings to back up your library.');
      }
      final store = app.store;
      final staging = app.paths.staging;
      await _clearDir(staging);
      final assets = (await _n.listAssets())
          .where((a) => a.isVideo ? store.includeVideos : store.includePhotos)
          .where((a) => !store.done.contains(a.id))
          .toList();
      state = state.copyWith(total: assets.length);

      for (final a in assets) {
        if (_stopRequested) break;
        final free = await _n.freeSpace();
        if (free != null && free < 500 * 1024 * 1024) {
          throw TvError('LOCAL_DISK_FULL', 'less than 500 MB free on this iPhone');
        }
        final dir = '$staging/${safeId(a.id)}';
        String? err;
        try {
          final files = await _n.exportAsset(a.id, dir);
          if (files.isNotEmpty) {
            final res = (await _n.core('backup_files', {'root': staging, 'paths': files}, true) as List)
                .cast<Map<String, dynamic>>();
            if (res.every((r) => r['backed_up'] == true)) {
              store.done.add(a.id);
              await store.save();
            } else {
              err = res.map((r) => r['error_code']).whereType<String>().firstOrNull ?? 'NOT_VERIFIED';
            }
          }
        } on TvError catch (e) {
          err = e.code;
        } finally {
          await _deleteDir(dir);
        }
        final ok = store.done.contains(a.id);
        state = state.copyWith(
          processed: state.processed + 1,
          succeeded: state.succeeded + (ok ? 1 : 0),
          failed: state.failed + (err == null ? 0 : 1),
          lastError: err,
        );
        ref.invalidate(dashboardProvider);
        if (err == 'STORAGE_UNAVAILABLE' || err == 'STORAGE_FULL' || err == 'LOCAL_DISK_FULL') break;
      }
    } on TvError catch (e) {
      state = state.copyWith(lastError: e.code);
    } catch (e) {
      state = state.copyWith(lastError: '$e');
    } finally {
      await _n.keepAwake(false);
      await _n.endBackground();
      state = state.copyWith(running: false, stopping: false, finishedAt: DateTime.now());
      ref.invalidate(dashboardProvider);
      ref.invalidate(librarySummaryProvider);
    }
  }

  Future<void> retryFailed() async {
    final app = ref.read(appProvider);
    await _n.core('retry_failed', {'db': app.paths!.db});
    await start();
  }

  Future<void> _clearDir(String path) async {
    final d = Directory(path);
    if (await d.exists()) {
      await for (final e in d.list()) {
        await e.delete(recursive: true);
      }
    } else {
      await d.create(recursive: true);
    }
  }

  Future<void> _deleteDir(String path) async {
    final d = Directory(path);
    if (await d.exists()) await d.delete(recursive: true);
  }
}
