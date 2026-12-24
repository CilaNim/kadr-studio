import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/bridge.dart';
import '../../core/models.dart';
import '../../core/theme.dart';
import '../timeline/timeline_math.dart';

/// GPU-backed preview surface with strict Mask vs Transform gesture isolation,
/// dark outside scrim + interactive Feather handle in Mask Edit mode,
/// magnetic center/edge snap guides, 90° rotation snap with angle badge & haptics,
/// and press-and-hold clean frame / Before-After comparison.
class PreviewStage extends ConsumerStatefulWidget {
  const PreviewStage({super.key});

  @override
  ConsumerState<PreviewStage> createState() => _PreviewStageState();
}

class _PreviewStageState extends ConsumerState<PreviewStage> {
  Transform2D _startTransform = const Transform2D();
  MaskConfig _startMask = const MaskConfig();
  bool _snapCenterX = false;
  bool _snapCenterY = false;
  bool _snapEdgeLeft = false;
  bool _snapEdgeRight = false;
  bool _snapEdgeTop = false;
  bool _snapEdgeBottom = false;
  bool _snapAngle = false;
  int _snappedAngleDeg = 0;

  void _onScaleStart(ScaleStartDetails details) {
    final clip = ref.read(currentSnapshotProvider).selectedClip;
    if (clip == null) return;
    _startTransform = clip.transform;
    _startMask = clip.mask;
  }

  void _onScaleUpdate(ScaleUpdateDetails details, Size frameSize) {
    final clip = ref.read(currentSnapshotProvider).selectedClip;
    if (clip == null) return;
    final bridge = ref.read(engineBridgeProvider);
    final haptics = ref.read(hapticsProvider);
    final maskEditActive = ref.read(maskEditActiveProvider);

    // Strict isolation: gestures move ONLY the mask while the Mask sub-tab is open.
    if (maskEditActive && clip.mask.shape != MaskShape.none) {
      final dx = details.focalPointDelta.dx / math.max(1, frameSize.width);
      final dy = details.focalPointDelta.dy / math.max(1, frameSize.height);
      final nextRot = TimelineMath.snapRotation90(
        _startMask.rotationDeg + details.rotation * (180 / math.pi),
      );
      if (nextRot.snapped && !_snapAngle) haptics.lightTick();
      setState(() {
        _snapAngle = nextRot.snapped;
        _snappedAngleDeg = nextRot.targetAngle;
      });
      final nextMask = clip.mask.copyWith(
        centerX: (clip.mask.centerX + dx).clamp(0.0, 1.0),
        centerY: (clip.mask.centerY + dy).clamp(0.0, 1.0),
        scaleX: (_startMask.scaleX * details.scale).clamp(0.1, 1.5),
        scaleY: (_startMask.scaleY * details.scale).clamp(0.1, 1.5),
        rotationDeg: nextRot.deg,
      );
      bridge.setMask(clip.id, nextMask);
      return;
    }

    // Transform mode (clip unlocked).
    double nextX = clip.transform.x + details.focalPointDelta.dx;
    double nextY = clip.transform.y + details.focalPointDelta.dy;
    const snapPx = 8.0;
    final edgeX = frameSize.width * 0.25;
    final edgeY = frameSize.height * 0.25;

    final hitCX = nextX.abs() < snapPx;
    final hitCY = nextY.abs() < snapPx;
    final hitEL = !hitCX && (nextX + edgeX).abs() < snapPx;
    final hitER = !hitCX && (nextX - edgeX).abs() < snapPx;
    final hitET = !hitCY && (nextY + edgeY).abs() < snapPx;
    final hitEB = !hitCY && (nextY - edgeY).abs() < snapPx;

    if (hitCX) nextX = 0;
    if (hitEL) nextX = -edgeX;
    if (hitER) nextX = edgeX;
    if (hitCY) nextY = 0;
    if (hitET) nextY = -edgeY;
    if (hitEB) nextY = edgeY;

    final rot = TimelineMath.snapRotation90(
      _startTransform.rotationDeg + details.rotation * (180 / math.pi),
    );

    final anyNewSnap = (hitCX && !_snapCenterX) ||
        (hitCY && !_snapCenterY) ||
        (hitEL && !_snapEdgeLeft) ||
        (hitER && !_snapEdgeRight) ||
        (hitET && !_snapEdgeTop) ||
        (hitEB && !_snapEdgeBottom) ||
        (rot.snapped && !_snapAngle);
    if (anyNewSnap) {
      haptics.lightTick();
    }

    setState(() {
      _snapCenterX = hitCX;
      _snapCenterY = hitCY;
      _snapEdgeLeft = hitEL;
      _snapEdgeRight = hitER;
      _snapEdgeTop = hitET;
      _snapEdgeBottom = hitEB;
      _snapAngle = rot.snapped;
      _snappedAngleDeg = rot.targetAngle;
    });

    final next = clip.transform.copyWith(
      x: nextX,
      y: nextY,
      scale: (_startTransform.scale * details.scale).clamp(0.2, 5.0),
      rotationDeg: rot.deg,
    );
    bridge.setTransform(clip.id, next);
  }

  void _onScaleEnd(ScaleEndDetails details) {
    if (_snapCenterX ||
        _snapCenterY ||
        _snapEdgeLeft ||
        _snapEdgeRight ||
        _snapEdgeTop ||
        _snapEdgeBottom ||
        _snapAngle) {
      setState(() {
        _snapCenterX = false;
        _snapCenterY = false;
        _snapEdgeLeft = false;
        _snapEdgeRight = false;
        _snapEdgeTop = false;
        _snapEdgeBottom = false;
        _snapAngle = false;
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final snap = ref.watch(currentSnapshotProvider);
    final strings = ref.watch(stringsProvider);
    final bridge = ref.read(engineBridgeProvider);
    final holdOriginal = ref.watch(holdBeforeAfterProvider);
    final cleanHold = ref.watch(previewCleanHoldProvider);
    final activePanel = ref.watch(activePanelProvider);
    final maskEditActive = ref.watch(maskEditActiveProvider);
    final eyedropper = ref.watch(eyedropperActiveProvider);
    final fullscreen = ref.watch(fullscreenPreviewProvider);
    final selected = snap.selectedClip;

    final showMaskOverlay = !cleanHold &&
        maskEditActive &&
        selected != null &&
        selected.mask.shape != MaskShape.none;

    return Container(
      color: KadrColors.canvas,
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
      child: Column(
        children: [
          Expanded(
            child: Center(
              child: AspectRatio(
                aspectRatio: snap.effectiveAspectRatio,
                child: LayoutBuilder(
                  builder: (context, constraints) {
                    final frameSize = Size(constraints.maxWidth, constraints.maxHeight);
                    return GestureDetector(
                      onTapDown: eyedropper && selected != null
                          ? (d) {
                              final sampledColor = d.localPosition.dy < frameSize.height / 2
                                  ? 0xFF00C853
                                  : 0xFF007AFF;
                              bridge.setChromaKey(
                                selected.id,
                                selected.chromaKey.copyWith(enabled: true, keyColor: sampledColor),
                              );
                              ref.read(eyedropperActiveProvider.notifier).state = false;
                            }
                          : null,
                      // Press-and-hold hides guides for clean frame (or Before/After in Color panel).
                      onLongPressStart: (_) {
                        if (activePanel == EditorPanel.color) {
                          ref.read(holdBeforeAfterProvider.notifier).state = true;
                        } else {
                          ref.read(previewCleanHoldProvider.notifier).state = true;
                        }
                      },
                      onLongPressEnd: (_) {
                        ref.read(holdBeforeAfterProvider.notifier).state = false;
                        ref.read(previewCleanHoldProvider.notifier).state = false;
                      },
                      onScaleStart: _onScaleStart,
                      onScaleUpdate: (d) => _onScaleUpdate(d, frameSize),
                      onScaleEnd: _onScaleEnd,
                      child: ClipRRect(
                        borderRadius: BorderRadius.circular(6),
                        child: Stack(
                          fit: StackFit.expand,
                          children: [
                            _CanvasBackdrop(bg: snap.canvasBackground),
                            Builder(
                              builder: (_) {
                                TimelineClip? activeVideo;
                                for (final c in snap.clips) {
                                  if (c.kind != ClipKind.video || c.mediaRef.isEmpty) continue;
                                  if (snap.playheadUs >= c.timelineStartUs &&
                                      snap.playheadUs < c.timelineEndUs) {
                                    if (activeVideo == null || c.trackKind == TrackKind.overlay) {
                                      activeVideo = c;
                                    }
                                  }
                                }
                                if (snap.previewTextureId != null && activeVideo != null) {
                                  final videoClip = activeVideo;
                                  return ValueListenableBuilder<bool>(
                                    valueListenable: bridge.hasNativeFrame,
                                    builder: (_, frameReady, __) {
                                      if (!frameReady) {
                                        return _PreviewPlaceholder(
                                          clip: videoClip,
                                          holdOriginal: holdOriginal,
                                        );
                                      }
                                      return Transform.translate(
                                        offset: Offset(videoClip.transform.x, videoClip.transform.y),
                                        child: Transform.rotate(
                                          angle: videoClip.transform.rotationDeg * math.pi / 180,
                                          child: Transform.scale(
                                            scaleX: videoClip.transform.scale *
                                                (videoClip.transform.mirrorX ? -1 : 1),
                                            scaleY: videoClip.transform.scale *
                                                (videoClip.transform.flipY ? -1 : 1),
                                            child: Opacity(
                                              opacity: videoClip.transform.opacity.clamp(0.0, 1.0),
                                              child: ColorFiltered(
                                                colorFilter: ColorFilter.matrix(
                                                  holdOriginal
                                                      ? _identityColorMatrix
                                                      : _buildAdjustColorMatrix(
                                                          videoClip.colorGrade.adjust,
                                                        ),
                                                ),
                                                child: Texture(textureId: snap.previewTextureId!),
                                              ),
                                            ),
                                          ),
                                        ),
                                      );
                                    },
                                  );
                                }
                                return _PreviewPlaceholder(
                                  clip: selected,
                                  holdOriginal: holdOriginal,
                                );
                              },
                            ),
                            // Mask dark outside scrim + contour guide
                            if (showMaskOverlay)
                              CustomPaint(
                                painter: _MaskGuidePainter(mask: selected.mask),
                              ),
                            // Interactive draggable Feather handle right on preview
                            if (showMaskOverlay)
                              _FeatherHandleOverlay(
                                mask: selected.mask,
                                frameSize: frameSize,
                                onFeatherChanged: (val) => bridge.setMask(
                                  selected.id,
                                  selected.mask.copyWith(feather: val),
                                ),
                              ),
                            // Magnetic center/edge snap guides
                            if (!cleanHold && _snapCenterX)
                              const Align(
                                alignment: Alignment.center,
                                child: SizedBox(
                                  width: 1,
                                  height: double.infinity,
                                  child: ColoredBox(color: KadrColors.accentYellow),
                                ),
                              ),
                            if (!cleanHold && _snapCenterY)
                              const Align(
                                alignment: Alignment.center,
                                child: SizedBox(
                                  height: 1,
                                  width: double.infinity,
                                  child: ColoredBox(color: KadrColors.accentYellow),
                                ),
                              ),
                            if (!cleanHold && _snapEdgeLeft)
                              const Align(
                                alignment: Alignment.centerLeft,
                                child: SizedBox(
                                  width: 1.2,
                                  height: double.infinity,
                                  child: ColoredBox(color: KadrColors.accentCyan),
                                ),
                              ),
                            if (!cleanHold && _snapEdgeRight)
                              const Align(
                                alignment: Alignment.centerRight,
                                child: SizedBox(
                                  width: 1.2,
                                  height: double.infinity,
                                  child: ColoredBox(color: KadrColors.accentCyan),
                                ),
                              ),
                            if (!cleanHold && _snapEdgeTop)
                              const Align(
                                alignment: Alignment.topCenter,
                                child: SizedBox(
                                  height: 1.2,
                                  width: double.infinity,
                                  child: ColoredBox(color: KadrColors.accentCyan),
                                ),
                              ),
                            if (!cleanHold && _snapEdgeBottom)
                              const Align(
                                alignment: Alignment.bottomCenter,
                                child: SizedBox(
                                  height: 1.2,
                                  width: double.infinity,
                                  child: ColoredBox(color: KadrColors.accentCyan),
                                ),
                              ),
                            // Rotation snap badge (0° / 90° / 180° / 270°)
                            if (!cleanHold && _snapAngle)
                              Positioned(
                                bottom: 10,
                                left: 0,
                                right: 0,
                                child: Center(
                                  child: Container(
                                    padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 3),
                                    decoration: BoxDecoration(
                                      color: KadrColors.accentYellow,
                                      borderRadius: BorderRadius.circular(KadrSpacing.radiusPill),
                                    ),
                                    child: Text(
                                      '$_snappedAngleDeg°',
                                      style: const TextStyle(
                                        color: KadrColors.canvas,
                                        fontSize: 11,
                                        fontWeight: FontWeight.w700,
                                      ),
                                    ),
                                  ),
                                ),
                              ),
                            if (showMaskOverlay)
                              Positioned(
                                top: 8,
                                left: 8,
                                child: Container(
                                  padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 3),
                                  decoration: BoxDecoration(
                                    color: KadrColors.canvas.withOpacity(0.8),
                                    borderRadius: BorderRadius.circular(4),
                                    border: Border.all(color: KadrColors.accentYellow),
                                  ),
                                  child: Text(
                                    strings.maskModeBadge,
                                    style: const TextStyle(
                                      color: KadrColors.accentYellow,
                                      fontSize: 10,
                                      fontWeight: FontWeight.w600,
                                    ),
                                  ),
                                ),
                              ),
                            if (holdOriginal)
                              Positioned(
                                top: 8,
                                left: 8,
                                child: Container(
                                  padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 3),
                                  decoration: BoxDecoration(
                                    color: KadrColors.canvas.withOpacity(0.78),
                                    borderRadius: BorderRadius.circular(4),
                                    border: Border.all(color: KadrColors.accentCyan),
                                  ),
                                  child: Text(
                                    strings.holdToCompare,
                                    style: const TextStyle(
                                      color: KadrColors.accentCyan,
                                      fontSize: 10,
                                      fontWeight: FontWeight.w600,
                                    ),
                                  ),
                                ),
                              ),
                            if (!cleanHold && eyedropper)
                              Positioned(
                                top: 8,
                                right: 8,
                                child: Container(
                                  padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 3),
                                  decoration: BoxDecoration(
                                    color: KadrColors.accentYellow,
                                    borderRadius: BorderRadius.circular(4),
                                  ),
                                  child: Text(
                                    strings.eyedropper,
                                    style: const TextStyle(
                                      color: KadrColors.canvas,
                                      fontSize: 10,
                                      fontWeight: FontWeight.w700,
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
            ),
          ),
          const SizedBox(height: 6),
          Row(
            children: [
              Text(
                TimelineMath.formatTimecode(snap.playheadUs, snap.fps),
                style: const TextStyle(
                  color: KadrColors.textPrimary,
                  fontSize: 12,
                  fontWeight: FontWeight.w600,
                  fontFeatures: [FontFeature.tabularFigures()],
                ),
              ),
              const Spacer(),
              IconButton(
                onPressed: bridge.togglePlayback,
                iconSize: 28,
                color: KadrColors.textPrimary,
                icon: Icon(
                  snap.isPlaying ? Icons.pause_circle_filled_rounded : Icons.play_circle_filled_rounded,
                ),
              ),
              const Spacer(),
              GestureDetector(
                onTapDown: (_) => ref.read(holdBeforeAfterProvider.notifier).state = true,
                onTapUp: (_) => ref.read(holdBeforeAfterProvider.notifier).state = false,
                onTapCancel: () => ref.read(holdBeforeAfterProvider.notifier).state = false,
                child: Container(
                  padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
                  decoration: BoxDecoration(
                    color: holdOriginal ? KadrColors.accentCyan : KadrColors.card,
                    borderRadius: BorderRadius.circular(6),
                  ),
                  child: Icon(
                    Icons.compare_rounded,
                    size: 18,
                    color: holdOriginal ? KadrColors.canvas : KadrColors.textPrimary,
                  ),
                ),
              ),
              const SizedBox(width: 6),
              IconButton(
                onPressed: () {
                  ref.read(fullscreenPreviewProvider.notifier).state = !fullscreen;
                },
                iconSize: 20,
                color: KadrColors.textSecondary,
                icon: Icon(fullscreen ? Icons.fullscreen_exit_rounded : Icons.fullscreen_rounded),
              ),
            ],
          ),
        ],
      ),
    );
  }
}

class _FeatherHandleOverlay extends StatelessWidget {
  const _FeatherHandleOverlay({
    required this.mask,
    required this.frameSize,
    required this.onFeatherChanged,
  });

  final MaskConfig mask;
  final Size frameSize;
  final ValueChanged<double> onFeatherChanged;

  @override
  Widget build(BuildContext context) {
    final cx = mask.centerX * frameSize.width;
    final cy = mask.centerY * frameSize.height;
    final offsetPx = 28 + mask.feather * 80;
    final hx = (cx + offsetPx).clamp(14.0, math.max(14.0, frameSize.width - 14.0));
    final hy = cy.clamp(14.0, math.max(14.0, frameSize.height - 14.0));

    return Positioned(
      left: hx - 12,
      top: hy - 12,
      child: GestureDetector(
        onHorizontalDragUpdate: (d) {
          final next = (mask.feather + d.delta.dx / 120.0).clamp(0.0, 0.5);
          onFeatherChanged(next);
        },
        child: Container(
          width: 24,
          height: 24,
          decoration: BoxDecoration(
            color: KadrColors.accentYellow,
            shape: BoxShape.circle,
            border: Border.all(color: KadrColors.canvas, width: 2),
          ),
          child: const Icon(Icons.blur_on_rounded, size: 13, color: KadrColors.canvas),
        ),
      ),
    );
  }
}

class _CanvasBackdrop extends StatelessWidget {
  const _CanvasBackdrop({required this.bg});
  final CanvasBackground bg;

  @override
  Widget build(BuildContext context) {
    return switch (bg.kind) {
      CanvasBgKind.gradient => DecoratedBox(
          decoration: BoxDecoration(
            gradient: LinearGradient(
              begin: Alignment.topLeft,
              end: Alignment.bottomRight,
              colors: [Color(bg.primaryColor), Color(bg.secondaryColor)],
            ),
          ),
        ),
      CanvasBgKind.blurSource => DecoratedBox(
          decoration: BoxDecoration(color: Color(bg.primaryColor).withOpacity(0.82)),
        ),
      _ => ColoredBox(color: Color(bg.primaryColor)),
    };
  }
}

class _PreviewPlaceholder extends StatelessWidget {
  const _PreviewPlaceholder({required this.clip, required this.holdOriginal});
  final TimelineClip? clip;
  final bool holdOriginal;

  @override
  Widget build(BuildContext context) {
    if (clip == null) {
      return const Center(
        child: Icon(Icons.movie_creation_outlined, color: KadrColors.textMuted, size: 36),
      );
    }

    final adjust = holdOriginal ? const ColorAdjust() : clip!.colorGrade.adjust;
    final brightnessBoost = (adjust.exposure * 0.12 + adjust.brightness * 0.1).clamp(-0.35, 0.35);

    return Transform.translate(
      offset: Offset(clip!.transform.x, clip!.transform.y),
      child: Transform.rotate(
        angle: clip!.transform.rotationDeg * math.pi / 180,
        child: Transform.scale(
          scaleX: clip!.transform.scale * (clip!.transform.mirrorX ? -1 : 1),
          scaleY: clip!.transform.scale * (clip!.transform.flipY ? -1 : 1),
          child: Opacity(
            opacity: clip!.transform.opacity.clamp(0.0, 1.0),
            child: Container(
              decoration: BoxDecoration(
                gradient: LinearGradient(
                  begin: Alignment.topCenter,
                  end: Alignment.bottomCenter,
                  colors: [
                    Color.lerp(const Color(0xFF23303D), Colors.white, math.max(0, brightnessBoost))!,
                    Color.lerp(const Color(0xFF14181E), Colors.black, math.max(0, -brightnessBoost))!,
                  ],
                ),
              ),
              child: Center(
                child: clip!.kind == ClipKind.text
                    ? Text(
                        clip!.textStyle.text,
                        textAlign: TextAlign.center,
                        style: TextStyle(
                          color: Color(clip!.textStyle.color),
                          fontSize: (clip!.textStyle.fontSize * 0.55).clamp(14.0, 48.0).toDouble(),
                          letterSpacing: clip!.textStyle.letterSpacing,
                          height: clip!.textStyle.lineHeight,
                          fontWeight: FontWeight.w700,
                          shadows: clip!.textStyle.shadowEnabled
                              ? const [Shadow(blurRadius: 8, offset: Offset(0, 3), color: Colors.black87)]
                              : null,
                        ),
                      )
                    : Column(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          Icon(
                            clip!.autoCutout ? Icons.person_outline : Icons.videocam_outlined,
                            color: KadrColors.textSecondary,
                            size: 28,
                          ),
                          const SizedBox(height: 6),
                          Text(
                            clip!.label,
                            style: const TextStyle(color: KadrColors.textSecondary, fontSize: 12),
                          ),
                        ],
                      ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class _MaskGuidePainter extends CustomPainter {
  const _MaskGuidePainter({required this.mask});
  final MaskConfig mask;

  @override
  void paint(Canvas canvas, Size size) {
    final center = Offset(mask.centerX * size.width, mask.centerY * size.height);
    final rx = mask.scaleX * size.width * 0.45;
    final ry = mask.scaleY * size.height * 0.45;

    // Build inner cutout path
    final inner = Path();
    canvas.save();
    canvas.translate(center.dx, center.dy);
    canvas.rotate(mask.rotationDeg * math.pi / 180);

    switch (mask.shape) {
      case MaskShape.linear:
        inner.addRect(Rect.fromLTWH(-size.width, 0, size.width * 2, size.height * 2));
      case MaskShape.mirror:
        inner.addRect(Rect.fromCenter(center: Offset.zero, width: size.width * 2, height: ry));
      case MaskShape.radial:
        inner.addOval(Rect.fromCenter(center: Offset.zero, width: rx * 2, height: ry * 2));
      case MaskShape.rect:
      case MaskShape.heart:
      case MaskShape.star:
        inner.addRect(Rect.fromCenter(center: Offset.zero, width: rx * 2, height: ry * 2));
      case MaskShape.none:
        break;
    }

    // Semi-transparent dark scrim outside the mask region
    final scrimPath = Path()
      ..fillType = PathFillType.evenOdd
      ..addRect(Rect.fromCenter(center: Offset.zero, width: size.width * 3, height: size.height * 3))
      ..addPath(inner, Offset.zero);
    canvas.drawPath(scrimPath, Paint()..color = Colors.black.withOpacity(0.55));

    // Thin contour guide
    final paint = Paint()
      ..color = KadrColors.accentYellow
      ..style = PaintingStyle.stroke
      ..strokeWidth = 1.6;
    canvas.drawPath(inner, paint);

    // Center handle dot
    canvas.drawCircle(Offset.zero, 4, Paint()..color = KadrColors.accentYellow);
    canvas.restore();
  }

  @override
  bool shouldRepaint(covariant _MaskGuidePainter oldDelegate) =>
      oldDelegate.mask != mask;
}

const List<double> _identityColorMatrix = <double>[
  1, 0, 0, 0, 0,
  0, 1, 0, 0, 0,
  0, 0, 1, 0, 0,
  0, 0, 0, 1, 0,
];

/// Builds a 4x5 RGBA color matrix matching `ColorAdjust` for live preview feedback
/// on the hardware video `Texture` surface (exposure, brightness, contrast, Rec.709
/// saturation, temperature, tint, and fade black-lift).
List<double> _buildAdjustColorMatrix(ColorAdjust a) {
  final expGain = math.pow(2.0, a.exposure.clamp(-2.0, 2.0)).toDouble();
  final contrast = (1.0 + a.contrast * 0.65).clamp(0.25, 2.2);
  final brightOffset = a.brightness * 64.0;
  final fadeLift = a.fade.clamp(0.0, 1.0) * 45.0;
  final cOffset = (1.0 - contrast) * 127.5 + brightOffset + fadeLift;

  // Rec.709 saturation blend matrix
  final sat = (1.0 + a.saturation + a.vibrance * 0.45).clamp(0.0, 2.5);
  const rw = 0.2126;
  const gw = 0.7152;
  const bw = 0.0722;
  final sr = (1.0 - sat) * rw;
  final sg = (1.0 - sat) * gw;
  final sb = (1.0 - sat) * bw;

  // Temperature (warm = +R / -B) & Tint (+magenta = +R,+B / -G)
  final rGain = (1.0 + a.temperature * 0.18 + a.tint * 0.08).clamp(0.5, 1.6);
  final gGain = (1.0 - a.tint * 0.14).clamp(0.5, 1.6);
  final bGain = (1.0 - a.temperature * 0.18 + a.tint * 0.08).clamp(0.5, 1.6);

  final rs = expGain * contrast * rGain;
  final gs = expGain * contrast * gGain;
  final bs = expGain * contrast * bGain;

  return <double>[
    (sr + sat) * rs, sg * rs, sb * rs, 0, cOffset,
    sr * gs, (sg + sat) * gs, sb * gs, 0, cOffset,
    sr * bs, sg * bs, (sb + sat) * bs, 0, cOffset,
    0, 0, 0, 1, 0,
  ];
}
