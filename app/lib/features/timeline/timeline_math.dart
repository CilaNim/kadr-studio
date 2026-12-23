import 'dart:math' as math;

import '../../core/models.dart';

/// Pure timeline coordinate, zoom, snapping, rotation, and timecode math.
abstract final class TimelineMath {
  /// ~10 minutes fits across a ~400 px phone screen.
  static const double minPxPerSec = 0.65;

  /// Frame-accurate zoom (~18 px per frame at 30 fps).
  static const double maxPxPerSec = 540.0;

  /// Full overview compact pill mode threshold (shows title + first/last frame only).
  static const double compactOverviewPxPerSec = 10.0;

  static bool isCompactOverview(double pxPerSec) =>
      pxPerSec <= compactOverviewPxPerSec;

  static double clampZoom(double pxPerSec) =>
      pxPerSec.clamp(minPxPerSec, maxPxPerSec);

  static double usToPx(int timeUs, double pxPerSec) =>
      (timeUs / 1000000.0) * pxPerSec;

  static int pxToUs(double px, double pxPerSec) {
    if (pxPerSec <= 0) return 0;
    return ((px / pxPerSec) * 1000000.0).round();
  }

  /// Format exact timecode as `MM:SS.ff` (e.g. `00:00.12`).
  static String formatTimecode(int timeUs, int fps) {
    final safeUs = math.max(0, timeUs);
    final safeFps = math.max(1, fps);
    final totalFrames = ((safeUs / 1000000.0) * safeFps).floor();
    final frames = totalFrames % safeFps;
    final totalSeconds = totalFrames ~/ safeFps;
    final seconds = totalSeconds % 60;
    final minutes = totalSeconds ~/ 60;
    final mm = minutes.toString().padLeft(2, '0');
    final ss = seconds.toString().padLeft(2, '0');
    final ff = frames.toString().padLeft(2, '0');
    return '$mm:$ss.$ff';
  }

  static String formatDurationShort(int timeUs) {
    final totalSec = math.max(0, (timeUs / 1000000.0).round());
    final m = totalSec ~/ 60;
    final s = (totalSec % 60).toString().padLeft(2, '0');
    return '$m:$s';
  }

  static MipLevel selectMipLevel(double pxPerSec) {
    if (pxPerSec >= 120) return MipLevel.detail1px;
    if (pxPerSec >= 24) return MipLevel.medium4px;
    return MipLevel.overview16px;
  }

  /// Snap a candidate timestamp to nearby beat markers.
  static ({int timeUs, bool snapped}) snapTime({
    required int candidateUs,
    required List<int> beatMarkersUs,
    required bool beatSnapEnabled,
    required double pxPerSec,
    double snapRadiusPx = 10.0,
  }) {
    if (!beatSnapEnabled || beatMarkersUs.isEmpty) {
      return (timeUs: candidateUs, snapped: false);
    }
    final thresholdUs = pxToUs(snapRadiusPx, pxPerSec);
    int best = candidateUs;
    int bestDist = thresholdUs + 1;
    for (final marker in beatMarkersUs) {
      final dist = (marker - candidateUs).abs();
      if (dist <= thresholdUs && dist < bestDist) {
        best = marker;
        bestDist = dist;
      }
    }
    return (timeUs: best, snapped: bestDist <= thresholdUs);
  }

  /// Returns true when scrubbing moves the playhead across any clip cut/splice boundary.
  static bool crossedCutBoundary(int prevUs, int nextUs, List<int> cutsUs) {
    if (prevUs == nextUs) return false;
    final lo = math.min(prevUs, nextUs);
    final hi = math.max(prevUs, nextUs);
    for (final cut in cutsUs) {
      if (cut > lo && cut <= hi) return true;
    }
    return false;
  }

  /// Snap rotation magnetically to 0° / 90° / 180° / 270° within [thresholdDeg].
  static ({double deg, bool snapped, int targetAngle}) snapRotation90(
    double rawDeg, {
    double thresholdDeg = 3.0,
  }) {
    double normalized = rawDeg % 360.0;
    if (normalized < 0) normalized += 360.0;
    for (final anchor in const [0, 90, 180, 270, 360]) {
      final diff = (normalized - anchor).abs();
      if (diff <= thresholdDeg) {
        final target = anchor == 360 ? 0 : anchor;
        return (deg: target.toDouble(), snapped: true, targetAngle: target);
      }
    }
    return (deg: normalized, snapped: false, targetAngle: normalized.round());
  }

  static double rulerMajorTickSeconds(double pxPerSec) {
    if (pxPerSec >= 240) return 0.5;
    if (pxPerSec >= 100) return 1.0;
    if (pxPerSec >= 40) return 2.0;
    if (pxPerSec >= 18) return 5.0;
    if (pxPerSec >= 6) return 15.0;
    if (pxPerSec >= 2) return 60.0;
    return 120.0;
  }
}
