import 'dart:math' as math;
import 'dart:ui' show FontFeature;

import 'package:flutter/material.dart';
import 'package:flutter/physics.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/bridge.dart';
import '../../core/models.dart';
import '../../core/theme.dart';
import 'thumbnail_cache.dart';
import 'timeline_math.dart';

/// Multi-track VN-style timeline with center playhead, pinch-to-zoom,
/// FrictionSimulation scroll inertia, flicker-free LRU filmstrip cache,
/// compact overview mode (<=10 px/s), long-press reorder, and trim handles.
class TimelineWidget extends ConsumerStatefulWidget {
  const TimelineWidget({super.key});

  @override
  ConsumerState<TimelineWidget> createState() => _TimelineWidgetState();
}

class _TimelineWidgetState extends ConsumerState<TimelineWidget>
    with SingleTickerProviderStateMixin {
  final ThumbnailTileCache _thumbCache = ThumbnailTileCache();
  late final AnimationController _flingController;

  double _zoomAtScaleStart = 64.0;
  int _playheadAtScaleStart = 0;
  int _lastPlayheadUs = 0;
  bool _lastSnapState = false;
  int? _trimmingLeftUs;
  int? _trimmingRightUs;
  int? _dragReorderIndex;

  @override
  void initState() {
    super.initState();
    _flingController = AnimationController.unbounded(vsync: this)
      ..addListener(_onFlingTick);
  }

  @override
  void dispose() {
    _flingController
      ..removeListener(_onFlingTick)
      ..dispose();
    super.dispose();
  }

  void _cancelFling() {
    if (_flingController.isAnimating) {
      _flingController.stop();
    }
  }

  void _onFlingTick() {
    final snap = ref.read(currentSnapshotProvider);
    final pxPerSec = ref.read(timelinePxPerSecProvider);
    final bridge = ref.read(engineBridgeProvider);
    final maxDur = math.max(0, snap.totalDurationUs);
    final nextUs = TimelineMath.pxToUs(_flingController.value, pxPerSec).clamp(0, maxDur);
    if (nextUs == _lastPlayheadUs) return;

    _triggerHapticOnCrossings(_lastPlayheadUs, nextUs, snap);
    _lastPlayheadUs = nextUs;
    bridge.seekTo(nextUs);

    if (nextUs <= 0 || nextUs >= maxDur) {
      _cancelFling();
    }
  }

  void _triggerHapticOnCrossings(int prevUs, int nextUs, EngineSnapshot snap) {
    final haptics = ref.read(hapticsProvider);
    if (TimelineMath.crossedCutBoundary(prevUs, nextUs, snap.mainCutBoundariesUs)) {
      haptics.lightTick();
    }
  }

  void _handleScaleStart(ScaleStartDetails details) {
    _cancelFling();
    _zoomAtScaleStart = ref.read(timelinePxPerSecProvider);
    _playheadAtScaleStart = ref.read(currentSnapshotProvider).playheadUs;
    _lastPlayheadUs = _playheadAtScaleStart;
  }

  void _handleScaleUpdate(ScaleUpdateDetails details) {
    final bridge = ref.read(engineBridgeProvider);
    final snap = ref.read(currentSnapshotProvider);
    final haptics = ref.read(hapticsProvider);

    if (details.pointerCount >= 2 && (details.horizontalScale - 1.0).abs() > 0.01) {
      final nextZoom = TimelineMath.clampZoom(_zoomAtScaleStart * details.horizontalScale);
      ref.read(timelinePxPerSecProvider.notifier).state = nextZoom;
      return;
    }

    final pxPerSec = ref.read(timelinePxPerSecProvider);
    final deltaUs = TimelineMath.pxToUs(-details.focalPointDelta.dx, pxPerSec);
    final raw = (_playheadAtScaleStart + deltaUs).clamp(0, math.max(0, snap.totalDurationUs));
    _playheadAtScaleStart = raw;

    final snapped = TimelineMath.snapTime(
      candidateUs: raw,
      beatMarkersUs: snap.allBeatMarkersUs,
      beatSnapEnabled: snap.beatSnapEnabled,
      pxPerSec: pxPerSec,
    );
    if (snapped.snapped && !_lastSnapState) {
      haptics.lightTick();
    } else {
      _triggerHapticOnCrossings(_lastPlayheadUs, snapped.timeUs, snap);
    }
    _lastSnapState = snapped.snapped;
    _lastPlayheadUs = snapped.timeUs;
    bridge.seekTo(snapped.timeUs);
  }

  void _handleScaleEnd(ScaleEndDetails details) {
    final vx = details.velocity.pixelsPerSecond.dx;
    if (vx.abs() < 80) return;

    final snap = ref.read(currentSnapshotProvider);
    final pxPerSec = ref.read(timelinePxPerSecProvider);
    final startPx = TimelineMath.usToPx(snap.playheadUs, pxPerSec);
    // Negative drag moves timeline forward in time.
    final simulation = FrictionSimulation(0.08, startPx, -vx);
    _flingController.animateWith(simulation);
  }

  void _handleTrimDelta(TimelineClip clip, bool isLeft, double dxPx) {
    final pxPerSec = ref.read(timelinePxPerSecProvider);
    final bridge = ref.read(engineBridgeProvider);
    final haptics = ref.read(hapticsProvider);
    final deltaUs = TimelineMath.pxToUs(dxPx, pxPerSec);

    if (isLeft) {
      final nextIn = math.max(0, math.min(clip.sourceOutUs - 100000, clip.sourceInUs + deltaUs));
      if (nextIn == 0 && clip.sourceInUs != 0) haptics.trimBoundary();
      setState(() => _trimmingLeftUs = nextIn);
      bridge.trimClip(clip.id, newSourceInUs: nextIn);
    } else {
      final nextOut = math.max(clip.sourceInUs + 100000, clip.sourceOutUs + deltaUs);
      setState(() => _trimmingRightUs = nextOut);
      bridge.trimClip(clip.id, newSourceOutUs: nextOut);
    }
  }

  @override
  Widget build(BuildContext context) {
    final snap = ref.watch(currentSnapshotProvider);
    final strings = ref.watch(stringsProvider);
    final pxPerSec = ref.watch(timelinePxPerSecProvider);
    final reorderMode = ref.watch(reorderModeProvider);
    final bridge = ref.read(engineBridgeProvider);
    final haptics = ref.read(hapticsProvider);
    final compactOverview = TimelineMath.isCompactOverview(pxPerSec);

    return Container(
      decoration: const BoxDecoration(
        color: KadrColors.canvas,
        border: Border(top: BorderSide(color: KadrColors.divider)),
      ),
      child: Column(
        children: [
          if (reorderMode)
            Container(
              height: 28,
              color: KadrColors.card,
              padding: const EdgeInsets.symmetric(horizontal: 12),
              child: Row(
                children: [
                  const Icon(Icons.drag_indicator, size: 15, color: KadrColors.accentYellow),
                  const SizedBox(width: 6),
                  Expanded(
                    child: Text(
                      strings.reorderMode,
                      style: const TextStyle(color: KadrColors.accentYellow, fontSize: 11, fontWeight: FontWeight.w600),
                    ),
                  ),
                  TextButton(
                    style: TextButton.styleFrom(
                      padding: const EdgeInsets.symmetric(horizontal: 8),
                      minimumSize: Size.zero,
                    ),
                    onPressed: () => ref.read(reorderModeProvider.notifier).state = false,
                    child: Text(strings.confirm, style: const TextStyle(fontSize: 11)),
                  ),
                ],
              ),
            ),
          if (reorderMode)
            Expanded(
              child: _ReorderStrip(
                clips: snap.mainClips,
                draggedIndex: _dragReorderIndex,
                onReorder: (from, to) {
                  haptics.longPressReorder();
                  bridge.reorderMainClip(from, to);
                },
                onDragStart: (i) => setState(() => _dragReorderIndex = i),
                onDragEnd: () => setState(() => _dragReorderIndex = null),
              ),
            )
          else
            Expanded(
              child: LayoutBuilder(
                builder: (context, constraints) {
                  final centerX = constraints.maxWidth / 2;
                  return Listener(
                    onPointerDown: (_) => _cancelFling(),
                    child: GestureDetector(
                      behavior: HitTestBehavior.opaque,
                      onScaleStart: _handleScaleStart,
                      onScaleUpdate: _handleScaleUpdate,
                      onScaleEnd: _handleScaleEnd,
                      onLongPress: () {
                        haptics.longPressReorder();
                        ref.read(reorderModeProvider.notifier).state = true;
                      },
                      onTap: () => bridge.selectClip(null),
                      child: Stack(
                        children: [
                          Positioned.fill(
                            child: CustomPaint(
                              painter: _TimelinePainter(
                                snapshot: snap,
                                pxPerSec: pxPerSec,
                                centerX: centerX,
                                thumbCache: _thumbCache,
                                nowMs: DateTime.now().millisecondsSinceEpoch,
                              ),
                            ),
                          ),
                          ..._buildClipWidgets(snap, pxPerSec, centerX, bridge, compactOverview),
                          if (_trimmingLeftUs != null || _trimmingRightUs != null)
                            Positioned(
                              top: 4,
                              left: centerX - 38,
                              child: Container(
                                padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 2),
                                decoration: BoxDecoration(
                                  color: KadrColors.accentYellow,
                                  borderRadius: BorderRadius.circular(KadrSpacing.radiusSm),
                                ),
                                child: Text(
                                  TimelineMath.formatTimecode(
                                    _trimmingLeftUs ?? _trimmingRightUs ?? 0,
                                    snap.fps,
                                  ),
                                  style: const TextStyle(
                                    color: KadrColors.canvas,
                                    fontSize: 10,
                                    fontWeight: FontWeight.w700,
                                    fontFeatures: [FontFeature.tabularFigures()],
                                  ),
                                ),
                              ),
                            ),
                          Positioned(
                            top: 0,
                            bottom: 0,
                            left: centerX - 1,
                            child: IgnorePointer(
                              child: Container(width: 2, color: KadrColors.textPrimary),
                            ),
                          ),
                          Positioned(
                            top: 0,
                            left: centerX - 6,
                            child: IgnorePointer(
                              child: Container(
                                width: 12,
                                height: 6,
                                decoration: const BoxDecoration(
                                  color: KadrColors.textPrimary,
                                  borderRadius: BorderRadius.vertical(bottom: Radius.circular(3)),
                                ),
                              ),
                            ),
                          ),
                          Positioned(
                            bottom: 4,
                            right: 8,
                            child: Container(
                              padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
                              decoration: BoxDecoration(
                                color: KadrColors.surface.withOpacity(0.88),
                                borderRadius: BorderRadius.circular(4),
                              ),
                              child: Text(
                                '${TimelineMath.formatTimecode(snap.playheadUs, snap.fps)} / ${TimelineMath.formatTimecode(snap.totalDurationUs, snap.fps)}',
                                style: const TextStyle(
                                  color: KadrColors.textSecondary,
                                  fontSize: 10,
                                  fontFeatures: [FontFeature.tabularFigures()],
                                ),
                              ),
                            ),
                          ),
                        ],
                      ),
                    ),
                  );
                },
              ),
            ),
        ],
      ),
    );
  }

  List<Widget> _buildClipWidgets(
    EngineSnapshot snap,
    double pxPerSec,
    double centerX,
    KadrEngineBridge bridge,
    bool compactOverview,
  ) {
    final widgets = <Widget>[];
    final playheadX = TimelineMath.usToPx(snap.playheadUs, pxPerSec);
    final nowMs = DateTime.now().millisecondsSinceEpoch;

    double trackTop(TrackKind kind) => switch (kind) {
          TrackKind.overlay || TrackKind.text => 26,
          TrackKind.main => 60,
          TrackKind.audio || TrackKind.voiceover => 112,
        };

    double trackHeight(TrackKind kind) => switch (kind) {
          TrackKind.overlay || TrackKind.text => 28,
          TrackKind.main => 46,
          TrackKind.audio || TrackKind.voiceover => 36,
        };

    for (final clip in snap.clips) {
      final left = centerX + TimelineMath.usToPx(clip.timelineStartUs, pxPerSec) - playheadX;
      final width = math.max(compactOverview ? 26.0 : 18.0, TimelineMath.usToPx(clip.outputDurationUs, pxPerSec));
      final top = trackTop(clip.trackKind);
      final height = trackHeight(clip.trackKind);
      final isSelected = clip.id == snap.selectedClipId;

      final color = switch (clip.trackKind) {
        TrackKind.main => KadrColors.videoTrack,
        TrackKind.overlay => KadrColors.overlayTrack,
        TrackKind.text => KadrColors.textTrack,
        TrackKind.audio => KadrColors.audioTrack,
        TrackKind.voiceover => KadrColors.voiceoverTrack,
      };

      // Ensure cached filmstrip tiles (compact mode caches first + last only).
      if (clip.trackKind == TrackKind.main) {
        _thumbCache.ensureFilmstripTile(clip.id, clip.sourceInUs, nowMs);
        _thumbCache.ensureFilmstripTile(clip.id, clip.sourceOutUs, nowMs);
      }

      widgets.add(
        Positioned(
          left: left,
          top: top,
          width: width,
          height: height,
          child: GestureDetector(
            onTap: () => bridge.selectClip(clip.id),
            onLongPress: clip.trackKind == TrackKind.main
                ? () {
                    ref.read(hapticsProvider).longPressReorder();
                    ref.read(reorderModeProvider.notifier).state = true;
                  }
                : null,
            child: Stack(
              clipBehavior: Clip.none,
              children: [
                Container(
                  clipBehavior: Clip.antiAlias,
                  decoration: BoxDecoration(
                    color: color.withOpacity(clip.trackKind == TrackKind.audio ? 0.55 : 0.92),
                    borderRadius: BorderRadius.circular(compactOverview ? 9 : 5),
                    border: Border.all(
                      color: isSelected ? KadrColors.accentYellow : KadrColors.border,
                      width: isSelected ? 2 : 0.8,
                    ),
                  ),
                  child: Stack(
                    fit: StackFit.expand,
                    children: [
                      if (clip.trackKind == TrackKind.main)
                        CustomPaint(
                          painter: _FilmstripPainter(
                            clip: clip,
                            cache: _thumbCache,
                            compactOverview: compactOverview,
                            nowMs: nowMs,
                          ),
                        ),
                      Padding(
                        padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 3),
                        child: Stack(
                          children: [
                            Align(
                              alignment: Alignment.topLeft,
                              child: Text(
                                clip.label,
                                overflow: TextOverflow.ellipsis,
                                style: const TextStyle(
                                  color: KadrColors.textPrimary,
                                  fontSize: 10,
                                  fontWeight: FontWeight.w600,
                                  shadows: [Shadow(color: Colors.black54, blurRadius: 2)],
                                ),
                              ),
                            ),
                            if (!compactOverview &&
                                (clip.frozen || clip.reversed || clip.autoCutout || clip.speed.rate != 1.0 || clip.speed.isCurve))
                              Align(
                                alignment: Alignment.bottomLeft,
                                child: Row(
                                  mainAxisSize: MainAxisSize.min,
                                  children: [
                                    if (clip.speed.isCurve || (clip.speed.rate - 1.0).abs() > 0.01)
                                      _MiniBadge(
                                        text: clip.speed.isCurve
                                            ? 'Curve'
                                            : '${clip.speed.rate.toStringAsFixed(2)}x',
                                      ),
                                    if (clip.reversed) const _MiniBadge(text: 'Rev'),
                                    if (clip.frozen) const _MiniBadge(text: 'Freeze'),
                                    if (clip.autoCutout) const _MiniBadge(text: 'AI'),
                                  ],
                                ),
                              ),
                            for (final kfUs in clip.keyframesUs)
                              Positioned(
                                left: ((kfUs / math.max(1, clip.outputDurationUs)) * (width - 16))
                                    .clamp(0.0, math.max(0.0, width - 16)),
                                bottom: 1,
                                child: Transform.rotate(
                                  angle: math.pi / 4,
                                  child: Container(width: 5, height: 5, color: KadrColors.accentCyan),
                                ),
                              ),
                          ],
                        ),
                      ),
                    ],
                  ),
                ),
                if (isSelected) ...[
                  Positioned(
                    left: -6,
                    top: 0,
                    bottom: 0,
                    width: 14,
                    child: GestureDetector(
                      onHorizontalDragUpdate: (d) => _handleTrimDelta(clip, true, d.delta.dx),
                      onHorizontalDragEnd: (_) => setState(() => _trimmingLeftUs = null),
                      child: Container(
                        decoration: const BoxDecoration(
                          color: KadrColors.accentYellow,
                          borderRadius: BorderRadius.horizontal(left: Radius.circular(5)),
                        ),
                        child: const Center(
                          child: SizedBox(width: 2, height: 16, child: ColoredBox(color: KadrColors.canvas)),
                        ),
                      ),
                    ),
                  ),
                  Positioned(
                    right: -6,
                    top: 0,
                    bottom: 0,
                    width: 14,
                    child: GestureDetector(
                      onHorizontalDragUpdate: (d) => _handleTrimDelta(clip, false, d.delta.dx),
                      onHorizontalDragEnd: (_) => setState(() => _trimmingRightUs = null),
                      child: Container(
                        decoration: const BoxDecoration(
                          color: KadrColors.accentYellow,
                          borderRadius: BorderRadius.horizontal(right: Radius.circular(5)),
                        ),
                        child: const Center(
                          child: SizedBox(width: 2, height: 16, child: ColoredBox(color: KadrColors.canvas)),
                        ),
                      ),
                    ),
                  ),
                ],
              ],
            ),
          ),
        ),
      );
    }
    return widgets;
  }
}

class _FilmstripPainter extends CustomPainter {
  const _FilmstripPainter({
    required this.clip,
    required this.cache,
    required this.compactOverview,
    required this.nowMs,
  });

  final TimelineClip clip;
  final ThumbnailTileCache cache;
  final bool compactOverview;
  final int nowMs;

  @override
  void paint(Canvas canvas, Size size) {
    if (size.width <= 0 || size.height <= 0) return;

    if (compactOverview) {
      // Max zoom-out pill bar: draw only first & last thumbnail edges.
      final first = cache.getOrNearest(clip.id, clip.sourceInUs).tile;
      final last = cache.getOrNearest(clip.id, clip.sourceOutUs).tile;
      final thumbW = math.min(18.0, size.width / 2);
      if (first != null) {
        canvas.drawRect(
          Rect.fromLTWH(0, 0, thumbW, size.height),
          Paint()..color = first.accentColor.withOpacity(0.95),
        );
      }
      if (last != null) {
        canvas.drawRect(
          Rect.fromLTWH(size.width - thumbW, 0, thumbW, size.height),
          Paint()..color = last.accentColor.withOpacity(0.95),
        );
      }
      return;
    }

    const tileW = 42.0;
    final count = math.max(1, (size.width / tileW).ceil());
    final dividerPaint = Paint()
      ..color = KadrColors.canvas.withOpacity(0.32)
      ..strokeWidth = 0.8;

    for (int i = 0; i < count; i++) {
      final frac = count == 1 ? 0.0 : i / (count - 1);
      final targetUs = clip.sourceInUs + (clip.sourceDurationUs * frac).round();
      final bucketUs = (targetUs ~/ 250000) * 250000;
      cache.ensureFilmstripTile(clip.id, bucketUs, nowMs);
      final lookup = cache.getOrNearest(clip.id, bucketUs);
      final tile = lookup.tile;
      if (tile == null) continue;

      final alpha = lookup.isFallback ? 0.8 : tile.crossfadeAlpha(nowMs).clamp(0.65, 1.0);
      final left = i * tileW;
      canvas.drawRect(
        Rect.fromLTWH(left, 0, tileW, size.height),
        Paint()..color = tile.accentColor.withOpacity(alpha),
      );
      if (i > 0) {
        canvas.drawLine(Offset(left, 0), Offset(left, size.height), dividerPaint);
      }
    }
  }

  @override
  bool shouldRepaint(covariant _FilmstripPainter oldDelegate) =>
      oldDelegate.clip.id != clip.id ||
      oldDelegate.compactOverview != compactOverview ||
      oldDelegate.clip.sourceDurationUs != clip.sourceDurationUs;
}

class _MiniBadge extends StatelessWidget {
  const _MiniBadge({required this.text});
  final String text;

  @override
  Widget build(BuildContext context) {
    return Container(
      margin: const EdgeInsets.only(right: 4),
      padding: const EdgeInsets.symmetric(horizontal: 4, vertical: 1),
      decoration: BoxDecoration(
        color: KadrColors.canvas.withOpacity(0.65),
        borderRadius: BorderRadius.circular(3),
      ),
      child: Text(
        text,
        style: const TextStyle(color: KadrColors.accentCyan, fontSize: 8.5, fontWeight: FontWeight.w600),
      ),
    );
  }
}

class _TimelinePainter extends CustomPainter {
  const _TimelinePainter({
    required this.snapshot,
    required this.pxPerSec,
    required this.centerX,
    required this.thumbCache,
    required this.nowMs,
  });

  final EngineSnapshot snapshot;
  final double pxPerSec;
  final double centerX;
  final ThumbnailTileCache thumbCache;
  final int nowMs;

  @override
  void paint(Canvas canvas, Size size) {
    final playheadX = TimelineMath.usToPx(snapshot.playheadUs, pxPerSec);
    final majorSec = TimelineMath.rulerMajorTickSeconds(pxPerSec);
    final tickPaint = Paint()
      ..color = KadrColors.textMuted
      ..strokeWidth = 1;
    final subTickPaint = Paint()
      ..color = KadrColors.divider
      ..strokeWidth = 1;

    final startSec = math.max(
      0.0,
      ((playheadX - centerX) / pxPerSec / majorSec).floor() * majorSec,
    );
    final endSec = ((playheadX + centerX) / pxPerSec) + majorSec;

    for (double s = startSec; s <= endSec; s += majorSec) {
      final x = centerX + s * pxPerSec - playheadX;
      if (x >= -20 && x <= size.width + 20) {
        canvas.drawLine(Offset(x, 12), Offset(x, 22), tickPaint);
        final tp = TextPainter(
          text: TextSpan(
            text: TimelineMath.formatDurationShort((s * 1000000).round()),
            style: const TextStyle(color: KadrColors.textSecondary, fontSize: 9.5),
          ),
          textDirection: TextDirection.ltr,
        )..layout();
        tp.paint(canvas, Offset(x + 3, 2));
      }
      final halfX = centerX + (s + majorSec / 2) * pxPerSec - playheadX;
      if (halfX >= 0 && halfX <= size.width) {
        canvas.drawLine(Offset(halfX, 17), Offset(halfX, 22), subTickPaint);
      }
    }

    final lanePaint = Paint()..color = KadrColors.surface.withOpacity(0.5);
    canvas.drawRect(Rect.fromLTWH(0, 60, size.width, 46), lanePaint);
    canvas.drawRect(Rect.fromLTWH(0, 112, size.width, 36), lanePaint);

    final mip = TimelineMath.selectMipLevel(pxPerSec);
    final stepStride = switch (mip) {
      MipLevel.detail1px => 1,
      MipLevel.medium4px => 2,
      MipLevel.overview16px => 4,
    };
    final wavePaint = Paint()
      ..color = KadrColors.accentCyan.withOpacity(0.75)
      ..strokeWidth = mip == MipLevel.detail1px ? 1.4 : 2.0
      ..strokeCap = StrokeCap.round;

    final beatPaint = Paint()
      ..color = KadrColors.accentYellow
      ..strokeWidth = 1.6;

    for (final clip in snapshot.audioClips) {
      final clipLeft = centerX + TimelineMath.usToPx(clip.timelineStartUs, pxPerSec) - playheadX;
      final clipWidth = TimelineMath.usToPx(clip.outputDurationUs, pxPerSec);
      if (clipLeft + clipWidth < 0 || clipLeft > size.width) continue;

      final peaks = clip.waveformPeaks;
      if (peaks.isNotEmpty) {
        const centerY = 130.0;
        for (int i = 0; i < peaks.length; i += stepStride) {
          final fx = clipLeft + (i / peaks.length) * clipWidth;
          if (fx < 0 || fx > size.width) continue;
          final amp = (peaks[i] * clip.audio.volume.clamp(0.0, 2.0) * 14.0).clamp(1.5, 16.0);
          canvas.drawLine(Offset(fx, centerY - amp), Offset(fx, centerY + amp), wavePaint);
        }
      }

      for (final beatUs in clip.audio.beatMarkersUs) {
        final bx = centerX + TimelineMath.usToPx(clip.timelineStartUs + beatUs, pxPerSec) - playheadX;
        if (bx < 0 || bx > size.width) continue;
        canvas.drawLine(Offset(bx, 112), Offset(bx, 148), beatPaint);
        canvas.drawCircle(Offset(bx, 112), 2.8, beatPaint);
      }
    }
  }

  @override
  bool shouldRepaint(covariant _TimelinePainter oldDelegate) {
    return oldDelegate.snapshot != snapshot ||
        oldDelegate.pxPerSec != pxPerSec ||
        oldDelegate.centerX != centerX;
  }
}

class _ReorderStrip extends StatelessWidget {
  const _ReorderStrip({
    required this.clips,
    required this.draggedIndex,
    required this.onReorder,
    required this.onDragStart,
    required this.onDragEnd,
  });

  final List<TimelineClip> clips;
  final int? draggedIndex;
  final void Function(int from, int to) onReorder;
  final ValueChanged<int> onDragStart;
  final VoidCallback onDragEnd;

  @override
  Widget build(BuildContext context) {
    return Center(
      child: ReorderableListView.builder(
        scrollDirection: Axis.horizontal,
        padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 18),
        itemCount: clips.length,
        onReorderStart: onDragStart,
        onReorderEnd: (_) => onDragEnd(),
        onReorder: (oldIndex, newIndex) {
          final target = newIndex > oldIndex ? newIndex - 1 : newIndex;
          onReorder(oldIndex, target);
        },
        itemBuilder: (context, index) {
          final clip = clips[index];
          final active = draggedIndex == index;
          return Container(
            key: ValueKey(clip.id),
            width: 72,
            height: 72,
            margin: const EdgeInsets.symmetric(horizontal: 5),
            decoration: BoxDecoration(
              color: KadrColors.videoTrack,
              borderRadius: BorderRadius.circular(10),
              border: Border.all(
                color: active ? KadrColors.accentYellow : KadrColors.border,
                width: active ? 2.5 : 1,
              ),
            ),
            child: Column(
              mainAxisAlignment: MainAxisAlignment.center,
              children: [
                const Icon(Icons.movie_outlined, color: KadrColors.textPrimary, size: 22),
                const SizedBox(height: 4),
                Text(
                  clip.label,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: const TextStyle(color: KadrColors.textPrimary, fontSize: 10),
                ),
                Text(
                  TimelineMath.formatDurationShort(clip.outputDurationUs),
                  style: const TextStyle(color: KadrColors.textSecondary, fontSize: 9),
                ),
              ],
            ),
          );
        },
      ),
    );
  }
}
