import 'dart:ui' show FontFeature;

import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/bridge.dart';
import '../../core/models.dart';
import '../../core/theme.dart';

/// Export modal bottom sheet: 720p/1080p/2K/4K, 24/25/30/50/60 FPS,
/// H.264/H.265, manual Mbps slider with live estimated MB, real progress bar,
/// ETA, and safe cancel.
class ExportSheet extends ConsumerStatefulWidget {
  const ExportSheet({super.key});

  @override
  ConsumerState<ExportSheet> createState() => _ExportSheetState();
}

class _ExportSheetState extends ConsumerState<ExportSheet> {
  ExportSettings _settings = const ExportSettings();

  static const List<int> _fpsOptions = [24, 25, 30, 50, 60];

  @override
  Widget build(BuildContext context) {
    final snap = ref.watch(currentSnapshotProvider);
    final strings = ref.watch(stringsProvider);
    final bridge = ref.read(engineBridgeProvider);
    final progress = snap.exportProgress;
    final estMb = _settings.estimateSizeMb(snap.totalDurationUs);

    return SafeArea(
      child: Padding(
        padding: const EdgeInsets.fromLTRB(18, 12, 18, 20),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Center(
              child: Container(
                width: 36,
                height: 4,
                margin: const EdgeInsets.only(bottom: 14),
                decoration: BoxDecoration(
                  color: KadrColors.border,
                  borderRadius: BorderRadius.circular(2),
                ),
              ),
            ),
            Row(
              children: [
                Text(strings.exportTitle, style: const TextStyle(fontSize: 18, fontWeight: FontWeight.w700)),
                const Spacer(),
                Container(
                  padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 3),
                  decoration: BoxDecoration(
                    color: KadrColors.success.withOpacity(0.16),
                    borderRadius: BorderRadius.circular(KadrSpacing.radiusPill),
                  ),
                  child: Text(
                    strings.noWatermark,
                    style: const TextStyle(color: KadrColors.success, fontSize: 10.5, fontWeight: FontWeight.w600),
                  ),
                ),
              ],
            ),
            const SizedBox(height: 16),
            // Resolution
            Text(strings.resolution, style: const TextStyle(color: KadrColors.textSecondary, fontSize: 12)),
            const SizedBox(height: 6),
            Row(
              children: ExportResolution.values.map((r) {
                final active = _settings.resolution == r;
                return Expanded(
                  child: Padding(
                    padding: const EdgeInsets.symmetric(horizontal: 3),
                    child: ChoiceChip(
                      label: Text(r.label, style: const TextStyle(fontSize: 12, fontWeight: FontWeight.w600)),
                      selected: active,
                      selectedColor: KadrColors.accentYellow,
                      labelStyle: TextStyle(color: active ? KadrColors.canvas : KadrColors.textPrimary),
                      onSelected: progress.running
                          ? null
                          : (_) => setState(() => _settings = _settings.copyWith(resolution: r)),
                    ),
                  ),
                );
              }).toList(),
            ),
            const SizedBox(height: 12),
            // FPS
            Text(strings.fpsLabel, style: const TextStyle(color: KadrColors.textSecondary, fontSize: 12)),
            const SizedBox(height: 6),
            Row(
              children: _fpsOptions.map((fps) {
                final active = _settings.fps == fps;
                return Expanded(
                  child: Padding(
                    padding: const EdgeInsets.symmetric(horizontal: 2),
                    child: ChoiceChip(
                      label: Text('$fps', style: const TextStyle(fontSize: 12, fontWeight: FontWeight.w600)),
                      selected: active,
                      selectedColor: KadrColors.accentYellow,
                      labelStyle: TextStyle(color: active ? KadrColors.canvas : KadrColors.textPrimary),
                      onSelected: progress.running
                          ? null
                          : (_) => setState(() => _settings = _settings.copyWith(fps: fps)),
                    ),
                  ),
                );
              }).toList(),
            ),
            const SizedBox(height: 12),
            // Codec
            Row(
              children: [
                Text(strings.codec, style: const TextStyle(color: KadrColors.textSecondary, fontSize: 12)),
                const Spacer(),
                for (final codec in ExportCodec.values)
                  Padding(
                    padding: const EdgeInsets.only(left: 6),
                    child: ChoiceChip(
                      label: Text(codec == ExportCodec.h264 ? 'H.264' : 'H.265 / HEVC', style: const TextStyle(fontSize: 11.5)),
                      selected: _settings.codec == codec,
                      selectedColor: KadrColors.accentCyan,
                      labelStyle: TextStyle(
                        color: _settings.codec == codec ? KadrColors.canvas : KadrColors.textPrimary,
                      ),
                      onSelected: progress.running
                          ? null
                          : (_) => setState(() => _settings = _settings.copyWith(codec: codec)),
                    ),
                  ),
              ],
            ),
            const SizedBox(height: 12),
            // Bitrate Mbps slider
            Row(
              children: [
                Text(strings.bitrate, style: const TextStyle(color: KadrColors.textSecondary, fontSize: 12)),
                const Spacer(),
                Text(
                  '${_settings.videoBitrateMbps.toStringAsFixed(0)} Mbps',
                  style: const TextStyle(fontWeight: FontWeight.w700, fontSize: 13),
                ),
              ],
            ),
            Slider(
              min: 4,
              max: 100,
              divisions: 96,
              value: _settings.videoBitrateMbps.clamp(4.0, 100.0).toDouble(),
              onChanged: progress.running
                  ? null
                  : (v) => setState(() => _settings = _settings.copyWith(videoBitrateMbps: v)),
            ),
            // Estimated file size
            Container(
              padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
              decoration: BoxDecoration(
                color: KadrColors.card,
                borderRadius: BorderRadius.circular(KadrSpacing.radiusMd),
              ),
              child: Row(
                children: [
                  Text(strings.estSize, style: const TextStyle(color: KadrColors.textSecondary, fontSize: 12)),
                  const Spacer(),
                  Text(
                    '~${estMb.toStringAsFixed(1)} MB',
                    style: const TextStyle(
                      color: KadrColors.accentYellow,
                      fontSize: 14,
                      fontWeight: FontWeight.w700,
                      fontFeatures: [FontFeature.tabularFigures()],
                    ),
                  ),
                ],
              ),
            ),
            const SizedBox(height: 14),
            if (progress.running || progress.completed || progress.cancelled) ...[
              LinearProgressIndicator(
                value: progress.fraction.clamp(0.0, 1.0),
                minHeight: 7,
                backgroundColor: KadrColors.card,
                color: progress.completed ? KadrColors.success : KadrColors.accentYellow,
                borderRadius: BorderRadius.circular(4),
              ),
              const SizedBox(height: 6),
              Row(
                children: [
                  Text(
                    progress.completed
                        ? strings.exportDone
                        : (progress.cancelled
                            ? strings.exportCancelled
                            : '${(progress.fraction * 100).round()}% · ${progress.framesDone}/${progress.totalFrames}'),
                    style: const TextStyle(color: KadrColors.textSecondary, fontSize: 11.5),
                  ),
                  const Spacer(),
                  if (progress.running)
                    Text(
                      '${strings.eta}: ${progress.etaSeconds}s',
                      style: const TextStyle(color: KadrColors.accentCyan, fontSize: 11.5),
                    ),
                ],
              ),
              const SizedBox(height: 12),
            ],
            if (progress.running)
              OutlinedButton(
                style: OutlinedButton.styleFrom(
                  foregroundColor: KadrColors.danger,
                  side: const BorderSide(color: KadrColors.danger),
                  padding: const EdgeInsets.symmetric(vertical: 13),
                ),
                onPressed: bridge.cancelExport,
                child: Text(strings.cancel, style: const TextStyle(fontWeight: FontWeight.w700)),
              )
            else
              FilledButton(
                style: FilledButton.styleFrom(
                  backgroundColor: KadrColors.accentYellow,
                  foregroundColor: KadrColors.canvas,
                  padding: const EdgeInsets.symmetric(vertical: 14),
                ),
                onPressed: () {
                  bridge.resetExportProgress();
                  bridge.startExport(
                    _settings.copyWith(
                      outputPath: 'kadr_${snap.activeProjectId}_${_settings.resolution.label}.mp4',
                    ),
                  );
                },
                child: Text(strings.startExport, style: const TextStyle(fontWeight: FontWeight.w700, fontSize: 15)),
              ),
          ],
        ),
      ),
    );
  }
}
