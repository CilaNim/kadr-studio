import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/bridge.dart';
import '../../core/models.dart';
import '../../core/theme.dart';
import '../timeline/timeline_math.dart';

/// Regular speed (0.1x–8.0x, step 0.05x, Keep Pitch) + interactive Bezier Speed Curve canvas.
class SpeedPanel extends ConsumerStatefulWidget {
  const SpeedPanel({super.key});

  @override
  ConsumerState<SpeedPanel> createState() => _SpeedPanelState();
}

class _SpeedPanelState extends ConsumerState<SpeedPanel> {
  int? _draggingPointIdx;
  KadrEngineBridge? _bridge;

  @override
  void initState() {
    super.initState();
    Future.microtask(() {
      if (mounted) {
        _bridge = ref.read(engineBridgeProvider);
        _bridge?.beginEditSession();
      }
    });
  }

  @override
  void dispose() {
    _bridge?.commitEditSession();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final snap = ref.watch(currentSnapshotProvider);
    final strings = ref.watch(stringsProvider);
    final bridge = ref.read(engineBridgeProvider);
    final clip = snap.selectedClip;
    if (clip == null) return const SizedBox.shrink();

    final speed = clip.speed;

    return Container(
      height: 258,
      decoration: const BoxDecoration(
        color: KadrColors.surface,
        border: Border(top: BorderSide(color: KadrColors.divider)),
      ),
      child: Column(
        children: [
          // Header
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
            child: Row(
              children: [
                _ModeChip(
                  label: strings.regular,
                  selected: !speed.isCurve,
                  onTap: () => bridge.setSpeed(clip.id, speed.copyWith(isCurve: false)),
                ),
                const SizedBox(width: 6),
                _ModeChip(
                  label: strings.curve,
                  selected: speed.isCurve,
                  onTap: () => bridge.setSpeed(clip.id, speed.copyWith(isCurve: true)),
                ),
                const Spacer(),
                Text(
                  TimelineMath.formatDurationShort(clip.outputDurationUs),
                  style: const TextStyle(color: KadrColors.accentCyan, fontSize: 11, fontWeight: FontWeight.w600),
                ),
                const SizedBox(width: 8),
                IconButton(
                  tooltip: strings.cancel,
                  padding: EdgeInsets.zero,
                  constraints: const BoxConstraints(),
                  icon: const Icon(Icons.close_rounded, color: KadrColors.textSecondary, size: 20),
                  onPressed: () {
                    bridge.cancelEditSession();
                    ref.read(activePanelProvider.notifier).state = EditorPanel.none;
                  },
                ),
                const SizedBox(width: 6),
                IconButton(
                  tooltip: strings.confirm,
                  padding: EdgeInsets.zero,
                  constraints: const BoxConstraints(),
                  icon: const Icon(Icons.check_rounded, color: KadrColors.accentYellow, size: 22),
                  onPressed: () {
                    bridge.commitEditSession();
                    ref.read(activePanelProvider.notifier).state = EditorPanel.none;
                  },
                ),
              ],
            ),
          ),
          Expanded(
            child: speed.isCurve
                ? _buildCurveEditor(clip, speed, strings, bridge)
                : _buildRegularEditor(clip, speed, strings, bridge),
          ),
        ],
      ),
    );
  }

  Widget _buildRegularEditor(
    TimelineClip clip,
    SpeedConfig speed,
    dynamic strings,
    KadrEngineBridge bridge,
  ) {
    final stepped = ((speed.rate / 0.05).round() * 0.05).clamp(0.1, 8.0);
    return SingleChildScrollView(
      padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
      child: Column(
        mainAxisAlignment: MainAxisAlignment.center,
        mainAxisSize: MainAxisSize.min,
        children: [
          Text(
            '${stepped.toStringAsFixed(2)}x',
            style: const TextStyle(
              color: KadrColors.accentYellow,
              fontSize: 28,
              fontWeight: FontWeight.w700,
              fontFeatures: [FontFeature.tabularFigures()],
            ),
          ),
          const SizedBox(height: 10),
          Row(
            children: [
              IconButton(
                onPressed: () => bridge.setSpeed(
                  clip.id,
                  speed.copyWith(rate: (stepped - 0.05).clamp(0.1, 8.0)),
                ),
                icon: const Icon(Icons.remove_circle_outline, color: KadrColors.textSecondary),
              ),
              Expanded(
                child: Slider(
                  min: 0.1,
                  max: 8.0,
                  divisions: 158,
                  value: stepped,
                  onChanged: (v) {
                    final rounded = ((v / 0.05).round() * 0.05).clamp(0.1, 8.0);
                    bridge.setSpeed(clip.id, speed.copyWith(rate: rounded));
                  },
                ),
              ),
              IconButton(
                onPressed: () => bridge.setSpeed(
                  clip.id,
                  speed.copyWith(rate: (stepped + 0.05).clamp(0.1, 8.0)),
                ),
                icon: const Icon(Icons.add_circle_outline, color: KadrColors.textSecondary),
              ),
            ],
          ),
          const SizedBox(height: 4),
          Row(
            mainAxisAlignment: MainAxisAlignment.spaceBetween,
            children: [
              for (final preset in const [0.25, 0.5, 1.0, 2.0, 4.0, 8.0])
                InkWell(
                  onTap: () => bridge.setSpeed(clip.id, speed.copyWith(rate: preset)),
                  borderRadius: BorderRadius.circular(6),
                  child: Container(
                    padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 5),
                    decoration: BoxDecoration(
                      color: (stepped - preset).abs() < 0.01 ? KadrColors.accentYellow : KadrColors.card,
                      borderRadius: BorderRadius.circular(6),
                    ),
                    child: Text(
                      '${preset}x',
                      style: TextStyle(
                        color: (stepped - preset).abs() < 0.01
                            ? KadrColors.canvas
                            : KadrColors.textPrimary,
                        fontSize: 11,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                  ),
                ),
            ],
          ),
          const SizedBox(height: 10),
          Row(
            children: [
              Expanded(
                child: Text(
                  strings.keepPitch as String,
                  style: const TextStyle(color: KadrColors.textPrimary, fontSize: 13),
                ),
              ),
              Switch(
                value: speed.keepPitch,
                onChanged: (v) => bridge.setSpeed(clip.id, speed.copyWith(keepPitch: v)),
              ),
            ],
          ),
        ],
      ),
    );
  }

  Widget _buildCurveEditor(
    TimelineClip clip,
    SpeedConfig speed,
    dynamic strings,
    KadrEngineBridge bridge,
  ) {
    return Padding(
      padding: const EdgeInsets.fromLTRB(12, 0, 12, 8),
      child: Column(
        children: [
          // 6 Presets
          SizedBox(
            height: 28,
            child: ListView.separated(
              scrollDirection: Axis.horizontal,
              itemCount: SpeedPreset.values.length,
              separatorBuilder: (_, __) => const SizedBox(width: 6),
              itemBuilder: (context, index) {
                final preset = SpeedPreset.values[index];
                final active = speed.preset == preset;
                return GestureDetector(
                  onTap: () => bridge.setSpeed(
                    clip.id,
                    speed.copyWith(
                      isCurve: true,
                      preset: preset,
                      curvePoints: SpeedConfig.presetPoints(preset),
                    ),
                  ),
                  child: Container(
                    padding: const EdgeInsets.symmetric(horizontal: 10),
                    alignment: Alignment.center,
                    decoration: BoxDecoration(
                      color: active ? KadrColors.accentYellow : KadrColors.card,
                      borderRadius: BorderRadius.circular(KadrSpacing.radiusPill),
                    ),
                    child: Text(
                      strings.speedPresetLabel(preset) as String,
                      style: TextStyle(
                        color: active ? KadrColors.canvas : KadrColors.textPrimary,
                        fontSize: 11,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                  ),
                );
              },
            ),
          ),
          const SizedBox(height: 8),
          Expanded(
            child: LayoutBuilder(
              builder: (context, constraints) {
                final size = Size(constraints.maxWidth, constraints.maxHeight);
                return GestureDetector(
                  onTapUp: (d) => _addCurvePoint(clip, speed, d.localPosition, size, bridge),
                  onDoubleTapDown: (d) => _removeNearestPoint(clip, speed, d.localPosition, size, bridge),
                  onPanStart: (d) => _startDragPoint(speed, d.localPosition, size),
                  onPanUpdate: (d) => _dragPoint(clip, speed, d.localPosition, size, bridge),
                  onPanEnd: (_) => _draggingPointIdx = null,
                  child: ClipRRect(
                    borderRadius: BorderRadius.circular(8),
                    child: CustomPaint(
                      size: size,
                      painter: _SpeedCurvePainter(
                        points: speed.curvePoints,
                        activeIndex: _draggingPointIdx,
                      ),
                    ),
                  ),
                );
              },
            ),
          ),
          const SizedBox(height: 4),
          Text(
            strings.curveHint as String,
            style: const TextStyle(color: KadrColors.textMuted, fontSize: 10),
          ),
        ],
      ),
    );
  }

  static double _yToSpeed(double ny) => (8.0 * math.pow(0.1 / 8.0, ny.clamp(0.0, 1.0))).clamp(0.1, 8.0);
  static double _speedToY(double rate) {
    final safe = rate.clamp(0.1, 8.0);
    return (math.log(safe / 8.0) / math.log(0.1 / 8.0)).clamp(0.0, 1.0);
  }

  void _addCurvePoint(
    TimelineClip clip,
    SpeedConfig speed,
    Offset pos,
    Size size,
    KadrEngineBridge bridge,
  ) {
    if (speed.curvePoints.length >= 12) return;
    final nx = (pos.dx / math.max(1, size.width)).clamp(0.02, 0.98);
    final rate = _yToSpeed(pos.dy / math.max(1, size.height));
    final next = [...speed.curvePoints, SpeedControlPoint(x: nx, y: rate)]
      ..sort((a, b) => a.x.compareTo(b.x));
    bridge.setSpeed(clip.id, speed.copyWith(curvePoints: next, clearPreset: true));
  }

  void _removeNearestPoint(
    TimelineClip clip,
    SpeedConfig speed,
    Offset pos,
    Size size,
    KadrEngineBridge bridge,
  ) {
    if (speed.curvePoints.length <= 2) return;
    int? hit;
    double best = 24;
    for (int i = 1; i < speed.curvePoints.length - 1; i++) {
      final p = speed.curvePoints[i];
      final screen = Offset(p.x * size.width, _speedToY(p.y) * size.height);
      final dist = (screen - pos).distance;
      if (dist < best) {
        best = dist;
        hit = i;
      }
    }
    if (hit == null) return;
    final next = List<SpeedControlPoint>.from(speed.curvePoints)..removeAt(hit);
    bridge.setSpeed(clip.id, speed.copyWith(curvePoints: next, clearPreset: true));
  }

  void _startDragPoint(SpeedConfig speed, Offset pos, Size size) {
    int? hit;
    double best = 24;
    for (int i = 0; i < speed.curvePoints.length; i++) {
      final p = speed.curvePoints[i];
      final screen = Offset(p.x * size.width, _speedToY(p.y) * size.height);
      final dist = (screen - pos).distance;
      if (dist < best) {
        best = dist;
        hit = i;
      }
    }
    _draggingPointIdx = hit;
  }

  void _dragPoint(
    TimelineClip clip,
    SpeedConfig speed,
    Offset pos,
    Size size,
    KadrEngineBridge bridge,
  ) {
    final idx = _draggingPointIdx;
    if (idx == null || idx >= speed.curvePoints.length) return;
    final next = List<SpeedControlPoint>.from(speed.curvePoints);
    final isEnd = idx == 0 || idx == next.length - 1;
    final minX = idx == 0 ? 0.0 : next[idx - 1].x + 0.03;
    final maxX = idx == next.length - 1 ? 1.0 : next[idx + 1].x - 0.03;
    final nx = isEnd ? (idx == 0 ? 0.0 : 1.0) : (pos.dx / size.width).clamp(minX, maxX);
    final rate = _yToSpeed(pos.dy / size.height);
    next[idx] = SpeedControlPoint(x: nx, y: rate);
    bridge.setSpeed(clip.id, speed.copyWith(curvePoints: next, clearPreset: true));
  }
}

class _ModeChip extends StatelessWidget {
  const _ModeChip({required this.label, required this.selected, required this.onTap});
  final String label;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return GestureDetector(
      onTap: onTap,
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 5),
        decoration: BoxDecoration(
          color: selected ? KadrColors.cardElevated : Colors.transparent,
          borderRadius: BorderRadius.circular(KadrSpacing.radiusPill),
          border: Border.all(color: selected ? KadrColors.border : Colors.transparent),
        ),
        child: Text(
          label,
          style: TextStyle(
            color: selected ? KadrColors.textPrimary : KadrColors.textSecondary,
            fontSize: 12,
            fontWeight: FontWeight.w600,
          ),
        ),
      ),
    );
  }
}

class _SpeedCurvePainter extends CustomPainter {
  const _SpeedCurvePainter({required this.points, this.activeIndex});
  final List<SpeedControlPoint> points;
  final int? activeIndex;

  double _speedToY(double rate, double height) {
    final safe = rate.clamp(0.1, 8.0);
    return ((math.log(safe / 8.0) / math.log(0.1 / 8.0)) * height).clamp(0.0, height);
  }

  @override
  void paint(Canvas canvas, Size size) {
    canvas.drawRect(Offset.zero & size, Paint()..color = KadrColors.canvas);

    // Reference horizontal lines (1.0x highlighted)
    final gridPaint = Paint()
      ..color = KadrColors.divider
      ..strokeWidth = 1;
    for (final rate in const [0.5, 2.0, 4.0]) {
      final y = _speedToY(rate, size.height);
      canvas.drawLine(Offset(0, y), Offset(size.width, y), gridPaint);
    }

    final y1x = _speedToY(1.0, size.height);
    final refPaint = Paint()
      ..color = KadrColors.textSecondary.withOpacity(0.6)
      ..strokeWidth = 1.2;
    for (double x = 0; x < size.width; x += 10) {
      canvas.drawLine(Offset(x, y1x), Offset(math.min(size.width, x + 5), y1x), refPaint);
    }
    final tp = TextPainter(
      text: const TextSpan(text: '1.0x', style: TextStyle(color: KadrColors.textSecondary, fontSize: 9.5)),
      textDirection: TextDirection.ltr,
    )..layout();
    tp.paint(canvas, Offset(6, y1x - 13));

    if (points.length < 2) return;

    // Smooth curve path
    final path = Path();
    const steps = 64;
    final config = SpeedConfig(isCurve: true, curvePoints: points);
    for (int i = 0; i <= steps; i++) {
      final u = i / steps;
      final x = u * size.width;
      final y = _speedToY(config.sampleCurve(u), size.height);
      if (i == 0) {
        path.moveTo(x, y);
      } else {
        path.lineTo(x, y);
      }
    }

    canvas.drawPath(
      path,
      Paint()
        ..color = KadrColors.accentYellow
        ..style = PaintingStyle.stroke
        ..strokeWidth = 2.4,
    );

    // Control nodes
    for (int i = 0; i < points.length; i++) {
      final p = points[i];
      final center = Offset(p.x * size.width, _speedToY(p.y, size.height));
      final active = activeIndex == i;
      canvas.drawCircle(
        center,
        active ? 8 : 6,
        Paint()..color = active ? KadrColors.accentCyan : KadrColors.textPrimary,
      );
      canvas.drawCircle(
        center,
        active ? 4 : 3,
        Paint()..color = KadrColors.canvas,
      );
    }
  }

  @override
  bool shouldRepaint(covariant _SpeedCurvePainter oldDelegate) =>
      oldDelegate.points != points || oldDelegate.activeIndex != activeIndex;
}
