import 'package:file_picker/file_picker.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/bridge.dart';
import '../../core/models.dart';
import '../../core/theme.dart';
import '../editor/editor_screen.dart';

/// On-device AI Auto-Montage sheet reachable from both ProjectsScreen and EditorScreen.
/// Supports picking clips/music (or reusing project media), 5 presets, target duration,
/// custom toggles/sliders, staged progress with Cancel, Re-roll, and Open on Timeline.
class AutoMontageSheet extends ConsumerStatefulWidget {
  const AutoMontageSheet({
    super.key,
    this.openEditorOnFinish = false,
  });

  final bool openEditorOnFinish;

  @override
  ConsumerState<AutoMontageSheet> createState() => _AutoMontageSheetState();
}

class _AutoMontageSheetState extends ConsumerState<AutoMontageSheet> {
  AutoMontageRequest _request = const AutoMontageRequest();

  static const List<({int us, String label})> _durationOptions = [
    (us: 15000000, label: '15s'),
    (us: 30000000, label: '30s'),
    (us: 60000000, label: '60s'),
    (us: 0, label: 'Auto'),
  ];

  void _selectStyle(AutoMontagePresetMeta meta) {
    setState(() {
      _request = _request.copyWith(
        style: meta.style,
        cutPace: meta.cutPace,
        transitionFrequency: meta.transitionFrequency,
        autoColorBalance: meta.autoColorBalance,
        autoSpeedRamp: meta.autoSpeedRamp,
        trimSilence: meta.trimSilence,
        autoSubtitles: meta.autoSubtitles,
      );
    });
  }

  Future<void> _pickClips() async {
    final res = await FilePicker.platform.pickFiles(
      type: FileType.video,
      allowMultiple: true,
    );
    if (res == null || res.files.isEmpty || !mounted) return;
    final paths = res.files
        .map((f) => f.path ?? f.name)
        .where((p) => p.isNotEmpty)
        .toList();
    if (paths.isEmpty) return;
    setState(() {
      _request = _request.copyWith(mediaPaths: paths);
    });
  }

  Future<void> _pickMusic() async {
    final res = await FilePicker.platform.pickFiles(type: FileType.audio);
    if (res == null || res.files.isEmpty || !mounted) return;
    final path = res.files.first.path ?? res.files.first.name;
    setState(() {
      _request = _request.copyWith(musicPath: path);
    });
  }

  @override
  Widget build(BuildContext context) {
    final snap = ref.watch(currentSnapshotProvider);
    final strings = ref.watch(stringsProvider);
    final bridge = ref.read(engineBridgeProvider);
    final haptics = ref.read(hapticsProvider);
    final progress = snap.autoMontageProgress;

    final mediaLabel = _request.mediaPaths.isNotEmpty
        ? '${_request.mediaPaths.length} clips'
        : '${strings.usingProjectMedia} (${snap.mainClips.length})';
    final musicLabel = _request.musicPath != null
        ? _request.musicPath!.split(RegExp(r'[/\\]')).last
        : strings.usingProjectMusic;

    return SafeArea(
      child: DraggableScrollableSheet(
        expand: false,
        initialChildSize: 0.78,
        maxChildSize: 0.94,
        minChildSize: 0.5,
        builder: (context, scrollController) {
          return Padding(
            padding: const EdgeInsets.fromLTRB(16, 10, 16, 16),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Center(
                  child: Container(
                    width: 36,
                    height: 4,
                    margin: const EdgeInsets.only(bottom: 12),
                    decoration: BoxDecoration(
                      color: KadrColors.border,
                      borderRadius: BorderRadius.circular(2),
                    ),
                  ),
                ),
                Row(
                  children: [
                    const Icon(Icons.auto_awesome_rounded, color: KadrColors.accentYellow, size: 22),
                    const SizedBox(width: 8),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            strings.autoMontage,
                            style: const TextStyle(fontSize: 18, fontWeight: FontWeight.w700),
                          ),
                          Text(
                            strings.autoMontageSub,
                            style: const TextStyle(color: KadrColors.textSecondary, fontSize: 11.5),
                          ),
                        ],
                      ),
                    ),
                    IconButton(
                      onPressed: () => Navigator.of(context).maybePop(),
                      icon: const Icon(Icons.close_rounded, color: KadrColors.textSecondary),
                    ),
                  ],
                ),
                const SizedBox(height: 12),
                Expanded(
                  child: ListView(
                    controller: scrollController,
                    children: [
                      // Source media & music row
                      Row(
                        children: [
                          Expanded(
                            child: OutlinedButton.icon(
                              style: OutlinedButton.styleFrom(
                                foregroundColor: KadrColors.textPrimary,
                                side: const BorderSide(color: KadrColors.border),
                                padding: const EdgeInsets.symmetric(vertical: 10, horizontal: 10),
                              ),
                              onPressed: progress.running ? null : _pickClips,
                              icon: const Icon(Icons.video_library_outlined, size: 17, color: KadrColors.accentYellow),
                              label: Text(
                                mediaLabel,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: const TextStyle(fontSize: 11.5),
                              ),
                            ),
                          ),
                          const SizedBox(width: 8),
                          Expanded(
                            child: OutlinedButton.icon(
                              style: OutlinedButton.styleFrom(
                                foregroundColor: KadrColors.textPrimary,
                                side: const BorderSide(color: KadrColors.border),
                                padding: const EdgeInsets.symmetric(vertical: 10, horizontal: 10),
                              ),
                              onPressed: progress.running ? null : _pickMusic,
                              icon: const Icon(Icons.music_note_rounded, size: 17, color: KadrColors.accentCyan),
                              label: Text(
                                musicLabel,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: const TextStyle(fontSize: 11.5),
                              ),
                            ),
                          ),
                        ],
                      ),
                      const SizedBox(height: 14),
                      // 5 style preset cards
                      SizedBox(
                        height: 90,
                        child: ListView.separated(
                          scrollDirection: Axis.horizontal,
                          itemCount: kAutoMontagePresets.length,
                          separatorBuilder: (_, __) => const SizedBox(width: 8),
                          itemBuilder: (context, index) {
                            final meta = kAutoMontagePresets[index];
                            final selected = _request.style == meta.style;
                            return GestureDetector(
                              onTap: progress.running ? null : () => _selectStyle(meta),
                              child: Container(
                                width: 142,
                                padding: const EdgeInsets.all(10),
                                decoration: BoxDecoration(
                                  color: selected ? KadrColors.cardElevated : KadrColors.card,
                                  borderRadius: BorderRadius.circular(KadrSpacing.radiusMd),
                                  border: Border.all(
                                    color: selected ? KadrColors.accentYellow : KadrColors.divider,
                                    width: selected ? 1.8 : 1.0,
                                  ),
                                ),
                                child: Column(
                                  crossAxisAlignment: CrossAxisAlignment.start,
                                  mainAxisAlignment: MainAxisAlignment.center,
                                  children: [
                                    Text(
                                      strings.isRu ? meta.nameRu : meta.nameEn,
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                      style: TextStyle(
                                        color: selected ? KadrColors.accentYellow : KadrColors.textPrimary,
                                        fontSize: 12.5,
                                        fontWeight: FontWeight.w700,
                                      ),
                                    ),
                                    const SizedBox(height: 4),
                                    Text(
                                      strings.isRu ? meta.descRu : meta.descEn,
                                      maxLines: 2,
                                      overflow: TextOverflow.ellipsis,
                                      style: const TextStyle(color: KadrColors.textSecondary, fontSize: 10),
                                    ),
                                  ],
                                ),
                              ),
                            );
                          },
                        ),
                      ),
                      const SizedBox(height: 14),
                      // Target duration chips
                      Text(
                        strings.targetDuration,
                        style: const TextStyle(color: KadrColors.textSecondary, fontSize: 12, fontWeight: FontWeight.w600),
                      ),
                      const SizedBox(height: 6),
                      Row(
                        children: _durationOptions.map((opt) {
                          final active = _request.targetDurationUs == opt.us;
                          final label = opt.us == 0 ? strings.durationAuto : opt.label;
                          return Expanded(
                            child: Padding(
                              padding: const EdgeInsets.symmetric(horizontal: 3),
                              child: ChoiceChip(
                                label: Text(label, style: const TextStyle(fontSize: 12, fontWeight: FontWeight.w600)),
                                selected: active,
                                selectedColor: KadrColors.accentYellow,
                                labelStyle: TextStyle(color: active ? KadrColors.canvas : KadrColors.textPrimary),
                                onSelected: progress.running
                                    ? null
                                    : (_) => setState(() => _request = _request.copyWith(targetDurationUs: opt.us)),
                              ),
                            ),
                          );
                        }).toList(),
                      ),
                      const SizedBox(height: 12),
                      // Custom sliders
                      _SliderRow(
                        label: strings.cutPace,
                        value: _request.cutPace,
                        onChanged: progress.running
                            ? null
                            : (v) => setState(() => _request = _request.copyWith(
                                  style: AutoMontageStyleKind.custom,
                                  cutPace: v,
                                )),
                      ),
                      _SliderRow(
                        label: strings.transitionFreq,
                        value: _request.transitionFrequency,
                        onChanged: progress.running
                            ? null
                            : (v) => setState(() => _request = _request.copyWith(
                                  style: AutoMontageStyleKind.custom,
                                  transitionFrequency: v,
                                )),
                      ),
                      const SizedBox(height: 6),
                      Wrap(
                        spacing: 6,
                        runSpacing: 6,
                        children: [
                          FilterChip(
                            label: Text(strings.autoColor, style: const TextStyle(fontSize: 11.5)),
                            selected: _request.autoColorBalance,
                            onSelected: progress.running
                                ? null
                                : (v) => setState(() => _request = _request.copyWith(autoColorBalance: v)),
                          ),
                          FilterChip(
                            label: Text(strings.autoSpeedRamp, style: const TextStyle(fontSize: 11.5)),
                            selected: _request.autoSpeedRamp,
                            onSelected: progress.running
                                ? null
                                : (v) => setState(() => _request = _request.copyWith(autoSpeedRamp: v)),
                          ),
                          FilterChip(
                            label: Text(strings.trimSilence, style: const TextStyle(fontSize: 11.5)),
                            selected: _request.trimSilence,
                            onSelected: progress.running
                                ? null
                                : (v) => setState(() => _request = _request.copyWith(trimSilence: v)),
                          ),
                          FilterChip(
                            label: Text(strings.addAutoSubtitles, style: const TextStyle(fontSize: 11.5)),
                            selected: _request.autoSubtitles,
                            onSelected: progress.running
                                ? null
                                : (v) => setState(() => _request = _request.copyWith(autoSubtitles: v)),
                          ),
                        ],
                      ),
                      const SizedBox(height: 14),
                      // Progress or success summary
                      if (progress.running) ...[
                        LinearProgressIndicator(
                          value: progress.fraction.clamp(0.0, 1.0).toDouble(),
                          minHeight: 7,
                          backgroundColor: KadrColors.card,
                          color: KadrColors.accentYellow,
                          borderRadius: BorderRadius.circular(4),
                        ),
                        const SizedBox(height: 6),
                        Text(
                          '${strings.autoMontageStageLabel(progress.stage)} ${(progress.fraction * 100).round()}%',
                          style: const TextStyle(color: KadrColors.accentCyan, fontSize: 12, fontWeight: FontWeight.w600),
                        ),
                      ] else if (progress.completed) ...[
                        Container(
                          padding: const EdgeInsets.all(12),
                          decoration: BoxDecoration(
                            color: KadrColors.card,
                            borderRadius: BorderRadius.circular(KadrSpacing.radiusMd),
                            border: Border.all(color: KadrColors.success.withOpacity(0.5)),
                          ),
                          child: Row(
                            children: [
                              const Icon(Icons.check_circle_rounded, color: KadrColors.success, size: 22),
                              const SizedBox(width: 10),
                              Expanded(
                                child: Text(
                                  '${strings.autoMontageReady}: ${progress.clipCount} clips · ${progress.beatCount} beats · seed #${progress.lastSeed}',
                                  style: const TextStyle(fontSize: 12.5, fontWeight: FontWeight.w600),
                                ),
                              ),
                            ],
                          ),
                        ),
                      ] else if (progress.cancelled) ...[
                        Text(
                          strings.autoMontageCancelled,
                          style: const TextStyle(color: KadrColors.textSecondary, fontSize: 12),
                        ),
                      ],
                    ],
                  ),
                ),
                const SizedBox(height: 10),
                if (progress.running)
                  OutlinedButton(
                    style: OutlinedButton.styleFrom(
                      foregroundColor: KadrColors.danger,
                      side: const BorderSide(color: KadrColors.danger),
                      padding: const EdgeInsets.symmetric(vertical: 13),
                    ),
                    onPressed: bridge.cancelAutoMontage,
                    child: Text(strings.cancel, style: const TextStyle(fontWeight: FontWeight.w700)),
                  )
                else if (progress.completed)
                  Row(
                    children: [
                      Expanded(
                        child: OutlinedButton.icon(
                          style: OutlinedButton.styleFrom(
                            foregroundColor: KadrColors.accentCyan,
                            side: const BorderSide(color: KadrColors.accentCyan),
                            padding: const EdgeInsets.symmetric(vertical: 13),
                          ),
                          onPressed: () {
                            haptics.lightTick();
                            bridge.rerollAutoMontage();
                          },
                          icon: const Icon(Icons.casino_outlined, size: 18),
                          label: Text(
                            strings.rerollCut,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: const TextStyle(fontSize: 12, fontWeight: FontWeight.w700),
                          ),
                        ),
                      ),
                      const SizedBox(width: 8),
                      Expanded(
                        child: FilledButton(
                          style: FilledButton.styleFrom(
                            backgroundColor: KadrColors.accentYellow,
                            foregroundColor: KadrColors.canvas,
                            padding: const EdgeInsets.symmetric(vertical: 13),
                          ),
                          onPressed: () {
                            final nav = Navigator.of(context);
                            nav.pop();
                            if (widget.openEditorOnFinish) {
                              nav.push(
                                MaterialPageRoute<void>(builder: (_) => const EditorScreen()),
                              );
                            }
                          },
                          child: Text(
                            strings.openOnTimeline,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: const TextStyle(fontSize: 12, fontWeight: FontWeight.w700),
                          ),
                        ),
                      ),
                    ],
                  )
                else
                  FilledButton.icon(
                    style: FilledButton.styleFrom(
                      backgroundColor: KadrColors.accentYellow,
                      foregroundColor: KadrColors.canvas,
                      padding: const EdgeInsets.symmetric(vertical: 14),
                    ),
                    onPressed: () {
                      haptics.actionConfirm();
                      bridge.runAutoMontage(_request);
                    },
                    icon: const Icon(Icons.auto_awesome_rounded, size: 18),
                    label: Text(
                      strings.buildCut,
                      style: const TextStyle(fontSize: 15, fontWeight: FontWeight.w700),
                    ),
                  ),
              ],
            ),
          );
        },
      ),
    );
  }
}

class _SliderRow extends StatelessWidget {
  const _SliderRow({
    required this.label,
    required this.value,
    required this.onChanged,
  });

  final String label;
  final double value;
  final ValueChanged<double>? onChanged;

  @override
  Widget build(BuildContext context) {
    return SizedBox(
      height: 36,
      child: Row(
        children: [
          SizedBox(
            width: 112,
            child: Text(label, style: const TextStyle(color: KadrColors.textSecondary, fontSize: 12)),
          ),
          Expanded(
            child: Slider(
              min: 0.0,
              max: 1.0,
              value: value.clamp(0.0, 1.0).toDouble(),
              onChanged: onChanged,
            ),
          ),
          SizedBox(
            width: 36,
            child: Text(
              '${(value * 100).round()}%',
              textAlign: TextAlign.right,
              style: const TextStyle(fontSize: 11, fontFeatures: [FontFeature.tabularFigures()]),
            ),
          ),
        ],
      ),
    );
  }
}
