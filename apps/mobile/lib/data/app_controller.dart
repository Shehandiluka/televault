import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../core/native.dart';
import 'app_store.dart';
import 'telegram_controller.dart';

enum AppPhase { loading, onboarding, locked, ready, error }

class AppState {
  const AppState({
    this.phase = AppPhase.loading,
    this.paths,
    this.destinationName,
    this.destinationAvailable = false,
    this.destinationFreeBytes,
    this.error,
    this.destinations = const [],
  });

  final AppPhase phase;
  final AppPaths? paths;
  final String? destinationName;
  final bool destinationAvailable;
  final int? destinationFreeBytes;
  final String? error;
  /// Every destination with live status: {id, type, name, available, free_bytes, message}
  final List<Map<String, dynamic>> destinations;

  AppState copyWith({
    AppPhase? phase,
    AppPaths? paths,
    String? destinationName,
    bool? destinationAvailable,
    int? destinationFreeBytes,
    String? error,
    List<Map<String, dynamic>>? destinations,
  }) =>
      AppState(
        phase: phase ?? this.phase,
        paths: paths ?? this.paths,
        destinationName: destinationName ?? this.destinationName,
        destinationAvailable: destinationAvailable ?? this.destinationAvailable,
        destinationFreeBytes: destinationFreeBytes ?? this.destinationFreeBytes,
        error: error ?? this.error,
        destinations: destinations ?? this.destinations,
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
      if (unlocked) {
        await _startTelegramIfUsed();
        await reconnectDestination();
      }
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

  Future<void> createVaultOnTelegram(String password) async {
    await _n.core('tg_create_vault', {'db': paths.db, 'password': password}, true);
    store.telegram = true;
    await _finishSetup(null, 'Telegram');
  }

  Future<Map<String, dynamic>> joinVaultOnTelegram(int chatId, String password) async {
    final r = await _n.core('tg_join_vault', {'db': paths.db, 'password': password, 'chat_id': chatId}, true)
        as Map<String, dynamic>;
    store.telegram = true;
    await _finishSetup(null, 'Telegram');
    return r;
  }

  /// Add Telegram as an extra destination (creates a private channel).
  Future<void> addTelegramDestination() async {
    await _n.core('tg_add_target', const {}, true);
    store.telegram = true;
    await store.save();
    await reconnectDestination();
  }

  /// Pull in backups made by other devices of this vault (reads manifests).
  Future<int> refreshCatalog() async {
    var n = 0;
    for (final d in state.destinations) {
      if (d['available'] != true) continue;
      final r = await _n.core('import_catalog', {'target_id': d['id']}, true) as Map<String, dynamic>;
      n += (r['imported'] as num).toInt();
    }
    return n;
  }

  Future<void> _finishSetup(String? targetId, String name) async {
    store
      ..targetId = targetId ?? store.targetId
      ..destinationName = store.destinationName ?? name;
    await store.save();
    state = state.copyWith(phase: AppPhase.ready, destinationName: name);
    await reconnectDestination();
  }

  Future<void> unlock(String password) async {
    await _n.core('unlock', {'db': paths.db, 'password': password}, true);
    state = state.copyWith(phase: AppPhase.ready);
    await _startTelegramIfUsed();
    await reconnectDestination();
  }

  Future<void> _startTelegramIfUsed() async {
    if (!store.telegram) return;
    try {
      await ref.read(telegramProvider.notifier).start();
    } catch (_) {
      // shown as "Telegram not connected" in destinations
    }
  }

  Future<void> lock() async {
    await _n.core('lock');
    state = state.copyWith(phase: AppPhase.locked);
  }

  /// Re-open the remembered destination folder (if any), point the engine at
  /// its current path, then read the live status of every destination.
  /// Returns whether at least one destination is reachable.
  Future<bool> reconnectDestination() async {
    try {
      final tid = store.targetId;
      if (tid != null) {
        final f = await _n.resolveFolder();
        if (f != null) await _n.core('set_target_path', {'target_id': tid, 'path': f.path});
      }
    } on TvError {
      // folder unreachable: reported by targets_health below
    }
    var list = <Map<String, dynamic>>[];
    try {
      list = ((await _n.core('targets_health', const {}, true)) as List).cast<Map<String, dynamic>>();
    } on TvError {
      list = const [];
    }
    final local = list.where((d) => d['type'] != 'telegram').firstOrNull;
    final any = list.any((d) => d['available'] == true);
    state = state.copyWith(
      destinations: list,
      destinationAvailable: any,
      destinationFreeBytes: (local?['free_bytes'] as num?)?.toInt(),
      destinationName: list.isEmpty ? state.destinationName : list.map((d) => d['name']).join(' + '),
    );
    return any;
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
