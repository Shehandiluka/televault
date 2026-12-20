import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

import '../data/app_controller.dart';
import '../features/home/home_screen.dart';
import '../features/home/shell.dart';
import '../features/library/library_screen.dart';
import '../features/onboarding/onboarding_screen.dart';
import '../features/onboarding/unlock_screen.dart';
import '../features/restore/restore_screen.dart';
import '../features/settings/settings_screen.dart';
import '../features/telegram/add_telegram_screen.dart';

final routerProvider = Provider<GoRouter>((ref) {
  final phase = ValueNotifier<AppState>(ref.read(appProvider));
  ref.listen<AppState>(appProvider, (_, next) => phase.value = next);
  ref.onDispose(phase.dispose);

  return GoRouter(
    initialLocation: '/home',
    refreshListenable: phase,
    redirect: (context, st) {
      final loc = st.matchedLocation;
      switch (phase.value.phase) {
        case AppPhase.loading:
        case AppPhase.error:
          return loc == '/splash' ? null : '/splash';
        case AppPhase.onboarding:
          return loc == '/onboarding' ? null : '/onboarding';
        case AppPhase.locked:
          return loc == '/unlock' ? null : '/unlock';
        case AppPhase.ready:
          return (loc == '/splash' || loc == '/onboarding' || loc == '/unlock') ? '/home' : null;
      }
    },
    routes: [
      GoRoute(path: '/splash', builder: (_, __) => const SplashScreen()),
      GoRoute(path: '/onboarding', builder: (_, __) => const OnboardingScreen()),
      GoRoute(path: '/unlock', builder: (_, __) => const UnlockScreen()),
      GoRoute(path: '/telegram-add', builder: (_, __) => const AddTelegramScreen()),
      ShellRoute(
        builder: (context, state, child) => AppShell(location: state.matchedLocation, child: child),
        routes: [
          GoRoute(path: '/home', builder: (_, __) => const HomeScreen()),
          GoRoute(path: '/library', builder: (_, __) => const LibraryScreen()),
          GoRoute(path: '/restore', builder: (_, __) => const RestoreScreen()),
          GoRoute(path: '/settings', builder: (_, __) => const SettingsScreen()),
        ],
      ),
    ],
  );
});

class SplashScreen extends ConsumerWidget {
  const SplashScreen({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final s = ref.watch(appProvider);
    return Scaffold(
      body: Center(
        child: Padding(
          padding: const EdgeInsets.all(32),
          child: s.phase == AppPhase.error
              ? Column(mainAxisSize: MainAxisSize.min, children: [
                  const Icon(Icons.error_outline, size: 48),
                  const SizedBox(height: 12),
                  Text('TeleVault could not start\n${s.error}', textAlign: TextAlign.center),
                  const SizedBox(height: 16),
                  FilledButton(onPressed: () => ref.read(appProvider.notifier).init(), child: const Text('Try again')),
                ])
              : const CircularProgressIndicator(),
        ),
      ),
    );
  }
}
