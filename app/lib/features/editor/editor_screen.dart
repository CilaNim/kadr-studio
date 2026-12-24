import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/bridge.dart';
import '../../core/models.dart';
import '../../core/theme.dart';
import '../audio/audio_panel.dart';
import '../automontage/automontage_sheet.dart';
import '../color/color_panel.dart';
import '../export/export_sheet.dart';
import '../overlay/overlay_panel.dart';
import '../speed/speed_panel.dart';
import '../storage/save_destination_dialog.dart';
import '../timeline/timeline_widget.dart';
import 'context_toolbar.dart';
import 'preview_stage.dart';

/// Adaptive portrait & landscape non-linear editor screen.
class EditorScreen extends ConsumerStatefulWidget {
  const EditorScreen({super.key});

  @override
  ConsumerState<EditorScreen> createState() => _EditorScreenState();
}

class _EditorScreenState extends ConsumerState<EditorScreen> with WidgetsBindingObserver {
  static const List<int> _fpsChoices = [24, 25, 30, 50, 60];

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    Future.microtask(() {
      ref.read(engineBridgeProvider).initializePreviewTexture();
    });
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    final bridge = ref.read(engineBridgeProvider);
    if (state == AppLifecycleState.paused || state == AppLifecycleState.inactive) {
      bridge.handleAppLifecycle(true);
    } else if (state == AppLifecycleState.resumed) {
      bridge.handleAppLifecycle(false);
    }
  }

  Future<void> _showAspectPicker() async {
    final strings = ref.read(stringsProvider);
    final bridge = ref.read(engineBridgeProvider);

    await showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      builder: (ctx) {
        return Consumer(
          builder: (ctx, sheetRef, _) {
            final snap = sheetRef.watch(currentSnapshotProvider);
            return SafeArea(
              child: SingleChildScrollView(
                padding: const EdgeInsets.all(16),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Row(
                      children: [
                        Text(strings.ratio, style: const TextStyle(fontSize: 16, fontWeight: FontWeight.w700)),
                        const Spacer(),
                        IconButton(
                          padding: EdgeInsets.zero,
                          constraints: const BoxConstraints(),
                          icon: const Icon(Icons.check_rounded, color: KadrColors.accentYellow),
                          onPressed: () => Navigator.of(ctx).pop(),
                        ),
                      ],
                    ),
                    const SizedBox(height: 12),
                    Wrap(
                      spacing: 8,
                      runSpacing: 8,
                      children: KadrAspectRatio.values.map((r) {
                        final active = r == snap.aspectRatio;
                        return ChoiceChip(
                          label: Text(r.label),
                          selected: active,
                          selectedColor: KadrColors.accentYellow,
                          labelStyle: TextStyle(color: active ? KadrColors.canvas : KadrColors.textPrimary),
                          onSelected: (_) async {
                            if (r == KadrAspectRatio.custom) {
                              Navigator.of(ctx).pop();
                              await _showCustomSizeDialog();
                            } else {
                              await bridge.setAspectRatio(r);
                            }
                          },
                        );
                      }).toList(),
                    ),
                    const SizedBox(height: 14),
                    Text(strings.background, style: const TextStyle(fontSize: 13, fontWeight: FontWeight.w600)),
                    const SizedBox(height: 8),
                    Row(
                      children: [
                        ChoiceChip(
                          label: Text(strings.bgColor),
                          selected: snap.canvasBackground.kind == CanvasBgKind.color,
                          onSelected: (_) => bridge.setCanvasBackground(
                            const CanvasBackground(kind: CanvasBgKind.color, primaryColor: 0xFF000000),
                          ),
                        ),
                        const SizedBox(width: 8),
                        ChoiceChip(
                          label: Text(strings.bgGradient),
                          selected: snap.canvasBackground.kind == CanvasBgKind.gradient,
                          onSelected: (_) => bridge.setCanvasBackground(
                            const CanvasBackground(
                              kind: CanvasBgKind.gradient,
                              primaryColor: 0xFF1F2A44,
                              secondaryColor: 0xFF0D0D0E,
                            ),
                          ),
                        ),
                        const SizedBox(width: 8),
                        ChoiceChip(
                          label: Text(strings.bgBlur),
                          selected: snap.canvasBackground.kind == CanvasBgKind.blurSource,
                          onSelected: (_) => bridge.setCanvasBackground(
                            const CanvasBackground(kind: CanvasBgKind.blurSource, primaryColor: 0xFF202026),
                          ),
                        ),
                      ],
                    ),
                    const SizedBox(height: 14),
                    Text(strings.fpsLabel, style: const TextStyle(fontSize: 13, fontWeight: FontWeight.w600)),
                    const SizedBox(height: 8),
                    Row(
                      children: _fpsChoices.map((fps) {
                        final active = fps == snap.fps;
                        return Padding(
                          padding: const EdgeInsets.only(right: 6),
                          child: ChoiceChip(
                            label: Text('$fps'),
                            selected: active,
                            selectedColor: KadrColors.accentCyan,
                            labelStyle: TextStyle(color: active ? KadrColors.canvas : KadrColors.textPrimary),
                            onSelected: (_) => bridge.setFps(fps),
                          ),
                        );
                      }).toList(),
                    ),
                  ],
                ),
              ),
            );
          },
        );
      },
    );
  }

  Future<void> _showCustomSizeDialog() async {
    final snap = ref.read(currentSnapshotProvider);
    final strings = ref.read(stringsProvider);
    final wCtrl = TextEditingController(text: snap.customWidth.toString());
    final hCtrl = TextEditingController(text: snap.customHeight.toString());
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        backgroundColor: KadrColors.surface,
        title: Text(strings.customSize),
        content: Row(
          children: [
            Expanded(
              child: TextField(
                controller: wCtrl,
                keyboardType: TextInputType.number,
                decoration: InputDecoration(labelText: strings.width),
              ),
            ),
            const SizedBox(width: 12),
            Expanded(
              child: TextField(
                controller: hCtrl,
                keyboardType: TextInputType.number,
                decoration: InputDecoration(labelText: strings.height),
              ),
            ),
          ],
        ),
        actions: [
          TextButton(onPressed: () => Navigator.of(ctx).pop(false), child: Text(strings.cancel)),
          FilledButton(onPressed: () => Navigator.of(ctx).pop(true), child: Text(strings.apply)),
        ],
      ),
    );
    if (ok == true) {
      final w = int.tryParse(wCtrl.text) ?? snap.customWidth;
      final h = int.tryParse(hCtrl.text) ?? snap.customHeight;
      await ref.read(engineBridgeProvider).setAspectRatio(
            KadrAspectRatio.custom,
            customWidth: w.clamp(120, 7680).toInt(),
            customHeight: h.clamp(120, 7680).toInt(),
          );
    }
  }

  void _openAutoMontageSheet() {
    showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      builder: (_) => const AutoMontageSheet(),
    );
  }

  void _openExportSheet() {
    showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      builder: (_) => const ExportSheet(),
    );
  }

  @override
  Widget build(BuildContext context) {
    final snap = ref.watch(currentSnapshotProvider);
    final strings = ref.watch(stringsProvider);
    final bridge = ref.read(engineBridgeProvider);
    final activePanel = ref.watch(activePanelProvider);
    final fullscreen = ref.watch(fullscreenPreviewProvider);

    final bottomPanel = switch (activePanel) {
      EditorPanel.speed => const SpeedPanel(),
      EditorPanel.color => const ColorPanel(),
      EditorPanel.audio => const AudioPanel(),
      EditorPanel.overlay => const OverlayPanel(),
      EditorPanel.none => const ContextToolbar(),
    };

    return PopScope(
      onPopInvokedWithResult: (didPop, _) {
        if (didPop) {
          bridge.onExitEditor();
        }
      },
      child: Scaffold(
      backgroundColor: KadrColors.canvas,
      body: SafeArea(
        child: Column(
          children: [
            // Save / storage notice banner
            if (snap.saveNotice != null)
              Container(
                padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
                color: snap.saveNotice!.isWarning ? const Color(0xFF3B2810) : const Color(0xFF132C20),
                child: Row(
                  children: [
                    Icon(
                      snap.saveNotice!.isWarning ? Icons.warning_amber_rounded : Icons.check_circle_outline_rounded,
                      size: 16,
                      color: snap.saveNotice!.isWarning ? KadrColors.accentYellow : KadrColors.success,
                    ),
                    const SizedBox(width: 6),
                    Expanded(
                      child: Text(
                        strings.isRu ? snap.saveNotice!.messageRu : snap.saveNotice!.messageEn,
                        style: const TextStyle(fontSize: 11.5),
                      ),
                    ),
                    if (snap.saveNotice!.canChangeFolder) ...[
                      TextButton(
                        style: TextButton.styleFrom(padding: const EdgeInsets.symmetric(horizontal: 6), minimumSize: Size.zero),
                        onPressed: () {
                          bridge.clearSaveNotice();
                          bridge.saveProjectWithDestination(mode: SaveDestinationKind.externalFolder);
                        },
                        child: Text(strings.changeFolder, style: const TextStyle(fontSize: 10.5, color: KadrColors.accentYellow)),
                      ),
                      TextButton(
                        style: TextButton.styleFrom(padding: const EdgeInsets.symmetric(horizontal: 6), minimumSize: Size.zero),
                        onPressed: () {
                          bridge.clearSaveNotice();
                          bridge.setStoragePreferences(
                            snap.storagePreferences.copyWith(projectMode: SaveDestinationKind.appInternal),
                          );
                        },
                        child: Text(strings.appInternalStorage, style: const TextStyle(fontSize: 10.5, color: KadrColors.accentCyan)),
                      ),
                    ],
                    IconButton(
                      padding: EdgeInsets.zero,
                      constraints: const BoxConstraints(),
                      icon: const Icon(Icons.close_rounded, size: 16, color: KadrColors.textSecondary),
                      onPressed: bridge.clearSaveNotice,
                    ),
                  ],
                ),
              ),
            // Top bar
            Container(
              height: 48,
              padding: const EdgeInsets.symmetric(horizontal: 6),
              decoration: const BoxDecoration(
                color: KadrColors.canvas,
                border: Border(bottom: BorderSide(color: KadrColors.divider)),
              ),
              child: Row(
                children: [
                  IconButton(
                    padding: EdgeInsets.zero,
                    constraints: const BoxConstraints.tightFor(width: 34, height: 34),
                    icon: const Icon(Icons.arrow_back_ios_new_rounded, size: 18),
                    onPressed: () async {
                      await bridge.onExitEditor();
                      if (context.mounted) Navigator.of(context).maybePop();
                    },
                  ),
                  InkWell(
                    onTap: _showAspectPicker,
                    borderRadius: BorderRadius.circular(KadrSpacing.radiusPill),
                    child: Container(
                      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 5),
                      decoration: BoxDecoration(
                        color: KadrColors.card,
                        borderRadius: BorderRadius.circular(KadrSpacing.radiusPill),
                      ),
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          Text(
                            '${snap.aspectRatio.label} · ${snap.fps}fps',
                            style: const TextStyle(fontSize: 11.5, fontWeight: FontWeight.w600),
                          ),
                          const SizedBox(width: 2),
                          const Icon(Icons.keyboard_arrow_down_rounded, size: 16),
                        ],
                      ),
                    ),
                  ),
                  const Spacer(),
                  GestureDetector(
                    onLongPress: () async {
                      final choice = await showProjectSaveDestinationDialog(context);
                      if (choice != null) {
                        await bridge.saveProjectWithDestination(
                          mode: choice.mode,
                          remember: choice.remember,
                        );
                      }
                    },
                    child: IconButton(
                      padding: EdgeInsets.zero,
                      constraints: const BoxConstraints.tightFor(width: 34, height: 34),
                      tooltip: strings.saveProject,
                      icon: const Icon(Icons.save_outlined, size: 20, color: KadrColors.textSecondary),
                      onPressed: () => bridge.saveProjectWithDestination(),
                    ),
                  ),
                  IconButton(
                    padding: EdgeInsets.zero,
                    constraints: const BoxConstraints.tightFor(width: 34, height: 34),
                    tooltip: strings.autoMontage,
                    icon: const Icon(Icons.auto_awesome_rounded, size: 20, color: KadrColors.accentYellow),
                    onPressed: _openAutoMontageSheet,
                  ),
                  IconButton(
                    padding: EdgeInsets.zero,
                    constraints: const BoxConstraints.tightFor(width: 34, height: 34),
                    tooltip: strings.undo,
                    icon: Icon(
                      Icons.undo_rounded,
                      size: 20,
                      color: snap.canUndo ? KadrColors.textPrimary : KadrColors.textMuted,
                    ),
                    onPressed: snap.canUndo ? bridge.undo : null,
                  ),
                  IconButton(
                    padding: EdgeInsets.zero,
                    constraints: const BoxConstraints.tightFor(width: 34, height: 34),
                    tooltip: strings.redo,
                    icon: Icon(
                      Icons.redo_rounded,
                      size: 20,
                      color: snap.canRedo ? KadrColors.textPrimary : KadrColors.textMuted,
                    ),
                    onPressed: snap.canRedo ? bridge.redo : null,
                  ),
                  const SizedBox(width: 4),
                  FilledButton(
                    style: FilledButton.styleFrom(
                      backgroundColor: KadrColors.accentYellow,
                      foregroundColor: KadrColors.canvas,
                      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
                      minimumSize: const Size(0, 32),
                    ),
                    onPressed: _openExportSheet,
                    child: Text(
                      strings.export,
                      style: const TextStyle(fontSize: 12.5, fontWeight: FontWeight.w700),
                    ),
                  ),
                  const SizedBox(width: 4),
                ],
              ),
            ),
            // Main adaptive workspace
            Expanded(
              child: fullscreen
                  ? const PreviewStage()
                  : OrientationBuilder(
                      builder: (context, orientation) {
                        if (orientation == Orientation.landscape) {
                          return Row(
                            children: [
                              const Expanded(flex: 5, child: PreviewStage()),
                              Container(width: 1, color: KadrColors.divider),
                              Expanded(
                                flex: 6,
                                child: Column(
                                  children: [
                                    const Expanded(child: TimelineWidget()),
                                    bottomPanel,
                                  ],
                                ),
                              ),
                            ],
                          );
                        }
                        return Column(
                          children: [
                            const Expanded(flex: 5, child: PreviewStage()),
                            const SizedBox(height: 162, child: TimelineWidget()),
                            bottomPanel,
                          ],
                        );
                      },
                    ),
            ),
          ],
        ),
      ),
      ),
    );
  }
}
