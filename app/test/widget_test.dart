import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kadr_studio/core/bridge.dart';
import 'package:kadr_studio/core/models.dart';
import 'package:kadr_studio/core/theme.dart';
import 'package:kadr_studio/features/automontage/automontage_sheet.dart';
import 'package:kadr_studio/features/color/color_panel.dart';
import 'package:kadr_studio/features/editor/context_toolbar.dart';
import 'package:kadr_studio/features/editor/editor_screen.dart';
import 'package:kadr_studio/features/editor/preview_stage.dart';
import 'package:kadr_studio/features/export/export_sheet.dart';
import 'package:kadr_studio/features/ml/ml_models_sheet.dart';
import 'package:kadr_studio/features/speed/speed_panel.dart';
import 'package:kadr_studio/features/storage/save_destination_dialog.dart';
import 'package:kadr_studio/features/timeline/thumbnail_cache.dart';
import 'package:kadr_studio/features/timeline/timeline_math.dart';
import 'package:kadr_studio/main.dart';

void main() {
  group('Theme tokens', () {
    test('uses VN-style dark pure canvas and high-contrast accents', () {
      final theme = buildKadrDarkTheme();
      expect(theme.brightness, Brightness.dark);
      expect(theme.scaffoldBackgroundColor, const Color(0xFF0D0D0E));
      expect(theme.colorScheme.surface, const Color(0xFF1A1A1C));
      expect(theme.colorScheme.primary, const Color(0xFFF5C518));
      expect(theme.colorScheme.secondary, const Color(0xFF00D1FF));
    });
  });

  group('TimelineMath', () {
    test('formats exact MM:SS.ff timecodes', () {
      expect(TimelineMath.formatTimecode(0, 30), '00:00.00');
      expect(TimelineMath.formatTimecode(400000, 30), '00:00.12');
      expect(TimelineMath.formatTimecode(65500000, 30), '01:05.15');
    });

    test('zoom clamps and compact overview triggers at <= 10 px/s', () {
      expect(TimelineMath.clampZoom(0.01), TimelineMath.minPxPerSec);
      expect(TimelineMath.clampZoom(2000.0), TimelineMath.maxPxPerSec);
      expect(TimelineMath.isCompactOverview(10.0), true);
      expect(TimelineMath.isCompactOverview(5.0), true);
      expect(TimelineMath.isCompactOverview(10.5), false);
      expect(TimelineMath.selectMipLevel(10), MipLevel.overview16px);
      expect(TimelineMath.selectMipLevel(64), MipLevel.medium4px);
      expect(TimelineMath.selectMipLevel(200), MipLevel.detail1px);
    });

    test('magnetic beat snapping and cut-boundary crossing', () {
      final snapped = TimelineMath.snapTime(
        candidateUs: 1050000,
        beatMarkersUs: const [1000000, 2000000],
        beatSnapEnabled: true,
        pxPerSec: 100,
      );
      expect(snapped.snapped, true);
      expect(snapped.timeUs, 1000000);

      expect(TimelineMath.crossedCutBoundary(3900000, 4300000, const [0, 4200000, 8000000]), true);
      expect(TimelineMath.crossedCutBoundary(1000000, 2000000, const [0, 4200000, 8000000]), false);
    });

    test('90-degree rotation magnetic snap within +-3 deg', () {
      expect(TimelineMath.snapRotation90(88.2).snapped, true);
      expect(TimelineMath.snapRotation90(88.2).targetAngle, 90);
      expect(TimelineMath.snapRotation90(181.5).targetAngle, 180);
      expect(TimelineMath.snapRotation90(358.9).targetAngle, 0);
      expect(TimelineMath.snapRotation90(45.0).snapped, false);
    });
  });

  group('ThumbnailTileCache', () {
    test('falls back to nearest cached neighbor without flicker', () {
      final cache = ThumbnailTileCache(maxEntries: 8);
      cache.ensureFilmstripTile('c1', 0, 100);
      final hit = cache.getOrNearest('c1', 500000);
      expect(hit.tile, isNotNull);
      expect(hit.isFallback, true);
      expect(hit.tile!.timeUs, 0);
    });
  });

  group('Models & Content Counts', () {
    test('exposes 13 active transitions, 12 active FX, 15 title templates, 12 stickers, 8 SFX', () {
      expect(TransitionKind.values.length - 1, 13);
      expect(FxKind.values.length - 1, 12);
      expect(kStarterFonts.length, 7);
      expect(kStarterTitleTemplates.length, 15);
      expect(kStarterStickers.length, 12);
      expect(kStarterSfx.length, 8);
    });

    test('export file size estimate scales linearly with duration and bitrate', () {
      const settings = ExportSettings(videoBitrateMbps: 20, audioBitrateKbps: 192);
      final size10s = settings.estimateSizeMb(10 * 1000000);
      final size20s = settings.estimateSizeMb(20 * 1000000);
      expect(size10s, greaterThan(20.0));
      expect((size20s / size10s), closeTo(2.0, 0.02));
    });

    test('speed curve presets stay within valid bounds', () {
      for (final preset in SpeedPreset.values) {
        final pts = SpeedConfig.presetPoints(preset);
        expect(pts.length, inInclusiveRange(2, 12));
        expect(pts.first.x, 0.0);
        expect(pts.last.x, 1.0);
        for (final p in pts) {
          expect(p.y, inInclusiveRange(0.1, 8.0));
        }
      }
    });
  });

  group('Widgets & UX Guarantees', () {
    testWidgets('maskEditActiveProvider isolates mask mode from default transform mode', (tester) async {
      final container = ProviderContainer();
      addTearDown(container.dispose);
      expect(container.read(maskEditActiveProvider), false);
      container.read(maskEditActiveProvider.notifier).state = true;
      expect(container.read(maskEditActiveProvider), true);
      container.read(maskEditActiveProvider.notifier).state = false;
      expect(container.read(maskEditActiveProvider), false);
    });

    testWidgets('context toolbar keeps exact 64px height across all selection types', (tester) async {
      final bridge = KadrEngineBridge();
      addTearDown(bridge.dispose);
      await tester.pumpWidget(
        ProviderScope(
          overrides: [engineBridgeProvider.overrideWithValue(bridge)],
          child: MaterialApp(
            theme: buildKadrDarkTheme(),
            home: const Scaffold(body: Align(alignment: Alignment.bottomCenter, child: ContextToolbar())),
          ),
        ),
      );

      // Selected Video
      await tester.pumpAndSettle();
      expect(tester.getSize(find.byType(ContextToolbar)).height, 64.0);

      // None
      bridge.selectClip(null);
      await tester.pumpAndSettle();
      expect(tester.getSize(find.byType(ContextToolbar)).height, 64.0);

      // Audio
      bridge.selectClip('audio_1');
      await tester.pumpAndSettle();
      expect(tester.getSize(find.byType(ContextToolbar)).height, 64.0);

      // Text
      bridge.addClip(trackKind: TrackKind.text, kind: ClipKind.text, label: 'Title');
      await tester.pump();
      expect(tester.getSize(find.byType(ContextToolbar)).height, 64.0);

      // Sticker
      bridge.addClip(trackKind: TrackKind.overlay, kind: ClipKind.sticker, label: 'Star');
      await tester.pump();
      expect(tester.getSize(find.byType(ContextToolbar)).height, 64.0);
    });

    testWidgets('renders projects screen with recovery banner', (tester) async {
      await tester.pumpWidget(const ProviderScope(child: KadrApp()));
      await tester.pumpAndSettle();
      expect(find.text('Kadr'), findsOneWidget);
      expect(find.text('Evening Reel'), findsOneWidget);
    });

    testWidgets('speed panel toggles curve mode cleanly', (tester) async {
      final bridge = KadrEngineBridge();
      await tester.pumpWidget(
        ProviderScope(
          overrides: [engineBridgeProvider.overrideWithValue(bridge)],
          child: MaterialApp(
            theme: buildKadrDarkTheme(),
            home: const Scaffold(body: SpeedPanel()),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.text('1.00x'), findsOneWidget);
    });

    testWidgets('color panel switches between tabs cleanly', (tester) async {
      final bridge = KadrEngineBridge();
      await tester.pumpWidget(
        ProviderScope(
          overrides: [engineBridgeProvider.overrideWithValue(bridge)],
          child: MaterialApp(
            theme: buildKadrDarkTheme(),
            home: const Scaffold(body: ColorPanel()),
          ),
        ),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.text('HSL'));
      await tester.pumpAndSettle();
      expect(find.text('Красн.'), findsOneWidget);
    });

    testWidgets('export sheet displays resolution, fps, bitrate and estimate', (tester) async {
      final bridge = KadrEngineBridge();
      await tester.pumpWidget(
        ProviderScope(
          overrides: [engineBridgeProvider.overrideWithValue(bridge)],
          child: MaterialApp(
            theme: buildKadrDarkTheme(),
            home: const Scaffold(body: ExportSheet()),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.text('720p'), findsOneWidget);
      expect(find.text('4K'), findsOneWidget);
      expect(find.text('60'), findsOneWidget);
      expect(find.textContaining('MB'), findsOneWidget);
    });

    testWidgets('ml models sheet lists all 6 on-demand models', (tester) async {
      final bridge = KadrEngineBridge();
      addTearDown(bridge.dispose);
      await tester.pumpWidget(
        ProviderScope(
          overrides: [engineBridgeProvider.overrideWithValue(bridge)],
          child: MaterialApp(
            theme: buildKadrDarkTheme(),
            home: const Scaffold(body: MlModelsSheet()),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.text('Whisper Tiny'), findsOneWidget);
      expect(find.text('Whisper Small'), findsOneWidget);
      expect(find.text('RVM Auto Cutout'), findsOneWidget);
      await tester.scrollUntilVisible(find.text('Selfie Segmentation'), 120);
      expect(find.text('Selfie Segmentation'), findsOneWidget);
      await tester.scrollUntilVisible(find.text('Auto-Montage Scorer'), 120);
      expect(find.text('Auto-Montage Scorer'), findsOneWidget);
    });

    testWidgets('aspect/background/fps sheet updates live without closing', (tester) async {
      final bridge = KadrEngineBridge();
      addTearDown(bridge.dispose);
      await tester.pumpWidget(
        ProviderScope(
          overrides: [engineBridgeProvider.overrideWithValue(bridge)],
          child: MaterialApp(
            theme: buildKadrDarkTheme(),
            home: const EditorScreen(),
          ),
        ),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.textContaining('9:16'));
      await tester.pumpAndSettle();

      await tester.tap(find.text('16:9'));
      await tester.pumpAndSettle();
      expect(bridge.snapshot.aspectRatio, KadrAspectRatio.r16x9);
      // Sheet stays open for instant switching
      expect(find.text('Градиент'), findsOneWidget);

      await tester.tap(find.text('Градиент'));
      await tester.pumpAndSettle();
      expect(bridge.snapshot.canvasBackground.kind, CanvasBgKind.gradient);

      await tester.tap(find.text('60'));
      await tester.pumpAndSettle();
      expect(bridge.snapshot.fps, 60);
    });

    testWidgets('ColorPanel Cancel rolls back and Done commits single undo step', (tester) async {
      final bridge = KadrEngineBridge();
      addTearDown(bridge.dispose);
      await tester.pumpWidget(
        ProviderScope(
          overrides: [engineBridgeProvider.overrideWithValue(bridge)],
          child: MaterialApp(
            theme: buildKadrDarkTheme(),
            home: const Scaffold(body: ColorPanel()),
          ),
        ),
      );
      await tester.pumpAndSettle();
      final clipId = bridge.snapshot.selectedClipId!;
      expect(bridge.snapshot.selectedClip!.colorGrade.adjust.exposure, 0.0);

      // Mutate inside edit session then Cancel -> rolled back, no undo step
      bridge.setColorGrade(
        clipId,
        const ColorGrade(adjust: ColorAdjust(exposure: 0.5)),
      );
      await tester.pumpAndSettle();
      expect(bridge.snapshot.selectedClip!.colorGrade.adjust.exposure, 0.5);

      await tester.tap(find.byIcon(Icons.close_rounded));
      await tester.pumpAndSettle();
      expect(bridge.snapshot.selectedClip!.colorGrade.adjust.exposure, 0.0);
      expect(bridge.snapshot.canUndo, false);

      // Start new session, make two edits, Done -> single undo step
      bridge.beginEditSession();
      bridge.setColorGrade(
        clipId,
        const ColorGrade(adjust: ColorAdjust(exposure: 0.3)),
      );
      bridge.setColorGrade(
        clipId,
        const ColorGrade(adjust: ColorAdjust(exposure: 0.7)),
      );
      bridge.commitEditSession();
      await tester.pump();
      expect(bridge.snapshot.selectedClip!.colorGrade.adjust.exposure, 0.7);
      expect(bridge.snapshot.canUndo, true);
      bridge.undo();
      await tester.pump();
      expect(bridge.snapshot.selectedClip!.colorGrade.adjust.exposure, 0.0);
    });

    test('RGB curves channel switch preserves all 4 channels independently', () {
      const base = RgbCurves();
      final edited = base
          .withChannel(
            CurveChannel.red,
            const [CurvePoint(0, 0), CurvePoint(0.5, 0.7), CurvePoint(1, 1)],
          )
          .withChannel(
            CurveChannel.blue,
            const [CurvePoint(0, 0), CurvePoint(0.5, 0.3), CurvePoint(1, 1)],
          );
      expect(edited.master.length, 2);
      expect(edited.red.length, 3);
      expect(edited.green.length, 2);
      expect(edited.blue.length, 3);
      expect(edited.red[1].y, 0.7);
      expect(edited.blue[1].y, 0.3);
    });

    testWidgets('Auto-Montage builds cut, re-rolls seed, and supports single Undo', (tester) async {
      final bridge = KadrEngineBridge();
      addTearDown(bridge.dispose);
      final initialCount = bridge.snapshot.mainClips.length;

      await tester.pumpWidget(
        ProviderScope(
          overrides: [engineBridgeProvider.overrideWithValue(bridge)],
          child: MaterialApp(
            theme: buildKadrDarkTheme(),
            home: const Scaffold(body: AutoMontageSheet()),
          ),
        ),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.text('Собрать ролик'));
      await tester.pump(const Duration(milliseconds: 600));
      await tester.pumpAndSettle();

      expect(bridge.snapshot.autoMontageProgress.completed, true);
      final firstSeed = bridge.snapshot.autoMontageProgress.lastSeed;
      expect(bridge.snapshot.mainClips.length, greaterThan(0));

      await tester.tap(find.text('Другой вариант (Re-roll)'));
      await tester.pump(const Duration(milliseconds: 600));
      await tester.pumpAndSettle();
      expect(bridge.snapshot.autoMontageProgress.lastSeed, firstSeed + 1);

      // Single Undo rolls back the rerolled montage, second Undo back to initial clips
      bridge.undo();
      bridge.undo();
      await tester.pump();
      expect(bridge.snapshot.mainClips.length, initialCount);
    });

    testWidgets('save destination dialog returns selected mode and remember flag', (tester) async {
      final bridge = KadrEngineBridge();
      addTearDown(bridge.dispose);
      SaveDestinationChoice? picked;

      await tester.pumpWidget(
        ProviderScope(
          overrides: [engineBridgeProvider.overrideWithValue(bridge)],
          child: MaterialApp(
            theme: buildKadrDarkTheme(),
            home: Builder(
              builder: (context) => Scaffold(
                body: Center(
                  child: ElevatedButton(
                    onPressed: () async {
                      picked = await showProjectSaveDestinationDialog(context);
                    },
                    child: const Text('Open'),
                  ),
                ),
              ),
            ),
          ),
        ),
      );
      await tester.tap(find.text('Open'));
      await tester.pumpAndSettle();

      expect(find.text('Куда сохранить проект?'), findsOneWidget);
      await tester.tap(find.text('Выбрать папку на устройстве'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Запомнить этот выбор'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Готово'));
      await tester.pumpAndSettle();

      expect(picked, isNotNull);
      expect(picked!.mode, SaveDestinationKind.externalFolder);
      expect(picked!.remember, true);
    });

    testWidgets('export sheet switches export destination live', (tester) async {
      final bridge = KadrEngineBridge();
      addTearDown(bridge.dispose);
      await tester.pumpWidget(
        ProviderScope(
          overrides: [engineBridgeProvider.overrideWithValue(bridge)],
          child: MaterialApp(
            theme: buildKadrDarkTheme(),
            home: const Scaffold(body: ExportSheet()),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.text('В Галерею / Фото'), findsOneWidget);
      expect(find.text('Выбрать папку (Файлы)'), findsOneWidget);

      await tester.tap(find.text('Выбрать папку (Файлы)'));
      await tester.pumpAndSettle();
      expect(bridge.snapshot.storagePreferences.exportMode, ExportDestinationKind.externalFiles);
    });

    testWidgets('preview stage displays missing-file overlay with Replace button', (tester) async {
      final bridge = KadrEngineBridge();
      addTearDown(bridge.dispose);
      final missingClip = bridge.snapshot.selectedClip!.copyWith(mediaMissing: true);
      final snapWithMissing = bridge.snapshot.copyWith(
        clips: [missingClip, ...bridge.snapshot.clips.where((c) => c.id != missingClip.id)],
        selectedClipId: missingClip.id,
      );

      await tester.pumpWidget(
        ProviderScope(
          overrides: [
            engineBridgeProvider.overrideWithValue(bridge),
            currentSnapshotProvider.overrideWithValue(snapWithMissing),
          ],
          child: MaterialApp(
            theme: buildKadrDarkTheme(),
            home: const Scaffold(body: SizedBox(width: 360, height: 500, child: PreviewStage())),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.text('Файл не найден'), findsOneWidget);
      expect(find.text('Заменить'), findsOneWidget);
    });

    testWidgets('storage settings sheet updates default preferences', (tester) async {
      final bridge = KadrEngineBridge();
      addTearDown(bridge.dispose);
      await tester.pumpWidget(
        ProviderScope(
          overrides: [engineBridgeProvider.overrideWithValue(bridge)],
          child: MaterialApp(
            theme: buildKadrDarkTheme(),
            home: const Scaffold(body: StorageSettingsSheet()),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.text('Хранилище'), findsOneWidget);
      await tester.tap(find.text('Запомнить этот выбор'));
      await tester.pumpAndSettle();
      expect(bridge.snapshot.storagePreferences.rememberProjectChoice, true);

      await tester.tap(find.text('Выбрать папку (Файлы)'));
      await tester.pumpAndSettle();
      expect(bridge.snapshot.storagePreferences.exportMode, ExportDestinationKind.externalFiles);
    });

    test('undo clears dangling selectedClipId when undone clip no longer exists', () async {
      final bridge = KadrEngineBridge();
      addTearDown(bridge.dispose);
      await bridge.addClip(
        trackKind: TrackKind.overlay,
        kind: ClipKind.text,
        label: 'Temp Title',
      );
      final addedId = bridge.snapshot.selectedClipId;
      expect(addedId, isNotNull);
      await bridge.undo();
      expect(bridge.snapshot.selectedClipId, isNull);
    });

    test('openProject clears selection, undo stack, and running export state', () async {
      final bridge = KadrEngineBridge();
      addTearDown(bridge.dispose);
      await bridge.addClip(
        trackKind: TrackKind.overlay,
        kind: ClipKind.text,
        label: 'Before Switch',
      );
      expect(bridge.snapshot.selectedClipId, isNotNull);
      expect(bridge.snapshot.canUndo, isTrue);

      final targetId = bridge.snapshot.projects.first.id;
      await bridge.openProject(targetId);
      expect(bridge.snapshot.selectedClipId, isNull);
      expect(bridge.snapshot.canUndo, isFalse);
      expect(bridge.snapshot.exportProgress.running, isFalse);
      expect(bridge.snapshot.busyActions, isEmpty);
    });
  });
}
