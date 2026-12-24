import 'dart:math' as math;

import 'package:file_picker/file_picker.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/bridge.dart';
import '../../core/models.dart';
import '../../core/theme.dart';

/// Color grading panel: Filters/.cube LUT, 13 Adjust sliders,
/// interactive RGB Curves with live histogram, and 8-channel HSL.
class ColorPanel extends ConsumerStatefulWidget {
  const ColorPanel({super.key});

  @override
  ConsumerState<ColorPanel> createState() => _ColorPanelState();
}

class _ColorPanelState extends ConsumerState<ColorPanel> {
  int _tabIndex = 0;
  String _selectedAdjustKey = 'exposure';
  CurveChannel _curveChannel = CurveChannel.master;
  HslChannel _hslChannel = HslChannel.red;
  int? _draggingCurveIdx;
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

  static const List<String> _adjustKeys = [
    'exposure',
    'contrast',
    'brightness',
    'saturation',
    'vibrance',
    'temperature',
    'tint',
    'highlights',
    'shadows',
    'fade',
    'sharpen',
    'vignette',
    'grain',
  ];

  Future<void> _importCube(String clipId) async {
    final res = await FilePicker.platform.pickFiles(
      type: FileType.custom,
      allowedExtensions: ['cube'],
    );
    if (res == null || res.files.isEmpty) return;
    final path = res.files.first.path;
    if (path != null) {
      await ref.read(engineBridgeProvider).importCubeLut(clipId, path);
    }
  }

  @override
  Widget build(BuildContext context) {
    final snap = ref.watch(currentSnapshotProvider);
    final strings = ref.watch(stringsProvider);
    final bridge = ref.read(engineBridgeProvider);
    final holdOriginal = ref.watch(holdBeforeAfterProvider);
    final clip = snap.selectedClip;
    if (clip == null) return const SizedBox.shrink();

    final grade = clip.colorGrade;

    return Container(
      height: 290,
      decoration: const BoxDecoration(
        color: KadrColors.surface,
        border: Border(top: BorderSide(color: KadrColors.divider)),
      ),
      child: Column(
        children: [
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
            child: Row(
              children: [
                _ColorTab(label: strings.filters, active: _tabIndex == 0, onTap: () => setState(() => _tabIndex = 0)),
                _ColorTab(label: strings.adjust, active: _tabIndex == 1, onTap: () => setState(() => _tabIndex = 1)),
                _ColorTab(label: strings.curves, active: _tabIndex == 2, onTap: () => setState(() => _tabIndex = 2)),
                _ColorTab(label: strings.hsl, active: _tabIndex == 3, onTap: () => setState(() => _tabIndex = 3)),
                const Spacer(),
                // Hold Before / After
                GestureDetector(
                  onTapDown: (_) => ref.read(holdBeforeAfterProvider.notifier).state = true,
                  onTapUp: (_) => ref.read(holdBeforeAfterProvider.notifier).state = false,
                  onTapCancel: () => ref.read(holdBeforeAfterProvider.notifier).state = false,
                  child: Container(
                    padding: const EdgeInsets.all(5),
                    decoration: BoxDecoration(
                      color: holdOriginal ? KadrColors.accentCyan : KadrColors.card,
                      borderRadius: BorderRadius.circular(6),
                    ),
                    child: Icon(
                      Icons.compare_rounded,
                      size: 16,
                      color: holdOriginal ? KadrColors.canvas : KadrColors.textPrimary,
                    ),
                  ),
                ),
                const SizedBox(width: 6),
                TextButton(
                  style: TextButton.styleFrom(padding: const EdgeInsets.symmetric(horizontal: 6), minimumSize: Size.zero),
                  onPressed: () => bridge.applyColorToAllMain(grade),
                  child: Text(strings.applyToAll, style: const TextStyle(color: KadrColors.accentCyan, fontSize: 11)),
                ),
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
            child: switch (_tabIndex) {
              0 => _buildFiltersTab(clip, grade, strings, bridge),
              1 => _buildAdjustTab(clip, grade, strings, bridge),
              2 => _buildCurvesTab(clip, grade, snap.histogram, strings, bridge),
              _ => _buildHslTab(clip, grade, strings, bridge),
            },
          ),
        ],
      ),
    );
  }

  Widget _buildFiltersTab(
    TimelineClip clip,
    ColorGrade grade,
    dynamic strings,
    KadrEngineBridge bridge,
  ) {
    final isRu = strings.isRu as bool;
    return Padding(
      padding: const EdgeInsets.fromLTRB(12, 4, 12, 10),
      child: Column(
        children: [
          Row(
            children: [
              OutlinedButton.icon(
                style: OutlinedButton.styleFrom(
                  foregroundColor: KadrColors.accentCyan,
                  side: const BorderSide(color: KadrColors.accentCyan),
                  padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
                ),
                onPressed: () => _importCube(clip.id),
                icon: const Icon(Icons.upload_file_rounded, size: 16),
                label: Text(strings.importCube as String, style: const TextStyle(fontSize: 11)),
              ),
              const SizedBox(width: 10),
              if (grade.lut.cubePath != null)
                Expanded(
                  child: Text(
                    grade.lut.cubePath!.split(RegExp(r'[/\\]')).last,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(color: KadrColors.textSecondary, fontSize: 11),
                  ),
                ),
              const Spacer(),
              TextButton(
                onPressed: () => bridge.setColorGrade(
                  clip.id,
                  grade.copyWith(lut: grade.lut.copyWith(clearSource: true, intensity: 1.0)),
                ),
                child: Text(strings.reset as String, style: const TextStyle(color: KadrColors.textSecondary, fontSize: 11)),
              ),
            ],
          ),
          const SizedBox(height: 8),
          SizedBox(
            height: 82,
            child: ListView.separated(
              scrollDirection: Axis.horizontal,
              itemCount: kBuiltinLutPresets.length,
              separatorBuilder: (_, __) => const SizedBox(width: 8),
              itemBuilder: (context, index) {
                final preset = kBuiltinLutPresets[index];
                final active = grade.lut.presetId == preset.id;
                return GestureDetector(
                  onTap: () => bridge.setColorGrade(
                    clip.id,
                    grade.copyWith(lut: grade.lut.copyWith(presetId: preset.id, cubePath: null)),
                  ),
                  child: Column(
                    children: [
                      Container(
                        width: 58,
                        height: 58,
                        decoration: BoxDecoration(
                          color: Color(preset.swatchHex),
                          borderRadius: BorderRadius.circular(8),
                          border: Border.all(
                            color: active ? KadrColors.accentYellow : KadrColors.border,
                            width: active ? 2.2 : 1,
                          ),
                        ),
                      ),
                      const SizedBox(height: 4),
                      Text(
                        isRu ? preset.nameRu : preset.nameEn,
                        style: TextStyle(
                          color: active ? KadrColors.accentYellow : KadrColors.textSecondary,
                          fontSize: 10.5,
                        ),
                      ),
                    ],
                  ),
                );
              },
            ),
          ),
          const SizedBox(height: 8),
          Row(
            children: [
              Text(strings.intensity as String, style: const TextStyle(fontSize: 12, color: KadrColors.textSecondary)),
              Expanded(
                child: Slider(
                  min: 0.0,
                  max: 1.0,
                  value: grade.lut.intensity.clamp(0.0, 1.0),
                  onChanged: (v) => bridge.setColorGrade(
                    clip.id,
                    grade.copyWith(lut: grade.lut.copyWith(intensity: v)),
                  ),
                ),
              ),
              SizedBox(
                width: 38,
                child: Text(
                  '${(grade.lut.intensity * 100).round()}%',
                  textAlign: TextAlign.right,
                  style: const TextStyle(fontSize: 11, fontFeatures: [FontFeature.tabularFigures()]),
                ),
              ),
            ],
          ),
        ],
      ),
    );
  }

  Widget _buildAdjustTab(
    TimelineClip clip,
    ColorGrade grade,
    dynamic strings,
    KadrEngineBridge bridge,
  ) {
    final val = grade.adjust.valueFor(_selectedAdjustKey);
    final isPositiveOnly = _selectedAdjustKey == 'fade' ||
        _selectedAdjustKey == 'sharpen' ||
        _selectedAdjustKey == 'vignette' ||
        _selectedAdjustKey == 'grain';
    final min = isPositiveOnly ? 0.0 : -1.0;

    return Padding(
      padding: const EdgeInsets.fromLTRB(12, 6, 12, 10),
      child: Column(
        children: [
          Row(
            children: [
              Text(
                strings.adjustLabel(_selectedAdjustKey) as String,
                style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 13),
              ),
              const Spacer(),
              Text(
                '${(val * 100).round()}',
                style: const TextStyle(
                  color: KadrColors.accentYellow,
                  fontSize: 13,
                  fontWeight: FontWeight.w700,
                  fontFeatures: [FontFeature.tabularFigures()],
                ),
              ),
              const SizedBox(width: 8),
              TextButton(
                style: TextButton.styleFrom(padding: const EdgeInsets.symmetric(horizontal: 6), minimumSize: Size.zero),
                onPressed: () => bridge.setColorGrade(
                  clip.id,
                  grade.copyWith(adjust: grade.adjust.withKey(_selectedAdjustKey, 0)),
                ),
                child: Text(strings.reset as String, style: const TextStyle(color: KadrColors.textSecondary, fontSize: 11)),
              ),
              TextButton(
                style: TextButton.styleFrom(padding: const EdgeInsets.symmetric(horizontal: 6), minimumSize: Size.zero),
                onPressed: () => bridge.setColorGrade(
                  clip.id,
                  grade.copyWith(adjust: const ColorAdjust()),
                ),
                child: Text(strings.resetAll as String, style: const TextStyle(color: KadrColors.danger, fontSize: 11)),
              ),
            ],
          ),
          Slider(
            min: min,
            max: 1.0,
            value: val.clamp(min, 1.0),
            onChanged: (v) => bridge.setColorGrade(
              clip.id,
              grade.copyWith(adjust: grade.adjust.withKey(_selectedAdjustKey, v)),
            ),
          ),
          const SizedBox(height: 8),
          Expanded(
            child: ListView.separated(
              scrollDirection: Axis.horizontal,
              itemCount: _adjustKeys.length,
              separatorBuilder: (_, __) => const SizedBox(width: 8),
              itemBuilder: (context, index) {
                final key = _adjustKeys[index];
                final active = key == _selectedAdjustKey;
                final paramVal = grade.adjust.valueFor(key);
                final modified = paramVal.abs() > 0.005;
                return GestureDetector(
                  onTap: () => setState(() => _selectedAdjustKey = key),
                  child: Container(
                    width: 68,
                    padding: const EdgeInsets.symmetric(vertical: 8, horizontal: 6),
                    decoration: BoxDecoration(
                      color: active ? KadrColors.cardElevated : KadrColors.card,
                      borderRadius: BorderRadius.circular(10),
                      border: Border.all(
                        color: active ? KadrColors.accentYellow : KadrColors.divider,
                      ),
                    ),
                    child: Column(
                      mainAxisAlignment: MainAxisAlignment.center,
                      children: [
                        Text(
                          '${(paramVal * 100).round()}',
                          style: TextStyle(
                            color: modified ? KadrColors.accentCyan : KadrColors.textSecondary,
                            fontSize: 12,
                            fontWeight: FontWeight.w700,
                          ),
                        ),
                        const SizedBox(height: 6),
                        Text(
                          strings.adjustLabel(key) as String,
                          maxLines: 2,
                          textAlign: TextAlign.center,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(
                            color: active ? KadrColors.textPrimary : KadrColors.textSecondary,
                            fontSize: 10,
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

  Widget _buildCurvesTab(
    TimelineClip clip,
    ColorGrade grade,
    HistogramData histogram,
    dynamic strings,
    KadrEngineBridge bridge,
  ) {
    final pts = grade.curves.forChannel(_curveChannel);
    final channelColor = switch (_curveChannel) {
      CurveChannel.master => KadrColors.textPrimary,
      CurveChannel.red => const Color(0xFFFF453A),
      CurveChannel.green => const Color(0xFF32D74B),
      CurveChannel.blue => const Color(0xFF0A84FF),
    };

    return Padding(
      padding: const EdgeInsets.fromLTRB(12, 0, 12, 8),
      child: Row(
        children: [
          // Square interactive RGB Curve canvas
          AspectRatio(
            aspectRatio: 1,
            child: LayoutBuilder(
              builder: (context, constraints) {
                final size = Size(constraints.maxWidth, constraints.maxHeight);
                return GestureDetector(
                  onTapUp: (d) => _addCurvePoint(clip, grade, d.localPosition, size, bridge),
                  onDoubleTapDown: (d) => _removeCurvePoint(clip, grade, d.localPosition, size, bridge),
                  onPanStart: (d) => _startCurveDrag(clip, grade, pts, d.localPosition, size, bridge),
                  onPanUpdate: (d) => _dragCurvePoint(clip, grade, d.localPosition, size, bridge),
                  onPanEnd: (_) => _draggingCurveIdx = null,
                  child: ClipRRect(
                    borderRadius: BorderRadius.circular(8),
                    child: CustomPaint(
                      size: size,
                      painter: _RgbCurvePainter(
                        points: pts,
                        curveColor: channelColor,
                        histogram: histogram,
                        channel: _curveChannel,
                        activeIndex: _draggingCurveIdx,
                      ),
                    ),
                  ),
                );
              },
            ),
          ),
          const SizedBox(width: 12),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                for (final ch in CurveChannel.values)
                  Padding(
                    padding: const EdgeInsets.only(bottom: 6),
                    child: GestureDetector(
                      onTap: () => setState(() => _curveChannel = ch),
                      child: Container(
                        padding: const EdgeInsets.symmetric(vertical: 7, horizontal: 10),
                        decoration: BoxDecoration(
                          color: ch == _curveChannel ? KadrColors.cardElevated : KadrColors.card,
                          borderRadius: BorderRadius.circular(8),
                          border: Border.all(
                            color: ch == _curveChannel ? KadrColors.accentYellow : Colors.transparent,
                          ),
                        ),
                        child: Text(
                          strings.curveChannelLabel(ch) as String,
                          style: const TextStyle(fontSize: 12, fontWeight: FontWeight.w600),
                        ),
                      ),
                    ),
                  ),
                const Spacer(),
                Text(
                  strings.curvesHint as String,
                  style: const TextStyle(color: KadrColors.textMuted, fontSize: 10),
                ),
                const SizedBox(height: 6),
                OutlinedButton(
                  onPressed: () => bridge.setColorGrade(
                    clip.id,
                    grade.copyWith(
                      curves: grade.curves.withChannel(
                        _curveChannel,
                        const [CurvePoint(0, 0), CurvePoint(1, 1)],
                      ),
                    ),
                  ),
                  child: Text(strings.reset as String, style: const TextStyle(fontSize: 11)),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }

  void _addCurvePoint(
    TimelineClip clip,
    ColorGrade grade,
    Offset pos,
    Size size,
    KadrEngineBridge bridge,
  ) {
    final current = grade.curves.forChannel(_curveChannel);
    if (current.length >= 16) return;
    final nx = (pos.dx / math.max(1, size.width)).clamp(0.02, 0.98);
    final ny = (1.0 - pos.dy / math.max(1, size.height)).clamp(0.0, 1.0);
    final next = [...current, CurvePoint(nx, ny)]..sort((a, b) => a.x.compareTo(b.x));
    bridge.setColorGrade(
      clip.id,
      grade.copyWith(curves: grade.curves.withChannel(_curveChannel, next)),
    );
  }

  void _removeCurvePoint(
    TimelineClip clip,
    ColorGrade grade,
    Offset pos,
    Size size,
    KadrEngineBridge bridge,
  ) {
    final current = grade.curves.forChannel(_curveChannel);
    if (current.length <= 2) return;
    int? hit;
    double best = 24;
    for (int i = 1; i < current.length - 1; i++) {
      final p = current[i];
      final screen = Offset(p.x * size.width, (1 - p.y) * size.height);
      final d = (screen - pos).distance;
      if (d < best) {
        best = d;
        hit = i;
      }
    }
    if (hit == null) return;
    final next = List<CurvePoint>.from(current)..removeAt(hit);
    bridge.setColorGrade(
      clip.id,
      grade.copyWith(curves: grade.curves.withChannel(_curveChannel, next)),
    );
  }

  void _startCurveDrag(
    TimelineClip clip,
    ColorGrade grade,
    List<CurvePoint> pts,
    Offset pos,
    Size size,
    KadrEngineBridge bridge,
  ) {
    int? hit;
    double best = 34;
    for (int i = 0; i < pts.length; i++) {
      final screen = Offset(pts[i].x * size.width, (1 - pts[i].y) * size.height);
      final d = (screen - pos).distance;
      if (d < best) {
        best = d;
        hit = i;
      }
    }
    if (hit == null && pts.length < 16) {
      final nx = (pos.dx / math.max(1, size.width)).clamp(0.02, 0.98).toDouble();
      final ny = (1.0 - pos.dy / math.max(1, size.height)).clamp(0.0, 1.0).toDouble();
      final newPt = CurvePoint(nx, ny);
      final next = [...pts, newPt]..sort((a, b) => a.x.compareTo(b.x));
      hit = next.indexOf(newPt);
      bridge.setColorGrade(
        clip.id,
        grade.copyWith(curves: grade.curves.withChannel(_curveChannel, next)),
      );
    }
    _draggingCurveIdx = hit;
  }

  void _dragCurvePoint(
    TimelineClip clip,
    ColorGrade grade,
    Offset pos,
    Size size,
    KadrEngineBridge bridge,
  ) {
    final idx = _draggingCurveIdx;
    final current = grade.curves.forChannel(_curveChannel);
    if (idx == null || idx >= current.length) return;

    // Dragging an interior point far outside the graph removes it.
    final outside = pos.dx < -18 || pos.dx > size.width + 18 || pos.dy < -18 || pos.dy > size.height + 18;
    if (outside && current.length > 2 && idx > 0 && idx < current.length - 1) {
      final next = List<CurvePoint>.from(current)..removeAt(idx);
      _draggingCurveIdx = null;
      bridge.setColorGrade(
        clip.id,
        grade.copyWith(curves: grade.curves.withChannel(_curveChannel, next)),
      );
      return;
    }

    final next = List<CurvePoint>.from(current);
    final isEnd = idx == 0 || idx == next.length - 1;
    final minX = idx == 0 ? 0.0 : next[idx - 1].x + 0.02;
    final maxX = idx == next.length - 1 ? 1.0 : next[idx + 1].x - 0.02;
    final nx = isEnd ? (idx == 0 ? 0.0 : 1.0) : (pos.dx / size.width).clamp(minX, maxX);
    final ny = (1.0 - pos.dy / size.height).clamp(0.0, 1.0);
    next[idx] = CurvePoint(nx, ny);
    bridge.setColorGrade(
      clip.id,
      grade.copyWith(curves: grade.curves.withChannel(_curveChannel, next)),
    );
  }

  Widget _buildHslTab(
    TimelineClip clip,
    ColorGrade grade,
    dynamic strings,
    KadrEngineBridge bridge,
  ) {
    final adj = grade.hsl.forChannel(_hslChannel);
    return Padding(
      padding: const EdgeInsets.fromLTRB(12, 4, 12, 8),
      child: Column(
        children: [
          // 8 color channel chips
          SizedBox(
            height: 44,
            child: ListView.separated(
              scrollDirection: Axis.horizontal,
              itemCount: HslChannel.values.length,
              separatorBuilder: (_, __) => const SizedBox(width: 8),
              itemBuilder: (context, index) {
                final ch = HslChannel.values[index];
                final active = ch == _hslChannel;
                return GestureDetector(
                  onTap: () => setState(() => _hslChannel = ch),
                  child: Column(
                    mainAxisAlignment: MainAxisAlignment.center,
                    children: [
                      Container(
                        width: 24,
                        height: 24,
                        decoration: BoxDecoration(
                          color: KadrColors.hslChannels[index],
                          shape: BoxShape.circle,
                          border: Border.all(
                            color: active ? KadrColors.textPrimary : Colors.transparent,
                            width: 2.2,
                          ),
                        ),
                      ),
                      const SizedBox(height: 2),
                      Text(
                        strings.hslChannelLabel(ch) as String,
                        style: TextStyle(
                          color: active ? KadrColors.textPrimary : KadrColors.textSecondary,
                          fontSize: 9.5,
                        ),
                      ),
                    ],
                  ),
                );
              },
            ),
          ),
          const SizedBox(height: 6),
          _HslSliderRow(
            label: strings.hue as String,
            value: adj.hue,
            onChanged: (v) => bridge.setColorGrade(
              clip.id,
              grade.copyWith(hsl: grade.hsl.withChannel(_hslChannel, adj.copyWith(hue: v))),
            ),
          ),
          _HslSliderRow(
            label: strings.sat as String,
            value: adj.saturation,
            onChanged: (v) => bridge.setColorGrade(
              clip.id,
              grade.copyWith(hsl: grade.hsl.withChannel(_hslChannel, adj.copyWith(saturation: v))),
            ),
          ),
          _HslSliderRow(
            label: strings.lum as String,
            value: adj.luminance,
            onChanged: (v) => bridge.setColorGrade(
              clip.id,
              grade.copyWith(hsl: grade.hsl.withChannel(_hslChannel, adj.copyWith(luminance: v))),
            ),
          ),
        ],
      ),
    );
  }
}

class _ColorTab extends StatelessWidget {
  const _ColorTab({required this.label, required this.active, required this.onTap});
  final String label;
  final bool active;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return GestureDetector(
      onTap: onTap,
      child: Container(
        margin: const EdgeInsets.only(right: 4),
        padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 5),
        decoration: BoxDecoration(
          color: active ? KadrColors.cardElevated : Colors.transparent,
          borderRadius: BorderRadius.circular(KadrSpacing.radiusPill),
        ),
        child: Text(
          label,
          style: TextStyle(
            color: active ? KadrColors.textPrimary : KadrColors.textSecondary,
            fontSize: 12,
            fontWeight: FontWeight.w600,
          ),
        ),
      ),
    );
  }
}

class _HslSliderRow extends StatelessWidget {
  const _HslSliderRow({
    required this.label,
    required this.value,
    required this.onChanged,
  });

  final String label;
  final double value;
  final ValueChanged<double> onChanged;

  @override
  Widget build(BuildContext context) {
    return SizedBox(
      height: 36,
      child: Row(
        children: [
          SizedBox(
            width: 52,
            child: Text(label, style: const TextStyle(color: KadrColors.textSecondary, fontSize: 12)),
          ),
          Expanded(
            child: Slider(
              min: -1.0,
              max: 1.0,
              value: value.clamp(-1.0, 1.0),
              onChanged: onChanged,
            ),
          ),
          SizedBox(
            width: 34,
            child: Text(
              '${(value * 100).round()}',
              textAlign: TextAlign.right,
              style: const TextStyle(fontSize: 11, fontFeatures: [FontFeature.tabularFigures()]),
            ),
          ),
        ],
      ),
    );
  }
}

class _RgbCurvePainter extends CustomPainter {
  const _RgbCurvePainter({
    required this.points,
    required this.curveColor,
    required this.histogram,
    required this.channel,
    this.activeIndex,
  });

  final List<CurvePoint> points;
  final Color curveColor;
  final HistogramData histogram;
  final CurveChannel channel;
  final int? activeIndex;

  @override
  void paint(Canvas canvas, Size size) {
    canvas.drawRect(Offset.zero & size, Paint()..color = KadrColors.canvas);

    // 4x4 grid
    final gridPaint = Paint()
      ..color = KadrColors.divider
      ..strokeWidth = 0.8;
    for (int i = 1; i < 4; i++) {
      final dx = size.width * i / 4;
      final dy = size.height * i / 4;
      canvas.drawLine(Offset(dx, 0), Offset(dx, size.height), gridPaint);
      canvas.drawLine(Offset(0, dy), Offset(size.width, dy), gridPaint);
    }

    // Background 256-bin histogram
    final bins = switch (channel) {
      CurveChannel.master => histogram.luma,
      CurveChannel.red => histogram.red,
      CurveChannel.green => histogram.green,
      CurveChannel.blue => histogram.blue,
    };
    if (bins.isNotEmpty) {
      final histPath = Path()..moveTo(0, size.height);
      for (int i = 0; i < bins.length; i++) {
        final x = (i / math.max(1, bins.length - 1)) * size.width;
        final y = size.height * (1.0 - bins[i].clamp(0.0, 1.0) * 0.85);
        histPath.lineTo(x, y);
      }
      histPath
        ..lineTo(size.width, size.height)
        ..close();
      canvas.drawPath(histPath, Paint()..color = curveColor.withOpacity(0.18));
    }

    // Identity diagonal
    canvas.drawLine(
      Offset(0, size.height),
      Offset(size.width, 0),
      Paint()
        ..color = KadrColors.textMuted.withOpacity(0.35)
        ..strokeWidth = 1,
    );

    if (points.length < 2) return;

    // Monotone cubic Hermite curve (matches Rust Fritsch-Carlson shader LUT)
    final path = Path();
    final n = points.length;
    final dx = List<double>.filled(n - 1, 0);
    final dy = List<double>.filled(n - 1, 0);
    final slopes = List<double>.filled(n - 1, 0);
    for (int i = 0; i < n - 1; i++) {
      dx[i] = math.max(1e-5, points[i + 1].x - points[i].x);
      dy[i] = points[i + 1].y - points[i].y;
      slopes[i] = dy[i] / dx[i];
    }
    final m = List<double>.filled(n, 0);
    m[0] = slopes[0];
    m[n - 1] = slopes[n - 2];
    for (int i = 1; i < n - 1; i++) {
      if (slopes[i - 1] * slopes[i] <= 0) {
        m[i] = 0;
      } else {
        m[i] = (slopes[i - 1] + slopes[i]) * 0.5;
      }
    }

    for (int i = 0; i < n - 1; i++) {
      final p0 = points[i];
      final p1 = points[i + 1];
      const sub = 16;
      for (int s = 0; s <= sub; s++) {
        final t = s / sub;
        final t2 = t * t;
        final t3 = t2 * t;
        final h00 = 2 * t3 - 3 * t2 + 1;
        final h10 = t3 - 2 * t2 + t;
        final h01 = -2 * t3 + 3 * t2;
        final h11 = t3 - t2;
        final x = p0.x + t * dx[i];
        final y = (h00 * p0.y + h10 * dx[i] * m[i] + h01 * p1.y + h11 * dx[i] * m[i + 1])
            .clamp(0.0, 1.0);
        final pt = Offset(x * size.width, (1 - y) * size.height);
        if (i == 0 && s == 0) {
          path.moveTo(pt.dx, pt.dy);
        } else {
          path.lineTo(pt.dx, pt.dy);
        }
      }
    }

    canvas.drawPath(
      path,
      Paint()
        ..color = curveColor
        ..style = PaintingStyle.stroke
        ..strokeWidth = 2.0,
    );

    for (int i = 0; i < points.length; i++) {
      final pt = Offset(points[i].x * size.width, (1 - points[i].y) * size.height);
      final active = activeIndex == i;
      canvas.drawCircle(pt, active ? 7 : 5, Paint()..color = curveColor);
      canvas.drawCircle(pt, active ? 3 : 2.2, Paint()..color = KadrColors.canvas);
    }
  }

  @override
  bool shouldRepaint(covariant _RgbCurvePainter oldDelegate) =>
      oldDelegate.points != points ||
      oldDelegate.curveColor != curveColor ||
      oldDelegate.histogram != histogram ||
      oldDelegate.activeIndex != activeIndex;
}
