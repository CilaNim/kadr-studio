import 'package:flutter/services.dart';

/// Tactile feedback helper tuned for timeline editing and precision snapping.
class KadrHaptics {
  const KadrHaptics({this.enabled = true});

  final bool enabled;

  /// Subtle edge-triggered tick for cuts, beats, 90° angles, and canvas guides.
  Future<void> lightTick() async {
    if (!enabled) return;
    await HapticFeedback.selectionClick();
  }

  Future<void> beatSnap() async {
    if (!enabled) return;
    await HapticFeedback.selectionClick();
  }

  Future<void> longPressReorder() async {
    if (!enabled) return;
    await HapticFeedback.mediumImpact();
  }

  Future<void> trimBoundary() async {
    if (!enabled) return;
    await HapticFeedback.lightImpact();
  }

  Future<void> keyframeToggle() async {
    if (!enabled) return;
    await HapticFeedback.selectionClick();
  }

  Future<void> actionConfirm() async {
    if (!enabled) return;
    await HapticFeedback.heavyImpact();
  }

  Future<void> recordCountdown() async {
    if (!enabled) return;
    await HapticFeedback.lightImpact();
  }
}
