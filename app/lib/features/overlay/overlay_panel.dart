import 'package:file_picker/file_picker.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/bridge.dart';
import '../../core/models.dart';
import '../../core/theme.dart';
import '../ml/ml_models_sheet.dart';
import '../text/font_picker_sheet.dart';

/// Overlay, Mask (with strict gesture isolation), Chroma Key, 11 Blend Modes,
/// 13 Transitions, 12 FX, Text/Fonts/Templates/Stickers/SFX Library,
/// Auto Cutout (Feather/Expand/Invert + Disk Cache), and Whisper Auto Subtitles.
class OverlayPanel extends ConsumerStatefulWidget {
  const OverlayPanel({super.key});

  @override
  ConsumerState<OverlayPanel> createState() => _OverlayPanelState();
}

class _OverlayPanelState extends ConsumerState<OverlayPanel> {
  int _tab = 0;
  StateController<bool>? _maskEditController;
  KadrEngineBridge? _bridge;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) {
        _bridge = ref.read(engineBridgeProvider);
        _bridge?.beginEditSession();
        _maskEditController = ref.read(maskEditActiveProvider.notifier);
        _maskEditController?.state = (_tab == 0);
      }
    });
  }

  @override
  void dispose() {
    _bridge?.commitEditSession();
    // Immediately unlock clip Transform when closing the Overlay panel.
    final controller = _maskEditController;
    if (controller != null) {
      Future.microtask(() {
        if (controller.mounted) {
          controller.state = false;
        }
      });
    }
    super.dispose();
  }

  void _selectTab(int next) {
    setState(() => _tab = next);
    _maskEditController ??= ref.read(maskEditActiveProvider.notifier);
    _maskEditController?.state = (next == 0);
  }

  void _openModelsSheet() {
    showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      builder: (_) => const MlModelsSheet(),
    );
  }

  void _openContentLibrary(int initialTab) {
    showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      builder: (_) => FontPickerSheet(initialTab: initialTab),
    );
  }

  @override
  Widget build(BuildContext context) {
    final snap = ref.watch(currentSnapshotProvider);
    final strings = ref.watch(stringsProvider);
    final bridge = ref.read(engineBridgeProvider);
    final clip = snap.selectedClip;

    return Container(
      height: 310,
      decoration: const BoxDecoration(
        color: KadrColors.surface,
        border: Border(top: BorderSide(color: KadrColors.divider)),
      ),
      child: Column(
        children: [
          SizedBox(
            height: 40,
            child: Row(
              children: [
                Expanded(
                  child: ListView(
                    scrollDirection: Axis.horizontal,
                    padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 6),
                    children: [
                      _TabPill(strings.mask, _tab == 0, () => _selectTab(0)),
                      _TabPill(strings.chromaKey, _tab == 1, () => _selectTab(1)),
                      _TabPill(strings.blend, _tab == 2, () => _selectTab(2)),
                      _TabPill(strings.transition, _tab == 3, () => _selectTab(3)),
                      _TabPill(strings.fx, _tab == 4, () => _selectTab(4)),
                      _TabPill(strings.addText, _tab == 5, () => _selectTab(5)),
                      _TabPill(strings.aiTools, _tab == 6, () => _selectTab(6)),
                    ],
                  ),
                ),
                IconButton(
                  tooltip: strings.cancel,
                  padding: EdgeInsets.zero,
                  constraints: const BoxConstraints(),
                  icon: const Icon(Icons.close_rounded, color: KadrColors.textSecondary, size: 20),
                  onPressed: () {
                    bridge.cancelEditSession();
                    ref.read(maskEditActiveProvider.notifier).state = false;
                    ref.read(activePanelProvider.notifier).state = EditorPanel.none;
                  },
                ),
                const SizedBox(width: 4),
                IconButton(
                  tooltip: strings.confirm,
                  padding: EdgeInsets.zero,
                  constraints: const BoxConstraints(),
                  icon: const Icon(Icons.check_rounded, color: KadrColors.accentYellow, size: 22),
                  onPressed: () {
                    bridge.commitEditSession();
                    ref.read(maskEditActiveProvider.notifier).state = false;
                    ref.read(activePanelProvider.notifier).state = EditorPanel.none;
                  },
                ),
              ],
            ),
          ),
          Expanded(
            child: _tab == 6
                ? _buildAiAndModelsTab(snap, clip, strings, bridge)
                : clip == null
                    ? Center(
                        child: Text(
                          strings.createFirst,
                          style: const TextStyle(color: KadrColors.textSecondary, fontSize: 12),
                        ),
                      )
                    : switch (_tab) {
                        0 => _buildMaskTab(clip, strings, bridge),
                        1 => _buildChromaTab(clip, strings, bridge),
                        2 => _buildBlendTab(clip, strings, bridge),
                        3 => _buildTransitionTab(clip, strings, bridge),
                        4 => _buildFxTab(clip, strings, bridge),
                        _ => _buildTextTab(clip, strings, bridge),
                      },
          ),
        ],
      ),
    );
  }

  Widget _buildMaskTab(TimelineClip clip, dynamic strings, KadrEngineBridge bridge) {
    final mask = clip.mask;
    return ListView(
      padding: const EdgeInsets.fromLTRB(12, 4, 12, 12),
      children: [
        Wrap(
          spacing: 6,
          runSpacing: 6,
          children: MaskShape.values.map((m) {
            final active = mask.shape == m;
            return ChoiceChip(
              label: Text(strings.maskLabel(m) as String, style: const TextStyle(fontSize: 11)),
              selected: active,
              selectedColor: KadrColors.accentYellow,
              labelStyle: TextStyle(color: active ? KadrColors.canvas : KadrColors.textPrimary),
              onSelected: (_) => bridge.setMask(clip.id, mask.copyWith(shape: m)),
            );
          }).toList(),
        ),
        const SizedBox(height: 8),
        Row(
          children: [
            Text(strings.invert as String, style: const TextStyle(fontSize: 12)),
            Switch(
              value: mask.invert,
              onChanged: (v) => bridge.setMask(clip.id, mask.copyWith(invert: v)),
            ),
            const Spacer(),
            Text('${strings.feather}: ${(mask.feather * 100).round()}%', style: const TextStyle(fontSize: 12)),
          ],
        ),
        Slider(
          min: 0.0,
          max: 0.5,
          value: mask.feather.clamp(0.0, 0.5),
          onChanged: (v) => bridge.setMask(clip.id, mask.copyWith(feather: v)),
        ),
        Text(
          strings.maskGestureHint as String,
          style: const TextStyle(color: KadrColors.accentYellow, fontSize: 11),
        ),
      ],
    );
  }

  Widget _buildChromaTab(TimelineClip clip, dynamic strings, KadrEngineBridge bridge) {
    final ck = clip.chromaKey;
    final eyedropper = ref.watch(eyedropperActiveProvider);
    return ListView(
      padding: const EdgeInsets.fromLTRB(12, 4, 12, 12),
      children: [
        Row(
          children: [
            Container(
              width: 28,
              height: 28,
              decoration: BoxDecoration(
                color: Color(ck.keyColor),
                borderRadius: BorderRadius.circular(6),
                border: Border.all(color: KadrColors.border),
              ),
            ),
            const SizedBox(width: 8),
            OutlinedButton.icon(
              style: OutlinedButton.styleFrom(
                foregroundColor: eyedropper ? KadrColors.accentYellow : KadrColors.textPrimary,
                side: BorderSide(color: eyedropper ? KadrColors.accentYellow : KadrColors.border),
              ),
              onPressed: () {
                ref.read(eyedropperActiveProvider.notifier).state = !eyedropper;
              },
              icon: const Icon(Icons.colorize_rounded, size: 16),
              label: Text(strings.eyedropper as String, style: const TextStyle(fontSize: 11)),
            ),
            const Spacer(),
            Switch(
              value: ck.enabled,
              onChanged: (v) => bridge.setChromaKey(clip.id, ck.copyWith(enabled: v)),
            ),
          ],
        ),
        _LabeledSlider(
          label: strings.intensity as String,
          value: ck.intensity,
          onChanged: (v) => bridge.setChromaKey(clip.id, ck.copyWith(intensity: v, enabled: true)),
        ),
        _LabeledSlider(
          label: strings.spill as String,
          value: ck.spill,
          onChanged: (v) => bridge.setChromaKey(clip.id, ck.copyWith(spill: v, enabled: true)),
        ),
        _LabeledSlider(
          label: strings.smooth as String,
          value: ck.smooth,
          onChanged: (v) => bridge.setChromaKey(clip.id, ck.copyWith(smooth: v, enabled: true)),
        ),
      ],
    );
  }

  Widget _buildBlendTab(TimelineClip clip, dynamic strings, KadrEngineBridge bridge) {
    return Padding(
      padding: const EdgeInsets.all(12),
      child: Wrap(
        spacing: 6,
        runSpacing: 6,
        children: BlendModeKind.values.map((mode) {
          final active = clip.blendMode == mode;
          return ChoiceChip(
            label: Text(strings.blendLabel(mode) as String, style: const TextStyle(fontSize: 11)),
            selected: active,
            selectedColor: KadrColors.accentYellow,
            labelStyle: TextStyle(color: active ? KadrColors.canvas : KadrColors.textPrimary),
            onSelected: (_) => bridge.setBlendMode(clip.id, mode),
          );
        }).toList(),
      ),
    );
  }

  Widget _buildTransitionTab(TimelineClip clip, dynamic strings, KadrEngineBridge bridge) {
    return ListView(
      padding: const EdgeInsets.fromLTRB(12, 4, 12, 12),
      children: [
        Wrap(
          spacing: 6,
          runSpacing: 6,
          children: TransitionKind.values.map((tr) {
            final active = clip.transitionIn == tr;
            return ChoiceChip(
              label: Text(strings.transitionLabel(tr) as String, style: const TextStyle(fontSize: 11)),
              selected: active,
              selectedColor: KadrColors.accentYellow,
              labelStyle: TextStyle(color: active ? KadrColors.canvas : KadrColors.textPrimary),
              onSelected: (_) => bridge.setTransition(clip.id, tr),
            );
          }).toList(),
        ),
        const SizedBox(height: 10),
        Row(
          children: [
            Text(
              '${(clip.transitionDurationUs / 1000000).toStringAsFixed(2)}s',
              style: const TextStyle(color: KadrColors.accentCyan, fontSize: 12, fontWeight: FontWeight.w600),
            ),
            Expanded(
              child: Slider(
                min: 150000,
                max: 1500000,
                value: clip.transitionDurationUs.toDouble().clamp(150000.0, 1500000.0).toDouble(),
                onChanged: (v) => bridge.setTransition(clip.id, clip.transitionIn, durationUs: v.round()),
              ),
            ),
            TextButton(
              onPressed: () => bridge.applyTransitionToAllMain(clip.transitionIn, clip.transitionDurationUs),
              child: Text(strings.applyToAll as String, style: const TextStyle(color: KadrColors.accentCyan, fontSize: 11)),
            ),
          ],
        ),
      ],
    );
  }

  Widget _buildFxTab(TimelineClip clip, dynamic strings, KadrEngineBridge bridge) {
    return ListView(
      padding: const EdgeInsets.fromLTRB(12, 4, 12, 12),
      children: [
        Wrap(
          spacing: 6,
          runSpacing: 6,
          children: FxKind.values.map((fx) {
            final active = clip.fx == fx;
            return ChoiceChip(
              label: Text(strings.fxLabel(fx) as String, style: const TextStyle(fontSize: 11)),
              selected: active,
              selectedColor: KadrColors.accentCyan,
              labelStyle: TextStyle(color: active ? KadrColors.canvas : KadrColors.textPrimary),
              onSelected: (_) => bridge.setFx(clip.id, fx, clip.fxIntensity),
            );
          }).toList(),
        ),
        const SizedBox(height: 8),
        _LabeledSlider(
          label: strings.intensity as String,
          value: clip.fxIntensity,
          onChanged: (v) => bridge.setFx(clip.id, clip.fx, v),
        ),
      ],
    );
  }

  Widget _buildTextTab(TimelineClip clip, dynamic strings, KadrEngineBridge bridge) {
    final style = clip.textStyle;
    return ListView(
      padding: const EdgeInsets.fromLTRB(12, 4, 12, 12),
      children: [
        Row(
          children: [
            Expanded(
              child: TextFormField(
                key: ValueKey('text_${clip.id}'),
                initialValue: style.text,
                onChanged: (val) => bridge.setTextStyle(clip.id, style.copyWith(text: val)),
                decoration: InputDecoration(
                  isDense: true,
                  filled: true,
                  fillColor: KadrColors.card,
                  border: OutlineInputBorder(
                    borderRadius: BorderRadius.circular(8),
                    borderSide: BorderSide.none,
                  ),
                ),
              ),
            ),
            const SizedBox(width: 8),
            OutlinedButton.icon(
              onPressed: () => _openContentLibrary(0),
              icon: const Icon(Icons.font_download_outlined, size: 15),
              label: Text(strings.openLibrary as String, style: const TextStyle(fontSize: 10.5)),
            ),
          ],
        ),
        const SizedBox(height: 8),
        Wrap(
          spacing: 6,
          runSpacing: 6,
          children: [
            ActionChip(
              backgroundColor: KadrColors.card,
              label: Text(strings.titlesTab as String, style: const TextStyle(fontSize: 11, color: KadrColors.accentYellow)),
              onPressed: () => _openContentLibrary(1),
            ),
            ActionChip(
              backgroundColor: KadrColors.card,
              label: Text(strings.stickersTab as String, style: const TextStyle(fontSize: 11, color: KadrColors.accentCyan)),
              onPressed: () => _openContentLibrary(2),
            ),
            FilterChip(
              label: Text(strings.gradient as String, style: const TextStyle(fontSize: 11)),
              selected: style.gradientEndColor != null,
              onSelected: (v) => bridge.setTextStyle(
                clip.id,
                v ? style.copyWith(gradientEndColor: 0xFF00D1FF) : style.copyWith(clearGradient: true),
              ),
            ),
            FilterChip(
              label: Text(strings.shadow as String, style: const TextStyle(fontSize: 11)),
              selected: style.shadowEnabled,
              onSelected: (v) => bridge.setTextStyle(clip.id, style.copyWith(shadowEnabled: v)),
            ),
            FilterChip(
              label: Text(strings.pillBg as String, style: const TextStyle(fontSize: 11)),
              selected: style.backgroundPill,
              onSelected: (v) => bridge.setTextStyle(clip.id, style.copyWith(backgroundPill: v)),
            ),
          ],
        ),
        _LabeledSlider(
          label: strings.stroke as String,
          value: style.strokeWidth / 10.0,
          onChanged: (v) => bridge.setTextStyle(clip.id, style.copyWith(strokeWidth: v * 10.0)),
        ),
        _LabeledSlider(
          label: strings.letterSpacing as String,
          value: ((style.letterSpacing + 4) / 20).clamp(0.0, 1.0),
          onChanged: (v) => bridge.setTextStyle(clip.id, style.copyWith(letterSpacing: v * 20 - 4)),
        ),
        _LabeledSlider(
          label: strings.lineHeight as String,
          value: ((style.lineHeight - 0.8) / 1.6).clamp(0.0, 1.0),
          onChanged: (v) => bridge.setTextStyle(clip.id, style.copyWith(lineHeight: 0.8 + v * 1.6)),
        ),
        const SizedBox(height: 4),
        Row(
          children: [
            Expanded(
              child: _AnimDropdown(
                label: strings.animIn as String,
                value: style.animIn,
                strings: strings,
                onChanged: (a) => bridge.setTextStyle(clip.id, style.copyWith(animIn: a)),
              ),
            ),
            const SizedBox(width: 6),
            Expanded(
              child: _AnimDropdown(
                label: strings.animOut as String,
                value: style.animOut,
                strings: strings,
                onChanged: (a) => bridge.setTextStyle(clip.id, style.copyWith(animOut: a)),
              ),
            ),
            const SizedBox(width: 6),
            Expanded(
              child: _AnimDropdown(
                label: strings.animLoop as String,
                value: style.animLoop,
                strings: strings,
                onChanged: (a) => bridge.setTextStyle(clip.id, style.copyWith(animLoop: a)),
              ),
            ),
          ],
        ),
      ],
    );
  }

  Widget _buildAiAndModelsTab(
    EngineSnapshot snap,
    TimelineClip? clip,
    dynamic strings,
    KadrEngineBridge bridge,
  ) {
    return ListView(
      padding: const EdgeInsets.fromLTRB(12, 4, 12, 12),
      children: [
        // Auto Cutout Controls (Feather / Expand -100..+100 / Invert / Disk Cache)
        if (clip != null) ...[
          SwitchListTile(
            dense: true,
            contentPadding: EdgeInsets.zero,
            title: Text(strings.autoCutout as String, style: const TextStyle(fontSize: 13, fontWeight: FontWeight.w600)),
            value: clip.cutout.enabled,
            onChanged: (v) => bridge.setCutoutConfig(clip.id, clip.cutout.copyWith(enabled: v)),
          ),
          if (clip.cutout.enabled) ...[
            _LabeledSlider(
              label: strings.feather as String,
              value: clip.cutout.feather,
              onChanged: (v) => bridge.setCutoutConfig(clip.id, clip.cutout.copyWith(feather: v)),
            ),
            SizedBox(
              height: 36,
              child: Row(
                children: [
                  SizedBox(
                    width: 82,
                    child: Text(strings.edgeExpand as String, style: const TextStyle(color: KadrColors.textSecondary, fontSize: 11.5)),
                  ),
                  Expanded(
                    child: Slider(
                      min: -1.0,
                      max: 1.0,
                      value: clip.cutout.expand.clamp(-1.0, 1.0),
                      onChanged: (v) => bridge.setCutoutConfig(clip.id, clip.cutout.copyWith(expand: v)),
                    ),
                  ),
                  SizedBox(
                    width: 38,
                    child: Text(
                      '${(clip.cutout.expand * 100).round()}',
                      textAlign: TextAlign.right,
                      style: const TextStyle(fontSize: 11, fontFeatures: [FontFeature.tabularFigures()]),
                    ),
                  ),
                ],
              ),
            ),
            Row(
              children: [
                Text(strings.invert as String, style: const TextStyle(fontSize: 12)),
                Switch(
                  value: clip.cutout.invert,
                  onChanged: (v) => bridge.setCutoutConfig(clip.id, clip.cutout.copyWith(invert: v)),
                ),
                const Spacer(),
                Text(
                  '${strings.cacheLabel}: ${snap.cutoutCacheMb.toStringAsFixed(1)} MB',
                  style: const TextStyle(color: KadrColors.textSecondary, fontSize: 10.5),
                ),
                TextButton(
                  onPressed: bridge.clearCutoutCache,
                  child: Text(strings.clearCache as String, style: const TextStyle(color: KadrColors.danger, fontSize: 10.5)),
                ),
              ],
            ),
          ],
          const Divider(color: KadrColors.divider, height: 14),
        ],
        // Auto Subtitles (Whisper)
        Row(
          children: [
            Text(strings.autoSubtitles as String, style: const TextStyle(fontSize: 13, fontWeight: FontWeight.w600)),
            const Spacer(),
            TextButton(
              onPressed: () async {
                final res = await FilePicker.platform.pickFiles(
                  type: FileType.custom,
                  allowedExtensions: ['srt'],
                );
                if (res != null && res.files.isNotEmpty && res.files.first.path != null) {
                  await bridge.importSrtSubtitles(res.files.first.path!);
                }
              },
              child: Text(strings.importSrt as String, style: const TextStyle(fontSize: 11)),
            ),
            TextButton(
              onPressed: () => bridge.exportSrtSubtitles('subtitles.srt'),
              child: Text(strings.exportSrt as String, style: const TextStyle(fontSize: 11)),
            ),
          ],
        ),
        Wrap(
          spacing: 6,
          runSpacing: 6,
          children: [
            for (final s in WhisperModelSize.values)
              ChoiceChip(
                label: Text(strings.whisperSizeLabel(s) as String, style: const TextStyle(fontSize: 10)),
                selected: snap.whisperModel == s,
                selectedColor: KadrColors.accentYellow,
                labelStyle: TextStyle(color: snap.whisperModel == s ? KadrColors.canvas : KadrColors.textPrimary),
                onSelected: (_) => bridge.setWhisperModel(s),
              ),
            for (final l in WhisperLanguage.values)
              ChoiceChip(
                label: Text(strings.whisperLangLabel(l) as String, style: const TextStyle(fontSize: 10)),
                selected: snap.whisperLanguage == l,
                selectedColor: KadrColors.accentCyan,
                labelStyle: TextStyle(color: snap.whisperLanguage == l ? KadrColors.canvas : KadrColors.textPrimary),
                onSelected: (_) => bridge.setWhisperLanguage(l),
              ),
          ],
        ),
        const SizedBox(height: 6),
        if (snap.isTranscribing) ...[
          LinearProgressIndicator(
            value: snap.transcribeProgress.clamp(0.0, 1.0),
            color: KadrColors.accentYellow,
            backgroundColor: KadrColors.card,
          ),
          Align(
            alignment: Alignment.centerRight,
            child: TextButton(
              onPressed: bridge.cancelWhisperTranscription,
              child: Text(strings.cancel as String, style: const TextStyle(color: KadrColors.danger, fontSize: 11)),
            ),
          ),
        ] else
          Row(
            children: [
              FilledButton(
                style: FilledButton.styleFrom(
                  backgroundColor: KadrColors.accentYellow,
                  foregroundColor: KadrColors.canvas,
                  minimumSize: const Size(0, 32),
                ),
                onPressed: () => bridge.startWhisperTranscription(
                  model: snap.whisperModel,
                  language: snap.whisperLanguage,
                ),
                child: Text(strings.transcribe as String, style: const TextStyle(fontSize: 11.5, fontWeight: FontWeight.w700)),
              ),
              const SizedBox(width: 8),
              OutlinedButton.icon(
                style: OutlinedButton.styleFrom(
                  foregroundColor: KadrColors.accentCyan,
                  side: const BorderSide(color: KadrColors.accentCyan),
                  minimumSize: const Size(0, 32),
                ),
                onPressed: _openModelsSheet,
                icon: const Icon(Icons.download_for_offline_outlined, size: 15),
                label: Text(strings.modelManager as String, style: const TextStyle(fontSize: 11)),
              ),
            ],
          ),
        // Inline editable cues
        if (snap.subtitles.isNotEmpty) ...[
          const SizedBox(height: 8),
          for (final cue in snap.subtitles)
            Padding(
              padding: const EdgeInsets.only(bottom: 6),
              child: TextFormField(
                key: ValueKey('cue_${cue.index}'),
                initialValue: cue.text,
                onChanged: (txt) => bridge.updateSubtitleCue(cue.index, txt),
                style: const TextStyle(fontSize: 12),
                decoration: InputDecoration(
                  isDense: true,
                  prefixText: '#${cue.index} ',
                  filled: true,
                  fillColor: KadrColors.card,
                  border: OutlineInputBorder(borderRadius: BorderRadius.circular(6), borderSide: BorderSide.none),
                ),
              ),
            ),
          Align(
            alignment: Alignment.centerRight,
            child: TextButton(
              onPressed: () => bridge.applySubtitleStyleToAll('title_caption_sub'),
              child: Text(strings.applyToAll as String, style: const TextStyle(color: KadrColors.accentCyan, fontSize: 11)),
            ),
          ),
        ],
      ],
    );
  }
}

class _TabPill extends StatelessWidget {
  const _TabPill(this.label, this.active, this.onTap);
  final String label;
  final bool active;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return GestureDetector(
      onTap: onTap,
      child: Container(
        margin: const EdgeInsets.only(right: 4),
        padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 4),
        alignment: Alignment.center,
        decoration: BoxDecoration(
          color: active ? KadrColors.cardElevated : Colors.transparent,
          borderRadius: BorderRadius.circular(KadrSpacing.radiusPill),
        ),
        child: Text(
          label,
          style: TextStyle(
            color: active ? KadrColors.textPrimary : KadrColors.textSecondary,
            fontSize: 11.5,
            fontWeight: FontWeight.w600,
          ),
        ),
      ),
    );
  }
}

class _LabeledSlider extends StatelessWidget {
  const _LabeledSlider({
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
            width: 82,
            child: Text(label, style: const TextStyle(color: KadrColors.textSecondary, fontSize: 11.5)),
          ),
          Expanded(
            child: Slider(
              min: 0.0,
              max: 1.0,
              value: value.clamp(0.0, 1.0),
              onChanged: onChanged,
            ),
          ),
          SizedBox(
            width: 34,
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

class _AnimDropdown extends StatelessWidget {
  const _AnimDropdown({
    required this.label,
    required this.value,
    required this.strings,
    required this.onChanged,
  });

  final String label;
  final TextAnimationKind value;
  final dynamic strings;
  final ValueChanged<TextAnimationKind> onChanged;

  @override
  Widget build(BuildContext context) {
    return DropdownButtonFormField<TextAnimationKind>(
      value: value,
      isExpanded: true,
      dropdownColor: KadrColors.cardElevated,
      decoration: InputDecoration(
        labelText: label,
        isDense: true,
        filled: true,
        fillColor: KadrColors.card,
        contentPadding: const EdgeInsets.symmetric(horizontal: 8, vertical: 6),
        border: OutlineInputBorder(borderRadius: BorderRadius.circular(6), borderSide: BorderSide.none),
      ),
      items: TextAnimationKind.values
          .map((a) => DropdownMenuItem(
                value: a,
                child: Text(strings.textAnimLabel(a) as String, style: const TextStyle(fontSize: 11)),
              ))
          .toList(),
      onChanged: (v) {
        if (v != null) onChanged(v);
      },
    );
  }
}
