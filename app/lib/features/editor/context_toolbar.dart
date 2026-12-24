import 'package:file_picker/file_picker.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/bridge.dart';
import '../../core/models.dart';
import '../../core/theme.dart';
import '../automontage/automontage_sheet.dart';

/// Bottom contextual toolbar strictly locked to 64px height across all selection
/// states (None / Video / Audio / Text / Sticker) to prevent vertical layout jumps.
class ContextToolbar extends ConsumerWidget {
  const ContextToolbar({super.key});

  static const double toolbarHeight = 64.0;

  Future<void> _pickMedia(
    BuildContext context,
    KadrEngineBridge bridge, {
    required TrackKind trackKind,
    required ClipKind kind,
    required FileType fileType,
  }) async {
    final res = await FilePicker.platform.pickFiles(type: fileType);
    if (res == null || res.files.isEmpty) return;
    final file = res.files.first;
    await bridge.addClip(
      trackKind: trackKind,
      kind: kind,
      label: file.name,
      mediaRef: file.path ?? '',
    );
  }

  Future<void> _pickReplace(KadrEngineBridge bridge) async {
    final res = await FilePicker.platform.pickFiles(type: FileType.media);
    if (res == null || res.files.isEmpty) return;
    final file = res.files.first;
    await bridge.replaceSelectedMedia(file.path ?? '', file.name);
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final snap = ref.watch(currentSnapshotProvider);
    final strings = ref.watch(stringsProvider);
    final bridge = ref.read(engineBridgeProvider);
    final haptics = ref.read(hapticsProvider);
    final activePanel = ref.watch(activePanelProvider);
    final selected = snap.selectedClip;

    void openPanel(EditorPanel panel) {
      if (panel != EditorPanel.overlay) {
        ref.read(maskEditActiveProvider.notifier).state = false;
      }
      ref.read(activePanelProvider.notifier).state =
          activePanel == panel ? EditorPanel.none : panel;
    }

    final actions = <_ToolbarItem>[];

    if (selected == null) {
      actions.addAll([
        _ToolbarItem(
          icon: Icons.add_box_outlined,
          label: strings.addMedia,
          onTap: () => _pickMedia(
            context,
            bridge,
            trackKind: TrackKind.main,
            kind: ClipKind.video,
            fileType: FileType.media,
          ),
        ),
        _ToolbarItem(
          icon: Icons.music_note_outlined,
          label: strings.addAudio,
          onTap: () => _pickMedia(
            context,
            bridge,
            trackKind: TrackKind.audio,
            kind: ClipKind.audio,
            fileType: FileType.audio,
          ),
        ),
        _ToolbarItem(
          icon: Icons.title_rounded,
          label: strings.addText,
          onTap: () {
            openPanel(EditorPanel.overlay);
            bridge.addClip(
              trackKind: TrackKind.text,
              kind: ClipKind.text,
              label: strings.addText,
              durationUs: 3000000,
            );
          },
        ),
        _ToolbarItem(
          icon: Icons.layers_outlined,
          label: strings.addOverlay,
          onTap: () => _pickMedia(
            context,
            bridge,
            trackKind: TrackKind.overlay,
            kind: ClipKind.video,
            fileType: FileType.media,
          ),
        ),
        _ToolbarItem(
          icon: Icons.mic_none_rounded,
          label: strings.voiceover,
          onTap: () => openPanel(EditorPanel.audio),
        ),
        _ToolbarItem(
          icon: Icons.auto_awesome_outlined,
          label: strings.autoMontage,
          busy: snap.isBusy('automontage'),
          onTap: () => showModalBottomSheet<void>(
            context: context,
            isScrollControlled: true,
            builder: (_) => const AutoMontageSheet(),
          ),
        ),
      ]);
    } else if (selected.kind == ClipKind.audio || selected.kind == ClipKind.voiceover) {
      actions.addAll([
        _ToolbarItem(
          icon: Icons.content_cut_rounded,
          label: strings.split,
          onTap: () => bridge.splitSelectedAtPlayhead(),
        ),
        _ToolbarItem(
          icon: Icons.graphic_eq_rounded,
          label: strings.volume,
          active: activePanel == EditorPanel.audio,
          onTap: () => openPanel(EditorPanel.audio),
        ),
        _ToolbarItem(
          icon: Icons.diamond_outlined,
          label: strings.keyframeAdd,
          onTap: () {
            haptics.keyframeToggle();
            bridge.toggleKeyframeAtPlayhead(audio: true);
          },
        ),
        _ToolbarItem(
          icon: Icons.copy_rounded,
          label: strings.duplicate,
          onTap: () => bridge.duplicateSelectedClip(),
        ),
        _ToolbarItem(
          icon: Icons.delete_outline_rounded,
          label: strings.delete,
          onTap: () => bridge.deleteSelectedClip(),
          danger: true,
        ),
      ]);
    } else if (selected.kind == ClipKind.text || selected.kind == ClipKind.sticker) {
      actions.addAll([
        _ToolbarItem(
          icon: Icons.text_fields_rounded,
          label: strings.addText,
          active: activePanel == EditorPanel.overlay,
          onTap: () => openPanel(EditorPanel.overlay),
        ),
        _ToolbarItem(
          icon: Icons.content_cut_rounded,
          label: strings.split,
          onTap: () => bridge.splitSelectedAtPlayhead(),
        ),
        _ToolbarItem(
          icon: Icons.diamond_outlined,
          label: strings.keyframeAdd,
          onTap: () {
            haptics.keyframeToggle();
            bridge.toggleKeyframeAtPlayhead();
          },
        ),
        _ToolbarItem(
          icon: Icons.layers_outlined,
          label: strings.blend,
          onTap: () => openPanel(EditorPanel.overlay),
        ),
        _ToolbarItem(
          icon: Icons.copy_rounded,
          label: strings.duplicate,
          onTap: () => bridge.duplicateSelectedClip(),
        ),
        _ToolbarItem(
          icon: Icons.delete_outline_rounded,
          label: strings.delete,
          onTap: () => bridge.deleteSelectedClip(),
          danger: true,
        ),
      ]);
    } else {
      actions.addAll([
        _ToolbarItem(
          icon: Icons.content_cut_rounded,
          label: strings.split,
          onTap: () => bridge.splitSelectedAtPlayhead(),
        ),
        _ToolbarItem(
          icon: Icons.speed_rounded,
          label: strings.speed,
          active: activePanel == EditorPanel.speed,
          onTap: () => openPanel(EditorPanel.speed),
        ),
        _ToolbarItem(
          icon: Icons.tune_rounded,
          label: strings.color,
          active: activePanel == EditorPanel.color,
          onTap: () => openPanel(EditorPanel.color),
        ),
        _ToolbarItem(
          icon: Icons.volume_up_rounded,
          label: strings.volume,
          active: activePanel == EditorPanel.audio,
          onTap: () => openPanel(EditorPanel.audio),
        ),
        _ToolbarItem(
          icon: Icons.auto_fix_high_rounded,
          label: strings.fx,
          active: activePanel == EditorPanel.overlay,
          onTap: () => openPanel(EditorPanel.overlay),
        ),
        _ToolbarItem(
          icon: Icons.diamond_outlined,
          label: strings.keyframeAdd,
          onTap: () {
            haptics.keyframeToggle();
            bridge.toggleKeyframeAtPlayhead();
          },
        ),
        _ToolbarItem(
          icon: Icons.swap_horiz_rounded,
          label: strings.replace,
          onTap: () => _pickReplace(bridge),
        ),
        _ToolbarItem(
          icon: Icons.pause_circle_outline_rounded,
          label: strings.freeze,
          onTap: () => bridge.freezeFrameSelected(),
        ),
        _ToolbarItem(
          icon: Icons.fast_rewind_rounded,
          label: strings.reverse,
          active: selected.reversed,
          busy: snap.isBusy('reverse'),
          onTap: () => bridge.toggleReverseSelected(),
        ),
        _ToolbarItem(
          icon: Icons.library_music_outlined,
          label: strings.extractAudio,
          onTap: () => bridge.extractAudioFromSelected(),
        ),
        _ToolbarItem(
          icon: Icons.flip_rounded,
          label: strings.mirror,
          active: selected.transform.mirrorX,
          onTap: () => bridge.setTransform(
            selected.id,
            selected.transform.copyWith(mirrorX: !selected.transform.mirrorX),
          ),
        ),
        _ToolbarItem(
          icon: Icons.copy_rounded,
          label: strings.duplicate,
          onTap: () => bridge.duplicateSelectedClip(),
        ),
        _ToolbarItem(
          icon: Icons.delete_outline_rounded,
          label: strings.delete,
          onTap: () => bridge.deleteSelectedClip(),
          danger: true,
        ),
      ]);
    }

    return SizedBox(
      height: toolbarHeight,
      child: DecoratedBox(
        decoration: const BoxDecoration(
          color: KadrColors.surface,
          border: Border(top: BorderSide(color: KadrColors.divider)),
        ),
        child: ListView.separated(
          scrollDirection: Axis.horizontal,
          padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
          itemCount: actions.length,
          separatorBuilder: (_, __) => const SizedBox(width: 4),
          itemBuilder: (context, index) => _ToolbarButton(item: actions[index]),
        ),
      ),
    );
  }
}

class _ToolbarItem {
  const _ToolbarItem({
    required this.icon,
    required this.label,
    required this.onTap,
    this.active = false,
    this.danger = false,
    this.busy = false,
  });

  final IconData icon;
  final String label;
  final VoidCallback onTap;
  final bool active;
  final bool danger;
  final bool busy;
}

class _ToolbarButton extends StatelessWidget {
  const _ToolbarButton({required this.item});
  final _ToolbarItem item;

  @override
  Widget build(BuildContext context) {
    final fg = item.danger
        ? KadrColors.danger
        : (item.active ? KadrColors.accentYellow : KadrColors.textPrimary);
    return InkWell(
      onTap: item.onTap,
      borderRadius: BorderRadius.circular(KadrSpacing.radiusMd),
      child: Container(
        constraints: const BoxConstraints(minWidth: 58),
        padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
        decoration: BoxDecoration(
          color: item.active ? KadrColors.card : Colors.transparent,
          borderRadius: BorderRadius.circular(KadrSpacing.radiusMd),
        ),
        child: Column(
          mainAxisAlignment: MainAxisAlignment.center,
          children: [
            if (item.busy)
              SizedBox(
                width: 18,
                height: 18,
                child: CircularProgressIndicator(
                  strokeWidth: 2,
                  color: fg,
                ),
              )
            else
              Icon(item.icon, size: 20, color: fg),
            const SizedBox(height: 3),
            Text(
              item.label,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(color: fg, fontSize: 10, fontWeight: FontWeight.w500),
            ),
          ],
        ),
      ),
    );
  }
}
