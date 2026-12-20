import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../core/native.dart';
import 'app_store.dart';

enum AppPhase { loading, onboarding, locked, ready, error }

class AppState {
  const AppState({
    this.phase = AppPhase.loading,
    this.paths,
    this.destinationName,
    this.destinationAvailable = false,
    this.destinationFreeBytes,
    this.error,
  });

  final AppPhase phase;
  final AppPaths? paths;
  final String? destinationName;
  final bool destinationAvailable;
  final int? destinationFreeBytes;
  final String? error;

  AppState copyWith({
    AppPhase? phase,
    AppPaths? paths,
    String? destinationName,
    bool? destinationAvailable,
    int? destinationFreeBytes,
    String? error,
  }) =>
      AppState(
        phase: phase ?? this.phase,
        paths: paths ?? this.paths,
        destinationName: destinationName ?? this.destinationName,
        destinationAvailable: destinationAvailable ?? this.destinationAvailable,
        destinationFreeBytes: destinationFreeBytes ?? this.destinationFreeBytes,
        error: error ?? this.error,
      );
}

final nativeProvider = Provider<NativeApi>((ref) => NativeApi());

final appProvider = NotifierProvider<AppController, AppState>(AppController.new);

class AppController extends Notifier<AppState> {
  AppStore? _store;

  AppStore get store => _store!;
  NativeApi get _n => ref.read(nativeProvider);
  AppPaths get paths => state.paths!;

  @override
  AppState build() {
    Future.microtask(init);
    return const AppState();
  }

  Future<void> init() async {
    try {
      final p = await _n.paths();
      final s = AppStore(p.store);
      await s.load();
      _store = s;
      final exists = await _n.core('vault_exists', {'db': p.db}) as bool;
      final unlocked = await _n.core('is_unlocked') as bool;
      state = AppState(
        phase: !exists ? AppPhase.onboarding : (unlocked ? AppPhase.ready : AppPhase.locked),
        paths: p,
        destinationName: s.destinationName,
      );
      if (unlocked) await reconnectDestination();
    } catch (e) {
      state = state.copyWith(phase: AppPhase.error, error: '$e');
    }
  }

  /// Whether a picked folder already holds a TeleVault vault (e.g. made by the PC).
  Future<bool> folderHasVault(FolderRef f) async =>
      await _n.core('target_has_vault', {'path': f.path}) as bool;

  Future<void> createVault(FolderRef folder, String password) async {
    final r = await _n.core('create_vault', {
      'db': paths.db,
      'password': password,
      'target_path': folder.path,
      'target_name': folder.name,
      'chunk_kib': 8192,
    }, true) as Map<String, dynamic>;
    await _finishSetup(r['target_id'] as String, folder.name);
  }

  Future<void> joinVault(FolderRef folder, String password) async {
    final r = await _n.core('join_vault', {
      'db': paths.db,
      'password': password,
      'target_path': folder.path,
      'target_name': folder.name,
      'chunk_kib': 8192,
    }, true) as Map<String, dynamic>;
    await _finishSetup(r['target_id'] as String, folder.name);
  }

  Future<void> _finishSetup(String targetId, String name) async {
    store
      ..targetId = targetId
      ..destinationName = name;
    await store.save();
    state = state.copyWith(phase: AppPhase.ready, destinationName: name);
    await reconnectDestination();
  }

  Future<void> unlock(String password) async {
    await _n.core('unlock', {'db': paths.db, 'password': password}, true);
    state = state.copyWith(phase: AppPhase.ready);
    await reconnectDestination();
  }

  Future<void> lock() async {
    await _n.core('lock');
    state = state.copyWith(phase: AppPhase.locked);
  }

  /// Re-open the remembered destination folder and point the engine at its
  /// current path. Returns whether it is reachable.
  Future<bool> reconnectDestination() async {
    var ok = false;
    int? free;
    try {
      final f = await _n.resolveFolder();
      final tid = store.targetId;
      if (f != null && tid != null) {
        await _n.core('set_target_path', {'target_id': tid, 'path': f.path});
        final h = await _n.core('target_health', {'target_id': tid}) as Map<String, dynamic>;
        ok = h['available'] == true;
        free = (h['free_bytes'] as num?)?.toInt();
      }
    } on TvError {
      ok = false;
    }
    state = state.copyWith(destinationAvailable: ok, destinationFreeBytes: free);
    return ok;
  }

  /// Point the existing destination at a folder again (after it moved or the
  /// bookmark broke). The folder must be the same TeleVault destination.
  Future<bool> relocateDestination() async {
    final f = await _n.pickFolder();
    if (f == null) return state.destinationAvailable;
    if (!await folderHasVault(f)) {
      throw TvError('INVALID_INPUT', 'That folder is not your TeleVault destination.');
    }
    store.destinationName = f.name;
    await store.save();
    state = state.copyWith(destinationName: f.name);
    return reconnectDestination();
  }

  Future<void> setIncludes({bool? photos, bool? videos}) async {
    if (photos != null) store.includePhotos = photos;
    if (videos != null) store.includeVideos = videos;
    await store.save();
    state = state.copyWith();
  }
}
