import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../core/config.dart';
import '../core/native.dart';
import 'app_controller.dart';

class TgState {
  const TgState({this.state = 'not_started', this.hint, this.codeType, this.me, this.busy = false, this.error});
  final String state;
  final String? hint;
  final String? codeType;
  final Map<String, dynamic>? me;
  final bool busy;
  final String? error;

  bool get ready => state == 'ready';

  TgState copyWith({String? state, String? hint, String? codeType, Map<String, dynamic>? me, bool? busy, String? error, bool clearError = false}) =>
      TgState(
        state: state ?? this.state,
        hint: hint ?? this.hint,
        codeType: codeType ?? this.codeType,
        me: me ?? this.me,
        busy: busy ?? this.busy,
        error: clearError ? null : (error ?? this.error),
      );
}

final telegramProvider = NotifierProvider<TelegramController, TgState>(TelegramController.new);

/// Telegram login and channel helpers. All network/crypto work happens in the
/// Rust core through TDLib; this only drives the steps.
class TelegramController extends Notifier<TgState> {
  @override
  TgState build() => const TgState();

  NativeApi get _n => ref.read(nativeProvider);

  int get apiId {
    final s = ref.read(appProvider.notifier).store;
    return (s.tgApiId ?? 0) > 0 ? s.tgApiId! : TgConfig.buildApiId;
  }

  String get apiHash {
    final s = ref.read(appProvider.notifier).store;
    return (s.tgApiHash ?? '').isNotEmpty ? s.tgApiHash! : TgConfig.buildApiHash;
  }

  bool get configured => apiId > 0 && apiHash.isNotEmpty;

  Future<void> setApiCredentials(int id, String hash) async {
    final s = ref.read(appProvider.notifier).store
      ..tgApiId = id
      ..tgApiHash = hash;
    await s.save();
    state = state.copyWith(clearError: true);
  }

  void _apply(dynamic r) {
    final m = Map<String, dynamic>.from(r as Map);
    state = state.copyWith(
      state: m['state'] as String? ?? state.state,
      hint: m['hint'] as String?,
      codeType: m['code_type'] as String?,
      busy: false,
      clearError: true,
    );
  }

  Future<void> _run(Future<dynamic> Function() f) async {
    state = state.copyWith(busy: true, clearError: true);
    try {
      _apply(await f());
      if (state.ready) await loadMe();
    } on TvError catch (e) {
      state = state.copyWith(busy: false, error: e.message.isEmpty ? e.code : e.message);
    }
  }

  Future<bool> available() async => await _n.core('tg_available') as bool;

  /// Start TDLib (idempotent). The session database is encrypted with a
  /// random key kept in the iOS Keychain.
  Future<void> start() async {
    if (!configured) {
      state = state.copyWith(state: 'not_configured');
      return;
    }
    final app = ref.read(appProvider.notifier);
    await _run(() async {
      final key = await _n.secretKey('tdlib-db-key');
      if (key == null) throw TvError('KEYCHAIN', 'could not create the Telegram session key');
      return _n.core('tg_start', {
        'api_id': apiId,
        'api_hash': apiHash,
        'dir': app.paths.tdlib,
        'db_key': key,
        'device_model': await _n.deviceModel(),
      });
    });
  }

  Future<void> refresh() async {
    try {
      _apply(await _n.core('tg_state'));
      if (state.ready && state.me == null) await loadMe();
    } on TvError catch (e) {
      state = state.copyWith(error: e.message);
    }
  }

  Future<void> loadMe() async {
    try {
      state = state.copyWith(me: Map<String, dynamic>.from(await _n.core('tg_me') as Map));
    } on TvError {
      // name is cosmetic
    }
  }

  Future<void> phone(String p) => _run(() => _n.core('tg_phone', {'phone': p.replaceAll(' ', '')}));
  Future<void> code(String c) => _run(() => _n.core('tg_code', {'code': c.trim()}));
  Future<void> password(String p) => _run(() => _n.core('tg_password', {'password': p}));
  Future<void> email(String e) => _run(() => _n.core('tg_email', {'email': e.trim()}));
  Future<void> emailCode(String c) => _run(() => _n.core('tg_email_code', {'code': c.trim()}));

  Future<void> logout() async {
    await _n.core('tg_logout');
    state = const TgState(state: 'closed');
  }

  Future<List<Map<String, dynamic>>> findVaults() async =>
      ((await _n.core('tg_find_vaults', const {}, true)) as List).cast<Map<String, dynamic>>();
}
