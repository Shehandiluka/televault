import 'dart:convert';

import 'package:flutter/services.dart';

/// Error from the Rust core or the native layer, with a stable code
/// (e.g. WRONG_PASSWORD, STORAGE_UNAVAILABLE, INTEGRITY_FAILED).
class TvError implements Exception {
  TvError(this.code, this.message);
  final String code;
  final String message;
  @override
  String toString() => '$code: $message';
}

class PhotoAsset {
  PhotoAsset({required this.id, required this.isVideo, required this.isLive, required this.created});
  final String id;
  final bool isVideo;
  final bool isLive;
  final DateTime created;

  factory PhotoAsset.fromMap(Map<dynamic, dynamic> m) => PhotoAsset(
        id: m['id'] as String,
        isVideo: m['type'] == 'video',
        isLive: m['live'] == true,
        created: DateTime.fromMillisecondsSinceEpoch((m['created'] as num).toInt()),
      );
}

class FolderRef {
  FolderRef(this.path, this.name);
  final String path;
  final String name;
}

class AppPaths {
  AppPaths(this.m);
  final Map<String, String> m;
  String get db => m['db']!;
  String get staging => m['staging']!;
  String get restore => m['restore']!;
  String get store => m['store']!;
  String get tdlib => m['tdlib'] ?? '${m['support']}/tdlib';
}

/// Thin wrapper over the `televault/native` method channel. All engine work is
/// done in Rust; this class only moves JSON across.
class NativeApi {
  NativeApi([MethodChannel? channel]) : _ch = channel ?? const MethodChannel('televault/native');
  final MethodChannel _ch;

  Future<dynamic> core(String cmd, [Map<String, dynamic> args = const {}, bool long = false]) async {
    final String? out;
    try {
      out = await _ch.invokeMethod<String>('core', {
        'json': jsonEncode({'cmd': cmd, 'args': args}),
        'long': long,
      });
    } on PlatformException catch (e) {
      throw TvError(e.code, e.message ?? '');
    }
    if (out == null) throw TvError('INTERNAL', 'no response from core');
    final m = jsonDecode(out) as Map<String, dynamic>;
    if (m['ok'] == true) return m['data'];
    throw TvError(m['code'] as String? ?? 'INTERNAL', m['message'] as String? ?? '');
  }

  Future<T?> _call<T>(String method, [Map<String, dynamic>? args]) async {
    try {
      return await _ch.invokeMethod<T>(method, args);
    } on PlatformException catch (e) {
      throw TvError(e.code, e.message ?? '');
    }
  }

  Future<void> stop() => _call('stop');
  Future<AppPaths> paths() async => AppPaths(Map<String, String>.from((await _call<Map>('paths'))!));
  Future<String> photoAuthStatus() async => (await _call<String>('photoAuthStatus')) ?? 'unknown';
  Future<String> requestPhotoAuth() async => (await _call<String>('requestPhotoAuth')) ?? 'unknown';
  Future<void> presentLimitedPicker() => _call('presentLimitedPicker');

  Future<List<PhotoAsset>> listAssets() async {
    final l = await _call<List>('listAssets') ?? const [];
    return l.map((e) => PhotoAsset.fromMap(e as Map)).toList();
  }

  Future<List<String>> exportAsset(String id, String dir) async {
    final m = await _call<Map>('exportAsset', {'id': id, 'dir': dir});
    return ((m?['files'] as List?) ?? const []).cast<String>();
  }

  Future<FolderRef?> pickFolder() async {
    final m = await _call<Map>('pickFolder');
    if (m == null) return null;
    return FolderRef(m['path'] as String, m['name'] as String);
  }

  /// Re-open the remembered destination. Throws if it is not reachable now
  /// (drive unplugged, share offline).
  Future<FolderRef?> resolveFolder() async {
    final m = await _call<Map>('resolveFolder');
    if (m == null) return null;
    if (m['error'] != null) throw TvError('STORAGE_UNAVAILABLE', 'Destination folder is not reachable');
    return FolderRef(m['path'] as String, m['name'] as String);
  }

  Future<void> saveToPhotos(String path, bool isVideo) => _call('saveToPhotos', {'path': path, 'video': isVideo});
  Future<void> keepAwake(bool on) => _call('keepAwake', {'on': on});
  Future<void> beginBackground() => _call('beginBackground');
  Future<void> endBackground() => _call('endBackground');
  /// Random 32-byte secret kept in the iOS Keychain (base64).
  Future<String?> secretKey(String name) => _call<String>('secretKey', {'name': name});
  Future<String> deviceModel() async => (await _call<String>('deviceModel')) ?? 'iPhone';
  Future<int?> freeSpace() async => (await _call<num>('freeSpace'))?.toInt();
}
