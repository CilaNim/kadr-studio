import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:file_picker/file_picker.dart';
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
                                final displayClip = activeVideo ?? selected;
                                final colorMatrix = holdOriginal || displayClip == null
                                    ? _identityColorMatrix
                                    : _buildCompositeColorMatrix(displayClip.colorGrade);

                                Widget stageContent;
                                if (snap.previewTextureId != null && activeVideo != null) {
                                  final videoClip = activeVideo;
                                  stageContent = ValueListenableBuilder<bool>(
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
                                                colorFilter: ColorFilter.matrix(colorMatrix),
                                                child: Texture(textureId: snap.previewTextureId!),
                                              ),
                                            ),
                                          ),
                                        ),
                                      );
                                    },
                                  );
                                } else {
                                  stageContent = ColorFiltered(
                                    colorFilter: ColorFilter.matrix(colorMatrix),
                                    child: _PreviewPlaceholder(
                                      clip: displayClip,
                                      holdOriginal: holdOriginal,
                                    ),
                                  );
                                }

                                // Live Mask visual clipping (Linear/Mirror/Radial/Rect/Heart/Star + invert)
                                if (displayClip != null &&
                                    displayClip.mask.shape != MaskShape.none &&
                                    !holdOriginal) {
                                  stageContent = ClipPath(
                                    clipper: _MaskShapeClipper(mask: displayClip.mask),
                                    child: stageContent,
                                  );
                                }

                                // Live FX + Transition preview
                                if (displayClip != null && !holdOriginal) {
                                  stageContent = _applyLiveFxAndTransition(
                                    child: stageContent,
                                    clip: displayClip,
                                    playheadUs: snap.playheadUs,
                                    frameSize: frameSize,
                                  );
                                }

                                return stageContent;
                              },
                            ),
                            // Aspect-ratio-aware Vignette & Film Grain live overlay
                            if (!holdOriginal && selected != null)
                              IgnorePointer(
                                child: CustomPaint(
                                  painter: _VignetteGrainPainter(
                                    vignette: selected.colorGrade.adjust.vignette,
                                    grain: selected.colorGrade.adjust.grain,
                                    fx: selected.fx,
                                    fxIntensity: selected.fxIntensity,
                                    playheadUs: snap.playheadUs,
                                  ),
                                ),
                              ),
                            // Active Text & Sticker overlay clips at current playhead
                            ..._buildActiveOverlays(snap),
                            // Missing source media overlay with one-tap Replace
                            if (selected != null && selected.mediaMissing)
                              Container(
                                color: Colors.black.withOpacity(0.76),
                                padding: const EdgeInsets.all(16),
                                child: Center(
                                  child: Column(
                                    mainAxisSize: MainAxisSize.min,
                                    children: [
                                      const Icon(Icons.broken_image_outlined, color: KadrColors.accentYellow, size: 34),
                                      const SizedBox(height: 8),
                                      Text(
                                        strings.missingFileTitle,
                                        style: const TextStyle(fontWeight: FontWeight.w700, fontSize: 14),
                                      ),
                                      const SizedBox(height: 4),
                                      Text(
                                        strings.missingFileSub,
                                        textAlign: TextAlign.center,
                                        style: const TextStyle(color: KadrColors.textSecondary, fontSize: 11.5),
                                      ),
                                      const SizedBox(height: 12),
                                      FilledButton.icon(
                                        style: FilledButton.styleFrom(
                                          backgroundColor: KadrColors.accentYellow,
                                          foregroundColor: KadrColors.canvas,
                                        ),
                                        onPressed: () async {
                                          final res = await FilePicker.platform.pickFiles(type: FileType.media);
                                          if (res == null || res.files.isEmpty) return;
                                          final f = res.files.first;
                                          await bridge.replaceSelectedMedia(f.path ?? f.name, f.name);
                                          await bridge.checkMissingMedia();
                                        },
                                        icon: const Icon(Icons.swap_horiz_rounded, size: 17),
                                        label: Text(strings.replace, style: const TextStyle(fontWeight: FontWeight.w700)),
                                      ),
                                    ],
                                  ),
                                ),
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

/// Builds a live 4x5 RGBA color matrix combining Adjust (13 params),
/// active LUT preset tint, RGB Curves tonal lift/contrast, and 8-ch HSL aggregate tint.
List<double> _buildCompositeColorMatrix(ColorGrade grade) {
  final a = grade.adjust;
  final expGain = math.pow(2.0, a.exposure.clamp(-2.0, 2.0)).toDouble();

  // Piecewise-linear sampler across any sorted curve (works for 2+ points including endpoint drags).
  double sampleCurve(List<CurvePoint> pts, double x) {
    if (pts.isEmpty) return x;
    if (pts.length == 1) return pts.first.y.clamp(0.0, 1.0);
    if (x <= pts.first.x) return pts.first.y.clamp(0.0, 1.0);
    if (x >= pts.last.x) return pts.last.y.clamp(0.0, 1.0);
    for (int i = 0; i < pts.length - 1; i++) {
      final p0 = pts[i];
      final p1 = pts[i + 1];
      if (x >= p0.x && x <= p1.x) {
        final span = math.max(1e-5, p1.x - p0.x);
        final t = (x - p0.x) / span;
        return (p0.y + (p1.y - p0.y) * t).clamp(0.0, 1.0);
      }
    }
    return x;
  }

  // Fit affine approximation (slope, offset in 0..255) to any RGB curve (Master, R, G, B).
  ({double slope, double offset}) fitCurveAffine(List<CurvePoint> pts) {
    if (pts.length < 2) return (slope: 1.0, offset: 0.0);
    final y0 = sampleCurve(pts, 0.0);
    final y25 = sampleCurve(pts, 0.25);
    final y50 = sampleCurve(pts, 0.50);
    final y75 = sampleCurve(pts, 0.75);
    final y100 = sampleCurve(pts, 1.0);
    final fullSlope = y100 - y0;
    final midSlope = (y75 - y25) / 0.5;
    final slope = (fullSlope * 0.55 + midSlope * 0.45).clamp(0.1, 3.0);
    final avgY = (y0 + y25 + y50 + y75 + y100) / 5.0;
    final offset = ((avgY - 0.5 * slope) * 255.0).clamp(-200.0, 200.0);
    return (slope: slope, offset: offset);
  }

  final masterFit = fitCurveAffine(grade.curves.master);
  final redFit = fitCurveAffine(grade.curves.red);
  final greenFit = fitCurveAffine(grade.curves.green);
  final blueFit = fitCurveAffine(grade.curves.blue);

  final contrast = (1.0 + a.contrast * 0.65).clamp(0.25, 2.2) * masterFit.slope;
  final brightOffset = a.brightness * 64.0 + a.shadows * 18.0 + a.highlights * 12.0;
  final fadeLift = a.fade.clamp(0.0, 1.0) * 45.0;
  final cOffset = (1.0 - contrast) * 127.5 + brightOffset + fadeLift + masterFit.offset;

  // HSL aggregate saturation & luminance bias
  double hslSatSum = 0.0;
  double hslLumSum = 0.0;
  for (final adj in grade.hsl.channels.values) {
    hslSatSum += adj.saturation;
    hslLumSum += adj.luminance;
  }
  final hslSatBoost = hslSatSum * 0.12;
  final hslLumOffset = hslLumSum * 10.0;

  // LUT preset tint approximation for live preview
  double lutR = 1.0;
  double lutG = 1.0;
  double lutB = 1.0;
  double lutSatMult = 1.0;
  final lutAmt = grade.lut.intensity.clamp(0.0, 1.0);
  switch (grade.lut.presetId) {
    case 'cinematic_01':
      lutR = 1.0 - 0.08 * lutAmt;
      lutG = 1.0;
      lutB = 1.0 + 0.12 * lutAmt;
    case 'vintage_01':
      lutR = 1.0 + 0.12 * lutAmt;
      lutG = 1.0 + 0.04 * lutAmt;
      lutB = 1.0 - 0.14 * lutAmt;
      lutSatMult = 1.0 - 0.25 * lutAmt;
    case 'teal_orange_01':
      lutR = 1.0 + 0.1 * lutAmt;
      lutG = 1.0 + 0.02 * lutAmt;
      lutB = 1.0 + 0.08 * lutAmt;
    case 'bw_film_01':
      lutSatMult = 1.0 - lutAmt;
    case 'warm_portrait_01':
      lutR = 1.0 + 0.14 * lutAmt;
      lutG = 1.0 + 0.03 * lutAmt;
      lutB = 1.0 - 0.1 * lutAmt;
    case 'moody_01':
      lutR = 1.0 - 0.08 * lutAmt;
      lutG = 1.0 - 0.04 * lutAmt;
      lutB = 1.0 + 0.06 * lutAmt;
      lutSatMult = 1.0 - 0.2 * lutAmt;
  }

  final sat = ((1.0 + a.saturation + a.vibrance * 0.45 + hslSatBoost) * lutSatMult)
      .clamp(0.0, 2.5);
  const rw = 0.2126;
  const gw = 0.7152;
  const bw = 0.0722;
  final sr = (1.0 - sat) * rw;
  final sg = (1.0 - sat) * gw;
  final sb = (1.0 - sat) * bw;

  final rGain = (1.0 + a.temperature * 0.18 + a.tint * 0.08) * lutR * redFit.slope;
  final gGain = (1.0 - a.tint * 0.14) * lutG * greenFit.slope;
  final bGain = (1.0 - a.temperature * 0.18 + a.tint * 0.08) * lutB * blueFit.slope;

  final rs = expGain * contrast * rGain.clamp(0.15, 2.8);
  final gs = expGain * contrast * gGain.clamp(0.15, 2.8);
  final bs = expGain * contrast * bGain.clamp(0.15, 2.8);
  final rOffset = cOffset + hslLumOffset + redFit.offset;
  final gOffset = cOffset + hslLumOffset + greenFit.offset;
  final bOffset = cOffset + hslLumOffset + blueFit.offset;

  return <double>[
    (sr + sat) * rs, sg * rs, sb * rs, 0, rOffset,
    sr * gs, (sg + sat) * gs, sb * gs, 0, gOffset,
    sr * bs, sg * bs, (sb + sat) * bs, 0, bOffset,
    0, 0, 0, 1, 0,
  ];
}

Path _buildMaskPath(MaskConfig mask, Size size) {
  final center = Offset(mask.centerX * size.width, mask.centerY * size.height);
  final rx = mask.scaleX * size.width * 0.45;
  final ry = mask.scaleY * size.height * 0.45;

  final local = Path();
  switch (mask.shape) {
    case MaskShape.linear:
      local.addRect(Rect.fromLTWH(-size.width, 0, size.width * 2, size.height * 2));
    case MaskShape.mirror:
      local.addRect(Rect.fromCenter(center: Offset.zero, width: size.width * 2, height: ry));
    case MaskShape.radial:
      local.addOval(Rect.fromCenter(center: Offset.zero, width: rx * 2, height: ry * 2));
    case MaskShape.rect:
      local.addRect(Rect.fromCenter(center: Offset.zero, width: rx * 2, height: ry * 2));
    case MaskShape.heart:
      final w = rx * 1.1;
      final h = ry * 1.1;
      local.moveTo(0, h * 0.72);
      local.cubicTo(-w * 1.2, h * 0.1, -w * 0.9, -h * 0.85, 0, -h * 0.25);
      local.cubicTo(w * 0.9, -h * 0.85, w * 1.2, h * 0.1, 0, h * 0.72);
      local.close();
    case MaskShape.star:
      const spikes = 5;
      final outerR = math.max(rx, ry);
      final innerR = outerR * 0.46;
      for (int i = 0; i < spikes * 2; i++) {
        final r = i.isEven ? outerR : innerR;
        final angle = -math.pi / 2 + i * math.pi / spikes;
        final pt = Offset(math.cos(angle) * r, math.sin(angle) * r);
        if (i == 0) {
          local.moveTo(pt.dx, pt.dy);
        } else {
          local.lineTo(pt.dx, pt.dy);
        }
      }
      local.close();
    case MaskShape.none:
      local.addRect(Offset.zero & size);
  }

  final matrix = Matrix4.identity()
    ..translate(center.dx, center.dy)
    ..rotateZ(mask.rotationDeg * math.pi / 180);
  return local.transform(matrix.storage);
}

class _MaskShapeClipper extends CustomClipper<Path> {
  const _MaskShapeClipper({required this.mask});
  final MaskConfig mask;

  @override
  Path getClip(Size size) {
    final shape = _buildMaskPath(mask, size);
    if (!mask.invert) return shape;
    return Path()
      ..fillType = PathFillType.evenOdd
      ..addRect(Offset.zero & size)
      ..addPath(shape, Offset.zero);
  }

  @override
  bool shouldReclip(covariant _MaskShapeClipper oldClipper) => oldClipper.mask != mask;
}

class _VignetteGrainPainter extends CustomPainter {
  const _VignetteGrainPainter({
    required this.vignette,
    required this.grain,
    required this.fx,
    required this.fxIntensity,
    required this.playheadUs,
  });

  final double vignette;
  final double grain;
  final FxKind fx;
  final double fxIntensity;
  final int playheadUs;

  @override
  void paint(Canvas canvas, Size size) {
    // Aspect-ratio-aware radial Vignette (plus VignettePulse FX)
    final pulse = fx == FxKind.vignettePulse
        ? (0.25 + 0.35 * (0.5 + 0.5 * math.sin(playheadUs / 180000.0))) * fxIntensity
        : 0.0;
    final vig = (vignette + pulse).clamp(0.0, 1.0);
    if (vig > 0.01) {
      final aspect = (size.width / math.max(1.0, size.height)).clamp(0.35, 3.0);
      canvas.save();
      canvas.translate(size.width / 2, size.height / 2);
      canvas.scale(aspect, 1.0);
      final radius = math.max(size.width, size.height) * 0.72;
      final rect = Rect.fromCircle(center: Offset.zero, radius: radius);
      final paint = Paint()
        ..shader = ui.Gradient.radial(
          Offset.zero,
          radius,
          [Colors.transparent, Colors.black.withOpacity((vig * 0.72).clamp(0.0, 0.85))],
          const [0.45, 1.0],
        );
      canvas.drawRect(rect, paint);
      canvas.restore();
    }

    // Midtone-blended subtle Film Grain dots (skip when 0.0)
    final effGrain = math.max(grain, fx == FxKind.filmGrain ? fxIntensity : 0.0);
    if (effGrain > 0.01) {
      final rng = math.Random((playheadUs ~/ 33333) + 17);
      final count = (effGrain * 220).round().clamp(16, 260).toInt();
      final dotPaint = Paint()..strokeWidth = 1.1;
      for (int i = 0; i < count; i++) {
        final light = rng.nextBool();
        dotPaint.color = (light ? Colors.white : Colors.black)
            .withOpacity((effGrain * 0.16).clamp(0.02, 0.2));
        canvas.drawPoints(
          ui.PointMode.points,
          [Offset(rng.nextDouble() * size.width, rng.nextDouble() * size.height)],
          dotPaint,
        );
      }
    }

    // VHS / RetroScanlines horizontal lines
    if (fx == FxKind.vhs || fx == FxKind.retroScanlines) {
      final linePaint = Paint()
        ..color = Colors.black.withOpacity((0.18 * fxIntensity).clamp(0.05, 0.35))
        ..strokeWidth = 1.0;
      for (double y = 0; y < size.height; y += 5) {
        canvas.drawLine(Offset(0, y), Offset(size.width, y), linePaint);
      }
    }

    // Halation subtle warm glow border
    if (fx == FxKind.halation) {
      final glowPaint = Paint()
        ..color = const Color(0xFFFF7A30).withOpacity((0.22 * fxIntensity).clamp(0.04, 0.32))
        ..style = PaintingStyle.stroke
        ..strokeWidth = 16;
      canvas.drawRect(Offset.zero & size, glowPaint);
    }
  }

  @override
  bool shouldRepaint(covariant _VignetteGrainPainter oldDelegate) =>
      oldDelegate.vignette != vignette ||
      oldDelegate.grain != grain ||
      oldDelegate.fx != fx ||
      oldDelegate.fxIntensity != fxIntensity ||
      oldDelegate.playheadUs != playheadUs;
}

Widget _applyLiveFxAndTransition({
  required Widget child,
  required TimelineClip clip,
  required int playheadUs,
  required Size frameSize,
}) {
  Widget out = child;
  final intensity = clip.fxIntensity.clamp(0.0, 1.0);

  // Active FX preview
  switch (clip.fx) {
    case FxKind.blur:
      final sigma = 1.0 + intensity * 6.0;
      out = ImageFiltered(
        imageFilter: ui.ImageFilter.blur(sigmaX: sigma, sigmaY: sigma),
        child: out,
      );
    case FxKind.zoomPulse:
      final scale = 1.0 + 0.08 * intensity * (0.5 + 0.5 * math.sin(playheadUs / 140000.0));
      out = Transform.scale(scale: scale, child: out);
    case FxKind.shake:
      final dx = math.sin(playheadUs / 24000.0) * 6.0 * intensity;
      final dy = math.cos(playheadUs / 19000.0) * 4.0 * intensity;
      out = Transform.translate(offset: Offset(dx, dy), child: out);
    case FxKind.glitch:
    case FxKind.chromaticAberration:
    case FxKind.prismSplit:
      final shift = (clip.fx == FxKind.prismSplit ? 5.0 : 3.0) * intensity;
      out = Stack(
        fit: StackFit.expand,
        children: [
          Transform.translate(
            offset: Offset(-shift, 0),
            child: Opacity(opacity: 0.45, child: out),
          ),
          out,
          Transform.translate(
            offset: Offset(shift, 0),
            child: Opacity(opacity: 0.25, child: out),
          ),
        ],
      );
    case FxKind.flash:
      final alpha = (0.35 * intensity * (0.5 + 0.5 * math.sin(playheadUs / 120000.0))).clamp(0.0, 0.55);
      out = Stack(
        fit: StackFit.expand,
        children: [out, IgnorePointer(child: ColoredBox(color: Colors.white.withOpacity(alpha)))],
      );
    default:
      break;
  }

  // Active Transition preview if playhead is inside [timelineStartUs, timelineStartUs + transitionDurationUs]
  final transDur = math.min(clip.transitionDurationUs, clip.outputDurationUs ~/ 2);
  if (clip.transitionIn != TransitionKind.none &&
      transDur > 0 &&
      playheadUs >= clip.timelineStartUs &&
      playheadUs <= clip.timelineStartUs + transDur) {
    final p = ((playheadUs - clip.timelineStartUs) / transDur).clamp(0.0, 1.0);
    switch (clip.transitionIn) {
      case TransitionKind.dissolve:
        out = Opacity(opacity: p, child: out);
      case TransitionKind.blackFade:
        out = Stack(
          fit: StackFit.expand,
          children: [out, ColoredBox(color: Colors.black.withOpacity(1.0 - p))],
        );
      case TransitionKind.whiteFade:
        out = Stack(
          fit: StackFit.expand,
          children: [out, ColoredBox(color: Colors.white.withOpacity(1.0 - p))],
        );
      case TransitionKind.zoomIn:
      case TransitionKind.crossZoom:
        out = Transform.scale(scale: 0.72 + 0.28 * p, child: Opacity(opacity: p, child: out));
      case TransitionKind.zoomOut:
        out = Transform.scale(scale: 1.32 - 0.32 * p, child: Opacity(opacity: p, child: out));
      case TransitionKind.slide:
        out = Transform.translate(offset: Offset((1.0 - p) * frameSize.width, 0), child: out);
      case TransitionKind.wipe:
      case TransitionKind.radialWipe:
        out = ClipRect(
          child: Align(
            alignment: Alignment.centerLeft,
            widthFactor: p.clamp(0.02, 1.0),
            child: out,
          ),
        );
      case TransitionKind.blur:
        final sigma = (1.0 - p) * 10.0;
        out = ImageFiltered(
          imageFilter: ui.ImageFilter.blur(sigmaX: sigma, sigmaY: sigma),
          child: out,
        );
      case TransitionKind.spin:
        out = Transform.rotate(
          angle: (1.0 - p) * math.pi * 0.45,
          child: Transform.scale(scale: 0.8 + 0.2 * p, child: out),
        );
      case TransitionKind.glitch:
      case TransitionKind.shake:
        out = Transform.translate(
          offset: Offset(math.sin(p * math.pi * 10) * 10 * (1.0 - p), 0),
          child: Opacity(opacity: (0.4 + 0.6 * p).clamp(0.0, 1.0), child: out),
        );
      case TransitionKind.none:
        break;
    }
  }

  return out;
}

List<Widget> _buildActiveOverlays(EngineSnapshot snap) {
  final widgets = <Widget>[];
  for (final clip in snap.overlayClips) {
    if (snap.playheadUs < clip.timelineStartUs || snap.playheadUs >= clip.timelineEndUs) {
      continue;
    }
    if (clip.kind == ClipKind.text) {
      final st = clip.textStyle;
      widgets.add(
        Positioned.fill(
          child: IgnorePointer(
            child: Center(
              child: Transform.translate(
                offset: Offset(clip.transform.x, clip.transform.y + 42),
                child: Container(
                  padding: st.backgroundPill
                      ? const EdgeInsets.symmetric(horizontal: 12, vertical: 6)
                      : EdgeInsets.zero,
                  decoration: st.backgroundPill
                      ? BoxDecoration(
                          color: Color(st.backgroundColor),
                          borderRadius: BorderRadius.circular(8),
                        )
                      : null,
                  child: Text(
                    st.text,
                    textAlign: TextAlign.center,
                    style: TextStyle(
                      color: Color(st.color),
                      fontSize: (st.fontSize * 0.48).clamp(12.0, 34.0).toDouble(),
                      fontWeight: FontWeight.w700,
                      letterSpacing: st.letterSpacing,
                      height: st.lineHeight,
                      shadows: st.shadowEnabled
                          ? const [Shadow(blurRadius: 6, offset: Offset(0, 2), color: Colors.black87)]
                          : null,
                    ),
                  ),
                ),
              ),
            ),
          ),
        ),
      );
    } else if (clip.kind == ClipKind.sticker) {
      widgets.add(
        Positioned.fill(
          child: IgnorePointer(
            child: Center(
              child: Transform.translate(
                offset: Offset(clip.transform.x, clip.transform.y),
                child: Container(
                  padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
                  decoration: BoxDecoration(
                    color: KadrColors.accentYellow.withOpacity(0.9),
                    borderRadius: BorderRadius.circular(8),
                  ),
                  child: Text(
                    clip.label,
                    style: const TextStyle(color: KadrColors.canvas, fontSize: 12, fontWeight: FontWeight.w700),
                  ),
                ),
              ),
            ),
          ),
        ),
      );
    }
  }
  return widgets;
}
