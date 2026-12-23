import 'package:flutter/material.dart';

/// Design tokens for Kadr Studio.
/// Pure dark neutral grays preserve color perception while grading footage.
abstract final class KadrColors {
  static const Color canvas = Color(0xFF0D0D0E);
  static const Color surface = Color(0xFF1A1A1C);
  static const Color card = Color(0xFF262629);
  static const Color cardElevated = Color(0xFF303034);
  static const Color border = Color(0xFF3A3A3F);
  static const Color divider = Color(0xFF232327);

  static const Color accentYellow = Color(0xFFF5C518);
  static const Color accentCyan = Color(0xFF00D1FF);
  static const Color danger = Color(0xFFFF4D4F);
  static const Color success = Color(0xFF34C759);

  static const Color textPrimary = Color(0xFFF5F5F7);
  static const Color textSecondary = Color(0xFFA0A0A8);
  static const Color textMuted = Color(0xFF686870);

  // Track tints
  static const Color videoTrack = Color(0xFF2C3E50);
  static const Color overlayTrack = Color(0xFF3C2A5A);
  static const Color textTrack = Color(0xFF5A3B1E);
  static const Color audioTrack = Color(0xFF1D4D4F);
  static const Color voiceoverTrack = Color(0xFF4A2545);

  // HSL channel indicators
  static const List<Color> hslChannels = [
    Color(0xFFFF3B30), // Red
    Color(0xFFFF9500), // Orange
    Color(0xFFFFCC00), // Yellow
    Color(0xFF34C759), // Green
    Color(0xFF00D1FF), // Aqua
    Color(0xFF007AFF), // Blue
    Color(0xFFAF52DE), // Purple
    Color(0xFFFF2D55), // Magenta
  ];
}

abstract final class KadrSpacing {
  static const double xs = 4;
  static const double sm = 8;
  static const double md = 12;
  static const double lg = 16;
  static const double xl = 24;

  static const double radiusSm = 6;
  static const double radiusMd = 10;
  static const double radiusLg = 16;
  static const double radiusPill = 999;
}

ThemeData buildKadrDarkTheme() {
  const colorScheme = ColorScheme.dark(
    primary: KadrColors.accentYellow,
    onPrimary: KadrColors.canvas,
    secondary: KadrColors.accentCyan,
    onSecondary: KadrColors.canvas,
    surface: KadrColors.surface,
    onSurface: KadrColors.textPrimary,
    error: KadrColors.danger,
    onError: KadrColors.textPrimary,
  );

  return ThemeData(
    useMaterial3: true,
    brightness: Brightness.dark,
    colorScheme: colorScheme,
    scaffoldBackgroundColor: KadrColors.canvas,
    canvasColor: KadrColors.canvas,
    cardColor: KadrColors.card,
    dividerColor: KadrColors.divider,
    appBarTheme: const AppBarTheme(
      backgroundColor: KadrColors.canvas,
      foregroundColor: KadrColors.textPrimary,
      elevation: 0,
      centerTitle: false,
      titleTextStyle: TextStyle(
        color: KadrColors.textPrimary,
        fontSize: 17,
        fontWeight: FontWeight.w600,
        letterSpacing: -0.2,
      ),
    ),
    bottomSheetTheme: const BottomSheetThemeData(
      backgroundColor: KadrColors.surface,
      surfaceTintColor: Colors.transparent,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(18)),
      ),
    ),
    sliderTheme: SliderThemeData(
      trackHeight: 3,
      activeTrackColor: KadrColors.accentYellow,
      inactiveTrackColor: KadrColors.cardElevated,
      thumbColor: KadrColors.textPrimary,
      overlayColor: KadrColors.accentYellow.withOpacity(0.18),
      thumbShape: const RoundSliderThumbShape(enabledThumbRadius: 7),
      overlayShape: const RoundSliderOverlayShape(overlayRadius: 15),
    ),
    switchTheme: SwitchThemeData(
      thumbColor: WidgetStateProperty.resolveWith((states) {
        if (states.contains(WidgetState.selected)) {
          return KadrColors.canvas;
        }
        return KadrColors.textSecondary;
      }),
      trackColor: WidgetStateProperty.resolveWith((states) {
        if (states.contains(WidgetState.selected)) {
          return KadrColors.accentYellow;
        }
        return KadrColors.cardElevated;
      }),
    ),
    textTheme: const TextTheme(
      titleLarge: TextStyle(
        color: KadrColors.textPrimary,
        fontSize: 20,
        fontWeight: FontWeight.w700,
        letterSpacing: -0.3,
      ),
      titleMedium: TextStyle(
        color: KadrColors.textPrimary,
        fontSize: 15,
        fontWeight: FontWeight.w600,
      ),
      bodyMedium: TextStyle(
        color: KadrColors.textPrimary,
        fontSize: 13,
        fontWeight: FontWeight.w400,
      ),
      bodySmall: TextStyle(
        color: KadrColors.textSecondary,
        fontSize: 11,
        fontWeight: FontWeight.w400,
      ),
      labelSmall: TextStyle(
        color: KadrColors.textSecondary,
        fontSize: 10,
        fontWeight: FontWeight.w500,
        letterSpacing: 0.2,
      ),
    ),
    snackBarTheme: SnackBarThemeData(
      backgroundColor: KadrColors.cardElevated,
      contentTextStyle: const TextStyle(
        color: KadrColors.textPrimary,
        fontSize: 13,
      ),
      behavior: SnackBarBehavior.floating,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(KadrSpacing.radiusMd),
      ),
    ),
  );
}
