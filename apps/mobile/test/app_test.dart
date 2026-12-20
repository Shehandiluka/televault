import 'dart:convert';
import 'dart:io';

import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:televault/app/app.dart';
import 'package:televault/core/format.dart';
import 'package:televault/core/native.dart';
import 'package:televault/data/app_store.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  group('format', () {
    test('bytes', () {
      expect(formatBytes(0), '0 B');
      expect(formatBytes(1536), '1.5 KB');
      expect(formatBytes(3 * 1024 * 1024 * 1024), '3.0 GB');
    });
    test('safeId strips path characters', () {
      expect(safeId('ABC/L0/001'), 'ABC_L0_001');
    });
    test('ago', () {
      final now = DateTime(2026, 1, 1, 12);
      expect(formatAgo(null), 'Never');
      expect(formatAgo(now.subtract(const Duration(minutes: 5)), now: now), '5 min ago');
    });
  });

  test('app store round-trips and survives damage', () async {
    final dir = await Directory.systemTemp.createTemp('tvstore');
    final s = AppStore('${dir.path}/s.json')
      ..targetId = 't1'
      ..done.addAll(['a', 'b']);
    await s.save();
    final s2 = AppStore('${dir.path}/s.json');
    await s2.load();
    expect(s2.targetId, 't1');
    expect(s2.done, {'a', 'b'});
    await File('${dir.path}/s.json').writeAsString('{broken');
    final s3 = AppStore('${dir.path}/s.json');
    await s3.load();
    expect(s3.done, isEmpty);
  });

  test('core errors become TvError with code', () async {
    const ch = MethodChannel('televault/native');
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger.setMockMethodCallHandler(ch, (call) async {
      return jsonEncode({'ok': false, 'code': 'WRONG_PASSWORD', 'message': 'wrong password'});
    });
    final n = NativeApi(ch);
    expect(() => n.core('unlock'), throwsA(isA<TvError>().having((e) => e.code, 'code', 'WRONG_PASSWORD')));
  });

  testWidgets('first launch shows onboarding', (tester) async {
    const ch = MethodChannel('televault/native');
    final tmp = Directory.systemTemp.createTempSync('tvapp').path;
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger.setMockMethodCallHandler(ch, (call) async {
      switch (call.method) {
        case 'paths':
          return {'db': '$tmp/tv.db', 'staging': '$tmp/st', 'restore': '$tmp/r', 'store': '$tmp/s.json', 'support': tmp};
        case 'core':
          final req = jsonDecode((call.arguments as Map)['json'] as String) as Map;
          final data = switch (req['cmd']) { 'vault_exists' => false, 'is_unlocked' => false, _ => null };
          return jsonEncode({'ok': true, 'data': data});
      }
      return null;
    });
    await tester.pumpWidget(const ProviderScope(child: TeleVaultApp()));
    await tester.runAsync(() => Future<void>.delayed(const Duration(milliseconds: 200)));
    await tester.pumpAndSettle();
    expect(find.text('Telegram'), findsOneWidget);
    expect(find.text('Drive or PC folder'), findsOneWidget);
  });
}
