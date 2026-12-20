import 'package:flutter/material.dart';

class TvColors {
  static const seed = Color(0xFF3B6CFF);
  static const ok = Color(0xFF22C55E);
  static const warn = Color(0xFFF59E0B);
  static const bad = Color(0xFFEF4444);
  static const bg = Color(0xFF0B1020);
  static const card = Color(0xFF141B2E);
}

ThemeData buildTheme() {
  final scheme = ColorScheme.fromSeed(seedColor: TvColors.seed, brightness: Brightness.dark)
      .copyWith(surface: TvColors.bg);
  return ThemeData(
    useMaterial3: true,
    colorScheme: scheme,
    scaffoldBackgroundColor: TvColors.bg,
    cardTheme: CardThemeData(
      color: TvColors.card,
      elevation: 0,
      margin: EdgeInsets.zero,
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(20)),
    ),
    appBarTheme: const AppBarTheme(backgroundColor: TvColors.bg, centerTitle: false, elevation: 0),
    navigationBarTheme: NavigationBarThemeData(
      backgroundColor: TvColors.card,
      indicatorColor: TvColors.seed.withValues(alpha: 0.25),
    ),
    inputDecorationTheme: InputDecorationTheme(
      filled: true,
      fillColor: TvColors.card,
      border: OutlineInputBorder(borderRadius: BorderRadius.circular(14), borderSide: BorderSide.none),
    ),
    filledButtonTheme: FilledButtonThemeData(
      style: FilledButton.styleFrom(
        minimumSize: const Size.fromHeight(52),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(14)),
      ),
    ),
  );
}
