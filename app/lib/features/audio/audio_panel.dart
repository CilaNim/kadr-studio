import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/bridge.dart';
import '../../core/models.dart';
import '../../core/theme.dart';

/// Complete audio panel: Volume 0–200%, visual Fade In/Out slope, Extract Audio,
/// Manual & Auto-Beats (Low/Medium/High) + Beat Snap toggle, Denoise 0–100%,
/// Voice Changer 5 presets, Voiceover 3-2-1 recorder, and Audio Keyframes +◆/-◆.
class AudioPanel extends ConsumerStatefulWidget {
  const AudioPanel({super.key});

  @override
  ConsumerState<AudioPanel> createState() => _AudioPanelState();
}

class _AudioPanelState extends ConsumerState<AudioPanel> {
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
    final haptics = ref.read(hapticsProvider);
    final clip = snap.selectedClip;

    return Container(
      height: 295,
      decoration: const BoxDecoration(
        color: KadrColors.surface,
        border: Border(top: BorderSide(color: KadrColors.divider)),
      ),
      child: Column(
        children: [
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
            child: Row(
              children: [
                Text(strings.volume, style: const TextStyle(fontWeight: FontWeight.w700, fontSize: 14)),
                const Spacer(),
                if (clip != null)
                  TextButton.icon(
                    style: TextButton.styleFrom(padding: const EdgeInsets.symmetric(horizontal: 8), minimumSize: Size.zero),
                    onPressed: () {
                      haptics.keyframeToggle();
                      bridge.toggleKeyframeAtPlayhead(audio: true);
                    },
                    icon: const Icon(Icons.diamond_outlined, size: 14, color: KadrColors.accentCyan),
                    label: Text(
                      clip.audioKeyframesUs.any(
                        (k) => (k - (snap.playheadUs - clip.timelineStartUs)).abs() < 40000,
                      )
                          ? strings.keyframeRemove
                          : strings.keyframeAdd,
                      style: const TextStyle(color: KadrColors.accentCyan, fontSize: 11),
                    ),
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
            child: ListView(
              padding: const EdgeInsets.fromLTRB(14, 0, 14, 12),
              children: [
                // Voiceover 3-2-1 recorder bar (always available even without clip)
                Container(
                  padding: const EdgeInsets.all(10),
                  decoration: BoxDecoration(
                    color: KadrColors.card,
                    borderRadius: BorderRadius.circular(KadrSpacing.radiusMd),
                  ),
                  child: Row(
                    children: [
                      Icon(
                        snap.isRecordingVoiceover ? Icons.mic : Icons.mic_none_rounded,
                        color: snap.isRecordingVoiceover ? KadrColors.danger : KadrColors.accentYellow,
                      ),
                      const SizedBox(width: 8),
                      Expanded(
                        child: Text(
                          snap.voiceoverCountdown > 0
                              ? '${strings.voiceover}: ${snap.voiceoverCountdown}...'
                              : (snap.isRecordingVoiceover ? '${strings.voiceover} ●' : strings.voiceover),
                          style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 13),
                        ),
                      ),
                      FilledButton(
                        style: FilledButton.styleFrom(
                          backgroundColor: snap.isRecordingVoiceover ? KadrColors.danger : KadrColors.accentYellow,
                          foregroundColor: snap.isRecordingVoiceover ? KadrColors.textPrimary : KadrColors.canvas,
                          padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 6),
                        ),
                        onPressed: () {
                          haptics.recordCountdown();
                          if (snap.isRecordingVoiceover || snap.voiceoverCountdown > 0) {
                            bridge.stopVoiceoverRecording();
                          } else {
                            bridge.startVoiceoverCountdown();
                          }
                        },
                        child: Text(
                          snap.isRecordingVoiceover ? strings.stopRecord : strings.startRecord,
                          style: const TextStyle(fontSize: 12, fontWeight: FontWeight.w700),
                        ),
                      ),
                    ],
                  ),
                ),
                if (clip != null) ...[
                  const SizedBox(height: 10),
                  // Volume 0–200%
                  Row(
                    children: [
                      Text(strings.volume, style: const TextStyle(fontSize: 12, color: KadrColors.textSecondary)),
                      const Spacer(),
                      if (clip.audio.volume > 1.0)
                        Padding(
                          padding: const EdgeInsets.only(right: 8),
                          child: Text(
                            strings.softLimiterNote,
                            style: const TextStyle(color: KadrColors.accentYellow, fontSize: 10),
                          ),
                        ),
                      Text(
                        '${(clip.audio.volume * 100).round()}%',
                        style: const TextStyle(fontWeight: FontWeight.w700, fontSize: 12),
                      ),
                    ],
                  ),
                  Slider(
                    min: 0.0,
                    max: 2.0,
                    value: clip.audio.volume.clamp(0.0, 2.0),
                    onChanged: (v) => bridge.setAudioConfig(clip.id, clip.audio.copyWith(volume: v)),
                  ),
                  // Fade In / Out visual slope
                  SizedBox(
                    height: 36,
                    child: CustomPaint(
                      size: const Size(double.infinity, 36),
                      painter: _FadeEnvelopePainter(
                        fadeInFrac: (clip.audio.fadeInUs / 3000000).clamp(0.0, 0.45),
                        fadeOutFrac: (clip.audio.fadeOutUs / 3000000).clamp(0.0, 0.45),
                      ),
                    ),
                  ),
                  Row(
                    children: [
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(
                              '${strings.fadeIn}: ${(clip.audio.fadeInUs / 1000000).toStringAsFixed(1)}s',
                              style: const TextStyle(fontSize: 10.5, color: KadrColors.textSecondary),
                            ),
                            Slider(
                              min: 0,
                              max: 3000000,
                              value: clip.audio.fadeInUs.toDouble().clamp(0.0, 3000000.0).toDouble(),
                              onChanged: (v) => bridge.setAudioConfig(
                                clip.id,
                                clip.audio.copyWith(fadeInUs: v.round()),
                              ),
                            ),
                          ],
                        ),
                      ),
                      const SizedBox(width: 8),
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(
                              '${strings.fadeOut}: ${(clip.audio.fadeOutUs / 1000000).toStringAsFixed(1)}s',
                              style: const TextStyle(fontSize: 10.5, color: KadrColors.textSecondary),
                            ),
                            Slider(
                              min: 0,
                              max: 3000000,
                              value: clip.audio.fadeOutUs.toDouble().clamp(0.0, 3000000.0).toDouble(),
                              onChanged: (v) => bridge.setAudioConfig(
                                clip.id,
                                clip.audio.copyWith(fadeOutUs: v.round()),
                              ),
                            ),
                          ],
                        ),
                      ),
                    ],
                  ),
                  // Beats controls
                  Row(
                    children: [
                      Text(strings.beats, style: const TextStyle(fontSize: 12, fontWeight: FontWeight.w600)),
                      const Spacer(),
                      Text(strings.beatSnap, style: const TextStyle(fontSize: 11, color: KadrColors.textSecondary)),
                      Switch(
                        value: snap.beatSnapEnabled,
                        onChanged: bridge.setBeatSnapEnabled,
                      ),
                    ],
                  ),
                  Wrap(
                    spacing: 6,
                    runSpacing: 6,
                    children: [
                      ActionChip(
                        backgroundColor: KadrColors.card,
                        label: Text(strings.manualBeat, style: const TextStyle(fontSize: 11, color: KadrColors.accentYellow)),
                        onPressed: () {
                          haptics.beatSnap();
                          bridge.addManualBeat(clip.id);
                        },
                      ),
                      for (final d in BeatDensity.values)
                        ChoiceChip(
                          label: Text('${strings.autoBeats}: ${strings.beatDensityLabel(d)}', style: const TextStyle(fontSize: 10.5)),
                          selected: clip.audio.beatDensity == d && clip.audio.beatMarkersUs.isNotEmpty,
                          selectedColor: KadrColors.accentYellow,
                          labelStyle: TextStyle(
                            color: clip.audio.beatDensity == d && clip.audio.beatMarkersUs.isNotEmpty
                                ? KadrColors.canvas
                                : KadrColors.textPrimary,
                          ),
                          onSelected: (_) => bridge.generateAutoBeats(clip.id, d),
                        ),
                      if (clip.kind == ClipKind.video)
                        ActionChip(
                          backgroundColor: KadrColors.card,
                          label: Text(strings.extractAudio, style: const TextStyle(fontSize: 11)),
                          onPressed: bridge.extractAudioFromSelected,
                        ),
                    ],
                  ),
                  const SizedBox(height: 10),
                  // Denoise 0–100%
                  Row(
                    children: [
                      Text(strings.denoise, style: const TextStyle(fontSize: 12, color: KadrColors.textSecondary)),
                      const Spacer(),
                      Text('${(clip.audio.denoise * 100).round()}%', style: const TextStyle(fontSize: 12)),
                    ],
                  ),
                  Slider(
                    min: 0.0,
                    max: 1.0,
                    value: clip.audio.denoise.clamp(0.0, 1.0),
                    onChanged: (v) => bridge.setAudioConfig(clip.id, clip.audio.copyWith(denoise: v)),
                  ),
                  // Voice Changer 5 presets
                  Text(strings.voiceChanger, style: const TextStyle(fontSize: 12, fontWeight: FontWeight.w600)),
                  const SizedBox(height: 6),
                  Wrap(
                    spacing: 6,
                    runSpacing: 6,
                    children: VoiceChangerPreset.values.map((p) {
                      final active = clip.audio.voiceChanger == p;
                      return ChoiceChip(
                        label: Text(strings.voicePresetLabel(p), style: const TextStyle(fontSize: 11)),
                        selected: active,
                        selectedColor: KadrColors.accentCyan,
                        labelStyle: TextStyle(color: active ? KadrColors.canvas : KadrColors.textPrimary),
                        onSelected: (_) => bridge.setAudioConfig(clip.id, clip.audio.copyWith(voiceChanger: p)),
                      );
                    }).toList(),
                  ),
                ],
              ],
            ),
          ),
        ],
      ),
    );
  }
}

class _FadeEnvelopePainter extends CustomPainter {
  const _FadeEnvelopePainter({required this.fadeInFrac, required this.fadeOutFrac});
  final double fadeInFrac;
  final double fadeOutFrac;

  @override
  void paint(Canvas canvas, Size size) {
    canvas.drawRRect(
      RRect.fromRectAndRadius(Offset.zero & size, const Radius.circular(6)),
      Paint()..color = KadrColors.canvas,
    );
    final inX = size.width * fadeInFrac;
    final outX = size.width * (1.0 - fadeOutFrac);
    final path = Path()
      ..moveTo(0, size.height)
      ..lineTo(inX, 6)
      ..lineTo(outX, 6)
      ..lineTo(size.width, size.height)
      ..close();
    canvas.drawPath(path, Paint()..color = KadrColors.accentCyan.withOpacity(0.22));
    final stroke = Path()
      ..moveTo(0, size.height)
      ..lineTo(inX, 6)
      ..lineTo(outX, 6)
      ..lineTo(size.width, size.height);
    canvas.drawPath(
      stroke,
      Paint()
        ..color = KadrColors.accentCyan
        ..style = PaintingStyle.stroke
        ..strokeWidth = 1.8,
    );
  }

  @override
  bool shouldRepaint(covariant _FadeEnvelopePainter oldDelegate) =>
      oldDelegate.fadeInFrac != fadeInFrac || oldDelegate.fadeOutFrac != fadeOutFrac;
}
