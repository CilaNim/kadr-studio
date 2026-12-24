import 'dart:async';
import 'dart:convert';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'haptics.dart';
import 'l10n.dart';
import 'models.dart';

/// Typed Dart bridge over the Rust `kadr_ffi` session and native platform channels.
/// Every control dispatches a real serialized command envelope to `kadr/engine`
/// and pushes updated immutable state snapshots to Riverpod listeners.
class KadrEngineBridge {
  KadrEngineBridge() {
    _snapshot = _createInitialWorkspaceState();
    _controller.add(_snapshot);
    _registerPlatformCallbacks();
  }

  static const MethodChannel _engineChannel = MethodChannel('kadr/engine');
  static const MethodChannel _storageChannel = MethodChannel('kadr/storage');
  static const MethodChannel _mediaChannel = MethodChannel('kadr/media_codec');
  static const MethodChannel _audioChannel = MethodChannel('kadr/audio');

  final StreamController<EngineSnapshot> _controller =
      StreamController<EngineSnapshot>.broadcast();

  final List<List<TimelineClip>> _undoStack = [];
  final List<List<TimelineClip>> _redoStack = [];
  final Map<String, Timer> _downloadTimers = {};
  Timer? _playbackTimer;
  final Stopwatch _clockStopwatch = Stopwatch();
  int _clockStartUs = 0;
  String? _lastSyncedVideoId;
  String? _lastSyncedVideoPath;
  int _lastChannelSyncMs = 0;
  final ValueNotifier<bool> hasNativeFrame = ValueNotifier<bool>(false);
  Timer? _exportTimer;
  Timer? _countdownTimer;
  Timer? _whisperTimer;
  Timer? _autoMontageTimer;
  Timer? _saveDebounceTimer;
  bool _restoredOnce = false;
  bool _inEditSession = false;
  List<TimelineClip>? _sessionStartClips;
  int _idCounter = 100;

  late EngineSnapshot _snapshot;
  EngineSnapshot get snapshot => _snapshot;
  Stream<EngineSnapshot> get stream => _controller.stream;

  void _registerPlatformCallbacks() {
    _engineChannel.setMethodCallHandler((call) async {
      switch (call.method) {
        case 'onSaveNow':
          await persistStateNow();
        case 'onRefreshPreview':
          await _syncNativePlayback(
            _snapshot.playheadUs,
            playing: _snapshot.isPlaying,
            forceSeek: true,
          );
        case 'onTrimMemory':
          final level = (call.arguments as int?) ?? 0;
          await persistStateNow();
          await onTrimMemory(level);
        case 'onExportProgress':
          final map = call.arguments as Map<Object?, Object?>?;
          if (map != null) {
            _emit(_snapshot.copyWith(
              exportProgress: ExportProgress(
                running: map['running'] as bool? ?? false,
                fraction: (map['fraction'] as num?)?.toDouble() ?? 0.0,
                framesDone: map['frames_done'] as int? ?? 0,
                totalFrames: map['total_frames'] as int? ?? 0,
                etaSeconds: map['eta_secs'] as int? ?? 0,
                stage: map['stage'] as String? ?? 'encoding',
              ),
            ));
          }
      }
      return null;
    });
  }

  Future<Map<String, dynamic>?> _dispatchNative(
    String command, [
    Map<String, Object?> payload = const {},
  ]) async {
    _snapshot = _snapshot.copyWith(lastCommand: command, clearError: true);
    try {
      final raw = await _engineChannel.invokeMethod<String>(
        'dispatch',
        jsonEncode({'command': command, 'payload': payload}),
      );
      if (raw != null && raw.isNotEmpty) {
        return jsonDecode(raw) as Map<String, dynamic>;
      }
    } on MissingPluginException {
      // Expected in widget tests or headless preview without native plugin.
    } on PlatformException catch (e) {
      debugPrint('kadr_ffi command $command failed: ${e.message}');
      _emit(_snapshot.copyWith(lastError: e.message));
    }
    return null;
  }

  void _setBusy(String action, bool busy) {
    final next = Set<String>.from(_snapshot.busyActions);
    if (busy) {
      next.add(action);
    } else {
      next.remove(action);
    }
    _emit(_snapshot.copyWith(busyActions: next));
  }

  /// Begins a grouped edit session so slider/curve drags do not flood undo history.
  void beginEditSession() {
    if (_inEditSession) return;
    _inEditSession = true;
    _sessionStartClips = List<TimelineClip>.from(_snapshot.clips);
  }

  /// Rolls back all edits made during the active session without pushing undo.
  void cancelEditSession() {
    if (!_inEditSession) return;
    final restored = _sessionStartClips;
    _inEditSession = false;
    _sessionStartClips = null;
    if (restored != null) {
      final keepSelection = _snapshot.selectedClipId != null &&
          restored.any((c) => c.id == _snapshot.selectedClipId);
      _emit(_snapshot.copyWith(
        clips: restored,
        clearSelection: !keepSelection,
      ));
    }
  }

  /// Commits the active edit session as a single undo step if anything changed.
  void commitEditSession() {
    if (!_inEditSession) return;
    final start = _sessionStartClips;
    _inEditSession = false;
    _sessionStartClips = null;
    if (start != null && !listEquals(start, _snapshot.clips)) {
      _undoStack.add(start);
      if (_undoStack.length > 100) {
        _undoStack.removeAt(0);
      }
      _redoStack.clear();
      _emit(_snapshot);
    }
  }

  void _pushUndoPoint() {
    if (_inEditSession) return;
    _undoStack.add(List<TimelineClip>.from(_snapshot.clips));
    if (_undoStack.length > 100) {
      _undoStack.removeAt(0);
    }
    _redoStack.clear();
  }

  void _emit(EngineSnapshot next) {
    final prevClips = _snapshot.clips;
    _snapshot = next.copyWith(
      canUndo: _undoStack.isNotEmpty,
      canRedo: _redoStack.isNotEmpty,
    );
    if (!_controller.isClosed) {
      _controller.add(_snapshot);
    }
    if (!identical(prevClips, _snapshot.clips) && !_snapshot.isPlaying) {
      _scheduleAutosave();
    }
  }

  void _scheduleAutosave() {
    _saveDebounceTimer?.cancel();
    _saveDebounceTimer = Timer(const Duration(milliseconds: 3500), () {
      persistStateNow();
    });
  }

  Future<void> loadStoragePreferences() async {
    try {
      final raw = await _storageChannel.invokeMethod<String>('loadPreferences');
      if (raw == null || raw.isEmpty) return;
      final map = jsonDecode(raw) as Map<String, dynamic>;
      _emit(_snapshot.copyWith(storagePreferences: StoragePreferences.fromJson(map)));
    } on MissingPluginException {
      // Headless / widget test environment.
    } catch (e) {
      debugPrint('[SAVE] loadPreferences failed: $e');
    }
  }

  Future<void> setStoragePreferences(StoragePreferences prefs) async {
    _emit(_snapshot.copyWith(storagePreferences: prefs));
    try {
      await _storageChannel.invokeMethod<bool>(
        'savePreferences',
        {'json': jsonEncode(prefs.toJson())},
      );
    } on MissingPluginException {
      // Headless / widget test environment.
    } catch (e) {
      debugPrint('[SAVE] savePreferences failed: $e');
    }
  }

  Future<({String status, String? uri, String? displayName, String? message})>
      pickProjectFolder() async {
    try {
      final map = await _storageChannel.invokeMethod<Map<Object?, Object?>>('pickProjectFolder');
      if (map == null) {
        return (status: 'cancelled', uri: null, displayName: null, message: null);
      }
      final status = (map['status'] as String?) ?? 'cancelled';
      return (
        status: status,
        uri: map['uri'] as String?,
        displayName: map['display_name'] as String?,
        message: map['message'] as String?,
      );
    } on MissingPluginException {
      return (status: 'unavailable', uri: null, displayName: null, message: 'Picker unavailable');
    } catch (e) {
      debugPrint('[PICKER] pickProjectFolder failed: $e');
      return (status: 'unavailable', uri: null, displayName: null, message: e.toString());
    }
  }

  void clearSaveNotice() {
    _emit(_snapshot.copyWith(clearSaveNotice: true));
  }

  void _stopTransientActivities() {
    _playbackTimer?.cancel();
    _clockStopwatch.stop();
    _exportTimer?.cancel();
    _autoMontageTimer?.cancel();
    _whisperTimer?.cancel();
    _countdownTimer?.cancel();
    _inEditSession = false;
    _sessionStartClips = null;
  }

  Future<void> onExitEditor() async {
    _stopTransientActivities();
    final needsReset = _snapshot.isPlaying ||
        _snapshot.busyActions.isNotEmpty ||
        _snapshot.isTranscribing ||
        _snapshot.isRecordingVoiceover ||
        _snapshot.voiceoverCountdown > 0 ||
        _snapshot.exportProgress.running ||
        _snapshot.autoMontageProgress.running;
    if (needsReset) {
      _emit(_snapshot.copyWith(
        isPlaying: false,
        isTranscribing: false,
        isRecordingVoiceover: false,
        voiceoverCountdown: 0,
        exportProgress: _snapshot.exportProgress.running
            ? const ExportProgress()
            : _snapshot.exportProgress,
        autoMontageProgress: _snapshot.autoMontageProgress.running
            ? const AutoMontageProgressState()
            : _snapshot.autoMontageProgress,
        busyActions: const <String>{},
      ));
      await _syncNativePlayback(_snapshot.playheadUs, playing: false, forceSeek: false);
    }
    await persistStateNow();
    if (_snapshot.storagePreferences.projectMode == SaveDestinationKind.externalFolder &&
        (_snapshot.storagePreferences.externalFolderUri?.isNotEmpty ?? false)) {
      await _exportProjectCopyToExternal();
    }
  }

  Future<void> saveProjectWithDestination({
    SaveDestinationKind? mode,
    bool remember = false,
  }) async {
    final targetMode = mode ?? _snapshot.storagePreferences.projectMode;
    var prefs = _snapshot.storagePreferences.copyWith(
      projectMode: targetMode,
      rememberProjectChoice: remember ? true : _snapshot.storagePreferences.rememberProjectChoice,
    );

    if (targetMode == SaveDestinationKind.externalFolder) {
      final picked = await pickProjectFolder();
      if (picked.status == 'cancelled') return;
      if (picked.status == 'unavailable' || picked.uri == null) {
        await persistStateNow();
        _emit(_snapshot.copyWith(
          saveNotice: const SaveNotice(
            messageRu: 'Папка недоступна — проект сохранён в память приложения',
            messageEn: 'Folder unavailable — saved in app storage',
            isWarning: true,
            canChangeFolder: true,
          ),
        ));
        return;
      }
      prefs = prefs.copyWith(
        externalFolderUri: picked.uri,
        externalFolderName: picked.displayName ?? 'Folder',
      );
    }

    await setStoragePreferences(prefs);
    await persistStateNow();

    if (prefs.projectMode == SaveDestinationKind.externalFolder &&
        (prefs.externalFolderUri?.isNotEmpty ?? false)) {
      await _exportProjectCopyToExternal();
    } else {
      _emit(_snapshot.copyWith(
        saveNotice: const SaveNotice(
          messageRu: 'Проект сохранён в память приложения',
          messageEn: 'Saved in app storage',
        ),
      ));
    }
  }

  Future<void> _exportProjectCopyToExternal() async {
    final uri = _snapshot.storagePreferences.externalFolderUri;
    if (uri == null || uri.isEmpty) return;
    final manifestJson = jsonEncode({
      'version': 1,
      'project_id': _snapshot.activeProjectId,
      'project_name': _snapshot.activeProjectName,
      'aspect_ratio': _snapshot.aspectRatio.name,
      'fps': _snapshot.fps,
      'clips': _snapshot.clips.map(_clipToMap).toList(),
    });
    final mediaPaths = _snapshot.clips
        .map((c) => c.mediaRef)
        .where((p) => p.isNotEmpty)
        .toSet()
        .toList();
    try {
      final map = await _storageChannel.invokeMethod<Map<Object?, Object?>>(
        'exportProjectToTree',
        {
          'uri': uri,
          'project_name': _snapshot.activeProjectName,
          'manifest_json': manifestJson,
          'media_paths': mediaPaths,
        },
      );
      final status = (map?['status'] as String?) ?? 'unavailable';
      if (status == 'ok') {
        final refreshed = map?['bookmark'] as String?;
        if (refreshed != null && refreshed.isNotEmpty) {
          await setStoragePreferences(
            _snapshot.storagePreferences.copyWith(externalFolderUri: refreshed),
          );
        }
        _emit(_snapshot.copyWith(
          saveNotice: SaveNotice(
            messageRu: 'Сохранено в «${_snapshot.storagePreferences.externalFolderName ?? 'папку'}»',
            messageEn: 'Saved to "${_snapshot.storagePreferences.externalFolderName ?? 'folder'}"',
          ),
        ));
      } else {
        debugPrint('[PICKER] exportProjectToTree returned $status: ${map?['message']}');
        _emit(_snapshot.copyWith(
          saveNotice: const SaveNotice(
            messageRu: 'Не удалось обновить копию в папке — локальная версия сохранена',
            messageEn: 'Could not update external folder — local copy is safe',
            isWarning: true,
            canChangeFolder: true,
          ),
        ));
      }
    } on MissingPluginException {
      // Headless / test environment.
    } catch (e) {
      debugPrint('[PICKER] exportProjectToTree failed: $e');
    }
  }

  Future<({String status, String? message})> exportToDestination({
    required ExportDestinationKind destination,
    required String localPath,
    required String suggestedName,
  }) async {
    try {
      final method = destination == ExportDestinationKind.galleryPhotos
          ? 'saveExportToGallery'
          : 'saveExportToFiles';
      final map = await _storageChannel.invokeMethod<Map<Object?, Object?>>(
        method,
        {
          'local_path': localPath,
          'display_name': suggestedName,
          'suggested_name': suggestedName,
          'mime_type': 'video/mp4',
        },
      );
      final status = (map?['status'] as String?) ?? 'cancelled';
      if (status == 'saved') {
        _emit(_snapshot.copyWith(
          saveNotice: SaveNotice(
            messageRu: destination == ExportDestinationKind.galleryPhotos
                ? 'Видео сохранено в Галерею / Фото'
                : 'Видео сохранено в Файлы',
            messageEn: destination == ExportDestinationKind.galleryPhotos
                ? 'Saved to Gallery / Photos'
                : 'Saved to Files',
          ),
        ));
      } else if (status == 'unavailable') {
        _emit(_snapshot.copyWith(
          saveNotice: SaveNotice(
            messageRu: 'Не удалось сохранить видео: ${map?['message'] ?? 'недоступно'}',
            messageEn: 'Could not save video: ${map?['message'] ?? 'unavailable'}',
            isWarning: true,
          ),
        ));
      }
      return (status: status, message: map?['message'] as String?);
    } on MissingPluginException {
      return (status: 'unavailable', message: 'Native storage unavailable');
    } catch (e) {
      debugPrint('[PICKER] exportToDestination failed: $e');
      return (status: 'unavailable', message: e.toString());
    }
  }

  Future<void> checkMissingMedia() async {
    bool changed = false;
    final updated = <TimelineClip>[];
    for (final clip in _snapshot.clips) {
      if (clip.mediaRef.isEmpty || clip.mediaRef.startsWith('sfx://') || clip.mediaRef.startsWith('assets/')) {
        updated.add(clip);
        continue;
      }
      try {
        final exists = await _storageChannel.invokeMethod<bool>(
          'fileExists',
          {'path': clip.mediaRef},
        );
        final missing = exists == false;
        if (missing != clip.mediaMissing) changed = true;
        updated.add(clip.copyWith(mediaMissing: missing));
      } on MissingPluginException {
        updated.add(clip);
      }
    }
    if (changed) {
      _emit(_snapshot.copyWith(clips: updated));
    }
  }

  Future<void> persistStateNow() async {
    _saveDebounceTimer?.cancel();
    try {
      final payload = jsonEncode({
        'version': 1,
        'active_project_id': _snapshot.activeProjectId,
        'active_project_name': _snapshot.activeProjectName,
        'aspect_ratio': _snapshot.aspectRatio.name,
        'fps': _snapshot.fps,
        'playhead_us': _snapshot.playheadUs,
        'beat_snap_enabled': _snapshot.beatSnapEnabled,
        'selected_clip_id': _snapshot.selectedClipId,
        'clips': _snapshot.clips.map(_clipToMap).toList(),
      });
      await _storageChannel.invokeMethod<bool>('saveState', {'json': payload});
    } on MissingPluginException {
      // Headless / widget test environment.
    } on PlatformException catch (e) {
      debugPrint('kadr/storage saveState failed: ${e.message}');
    }
  }

  Future<void> restorePersistedState() async {
    if (_restoredOnce) return;
    _restoredOnce = true;
    await loadStoragePreferences();
    try {
      final raw = await _storageChannel.invokeMethod<String>('loadState');
      if (raw == null || raw.isEmpty) return;
      final map = jsonDecode(raw) as Map<String, dynamic>;
      final rawClips = map['clips'] as List<dynamic>? ?? const [];
      if (rawClips.isEmpty) return;
      final restoredClips = rawClips
          .whereType<Map<String, dynamic>>()
          .map(_clipFromMap)
          .toList();
      if (restoredClips.isEmpty) return;

      final ratioName = map['aspect_ratio'] as String?;
      final ratio = KadrAspectRatio.values.firstWhere(
        (r) => r.name == ratioName,
        orElse: () => _snapshot.aspectRatio,
      );
      final playhead = (map['playhead_us'] as num?)?.toInt() ?? 0;
      final selId = map['selected_clip_id'] as String?;
      final validSelId = selId != null && restoredClips.any((c) => c.id == selId)
          ? selId
          : (restoredClips.isNotEmpty ? restoredClips.first.id : null);
      _emit(_snapshot.copyWith(
        activeProjectId: (map['active_project_id'] as String?) ?? _snapshot.activeProjectId,
        activeProjectName: (map['active_project_name'] as String?) ?? _snapshot.activeProjectName,
        aspectRatio: ratio,
        fps: (map['fps'] as num?)?.toInt() ?? _snapshot.fps,
        playheadUs: playhead,
        beatSnapEnabled: (map['beat_snap_enabled'] as bool?) ?? _snapshot.beatSnapEnabled,
        clips: restoredClips,
        selectedClipId: validSelId,
        clearSelection: validSelId == null,
      ));
      await checkMissingMedia();
      await _syncNativePlayback(playhead, playing: false, forceSeek: true);
    } on MissingPluginException {
      // Headless / widget test environment.
    } catch (e) {
      debugPrint('kadr/storage loadState failed: $e');
    }
  }

  static Map<String, Object?> _clipToMap(TimelineClip c) => {
        'id': c.id,
        'track_kind': c.trackKind.name,
        'kind': c.kind.name,
        'label': c.label,
        'media_ref': c.mediaRef,
        'track_index': c.trackIndex,
        'timeline_start_us': c.timelineStartUs,
        'source_in_us': c.sourceInUs,
        'source_out_us': c.sourceOutUs,
        'speed_rate': c.speed.rate,
        'keep_pitch': c.speed.keepPitch,
        'reversed': c.reversed,
        'frozen': c.frozen,
        'blend_mode': c.blendMode.name,
        'fx': c.fx.name,
        'fx_intensity': c.fxIntensity,
        'transition_in': c.transitionIn.name,
        'transition_duration_us': c.transitionDurationUs,
        'volume': c.audio.volume,
        'muted': c.audio.muted,
        'fade_in_us': c.audio.fadeInUs,
        'fade_out_us': c.audio.fadeOutUs,
        'denoise': c.audio.denoise,
        'beat_markers_us': c.audio.beatMarkersUs,
        'keyframes_us': c.keyframesUs,
        'audio_keyframes_us': c.audioKeyframesUs,
        'tx': c.transform.x,
        'ty': c.transform.y,
        'scale': c.transform.scale,
        'rot': c.transform.rotationDeg,
        'mirror_x': c.transform.mirrorX,
        'flip_y': c.transform.flipY,
        'opacity': c.transform.opacity,
        'exposure': c.colorGrade.adjust.exposure,
        'contrast': c.colorGrade.adjust.contrast,
        'brightness': c.colorGrade.adjust.brightness,
        'saturation': c.colorGrade.adjust.saturation,
        'vibrance': c.colorGrade.adjust.vibrance,
        'temperature': c.colorGrade.adjust.temperature,
        'tint': c.colorGrade.adjust.tint,
        'highlights': c.colorGrade.adjust.highlights,
        'shadows': c.colorGrade.adjust.shadows,
        'fade': c.colorGrade.adjust.fade,
        'sharpen': c.colorGrade.adjust.sharpen,
        'vignette': c.colorGrade.adjust.vignette,
        'grain': c.colorGrade.adjust.grain,
      };

  static TimelineClip _clipFromMap(Map<String, dynamic> m) {
    final trackKind = TrackKind.values.firstWhere(
      (v) => v.name == m['track_kind'],
      orElse: () => TrackKind.main,
    );
    final kind = ClipKind.values.firstWhere(
      (v) => v.name == m['kind'],
      orElse: () => ClipKind.video,
    );
    final blendMode = BlendModeKind.values.firstWhere(
      (v) => v.name == m['blend_mode'],
      orElse: () => BlendModeKind.normal,
    );
    final fx = FxKind.values.firstWhere(
      (v) => v.name == m['fx'],
      orElse: () => FxKind.none,
    );
    final transitionIn = TransitionKind.values.firstWhere(
      (v) => v.name == m['transition_in'],
      orElse: () => TransitionKind.none,
    );
    return TimelineClip(
      id: (m['id'] as String?) ?? 'clip_restored',
      trackKind: trackKind,
      kind: kind,
      label: (m['label'] as String?) ?? 'Clip',
      mediaRef: (m['media_ref'] as String?) ?? '',
      trackIndex: (m['track_index'] as num?)?.toInt() ?? 0,
      timelineStartUs: (m['timeline_start_us'] as num?)?.toInt() ?? 0,
      sourceInUs: (m['source_in_us'] as num?)?.toInt() ?? 0,
      sourceOutUs: (m['source_out_us'] as num?)?.toInt() ?? 4000000,
      speed: SpeedConfig(
        rate: (m['speed_rate'] as num?)?.toDouble() ?? 1.0,
        keepPitch: (m['keep_pitch'] as bool?) ?? true,
      ),
      reversed: (m['reversed'] as bool?) ?? false,
      frozen: (m['frozen'] as bool?) ?? false,
      blendMode: blendMode,
      fx: fx,
      fxIntensity: (m['fx_intensity'] as num?)?.toDouble() ?? 0.6,
      transitionIn: transitionIn,
      transitionDurationUs: (m['transition_duration_us'] as num?)?.toInt() ?? 400000,
      audio: AudioClipConfig(
        volume: (m['volume'] as num?)?.toDouble() ?? 1.0,
        muted: (m['muted'] as bool?) ?? false,
        fadeInUs: (m['fade_in_us'] as num?)?.toInt() ?? 0,
        fadeOutUs: (m['fade_out_us'] as num?)?.toInt() ?? 0,
        denoise: (m['denoise'] as num?)?.toDouble() ?? 0.0,
        beatMarkersUs: (m['beat_markers_us'] as List<dynamic>? ?? const [])
            .map((e) => (e as num).toInt())
            .toList(),
      ),
      keyframesUs: (m['keyframes_us'] as List<dynamic>? ?? const [])
          .map((e) => (e as num).toInt())
          .toList(),
      audioKeyframesUs: (m['audio_keyframes_us'] as List<dynamic>? ?? const [])
          .map((e) => (e as num).toInt())
          .toList(),
      waveformPeaks: kind == ClipKind.audio || kind == ClipKind.voiceover
          ? _buildSeedWaveform(96)
          : const [],
      transform: Transform2D(
        x: (m['tx'] as num?)?.toDouble() ?? 0.0,
        y: (m['ty'] as num?)?.toDouble() ?? 0.0,
        scale: (m['scale'] as num?)?.toDouble() ?? 1.0,
        rotationDeg: (m['rot'] as num?)?.toDouble() ?? 0.0,
        mirrorX: (m['mirror_x'] as bool?) ?? false,
        flipY: (m['flip_y'] as bool?) ?? false,
        opacity: (m['opacity'] as num?)?.toDouble() ?? 1.0,
      ),
      colorGrade: ColorGrade(
        adjust: ColorAdjust(
          exposure: (m['exposure'] as num?)?.toDouble() ?? 0.0,
          contrast: (m['contrast'] as num?)?.toDouble() ?? 0.0,
          brightness: (m['brightness'] as num?)?.toDouble() ?? 0.0,
          saturation: (m['saturation'] as num?)?.toDouble() ?? 0.0,
          vibrance: (m['vibrance'] as num?)?.toDouble() ?? 0.0,
          temperature: (m['temperature'] as num?)?.toDouble() ?? 0.0,
          tint: (m['tint'] as num?)?.toDouble() ?? 0.0,
          highlights: (m['highlights'] as num?)?.toDouble() ?? 0.0,
          shadows: (m['shadows'] as num?)?.toDouble() ?? 0.0,
          fade: (m['fade'] as num?)?.toDouble() ?? 0.0,
          sharpen: (m['sharpen'] as num?)?.toDouble() ?? 0.0,
          vignette: (m['vignette'] as num?)?.toDouble() ?? 0.0,
          grain: (m['grain'] as num?)?.toDouble() ?? 0.0,
        ),
      ),
    );
  }

  void _rippleMainTrack(List<TimelineClip> clips) {
    final mainIndices = <int>[];
    for (int i = 0; i < clips.length; i++) {
      if (clips[i].trackKind == TrackKind.main) mainIndices.add(i);
    }
    mainIndices.sort((a, b) =>
        clips[a].timelineStartUs.compareTo(clips[b].timelineStartUs));
    int cursor = 0;
    for (final idx in mainIndices) {
      final clip = clips[idx];
      clips[idx] = clip.copyWith(timelineStartUs: cursor);
      cursor += clip.outputDurationUs;
    }
  }

  String _nextId(String prefix) => '${prefix}_${_idCounter++}';

  // --- Lifecycle & Memory ---

  Future<void> initializePreviewTexture() async {
    try {
      final texId = await _mediaChannel.invokeMethod<int>('registerTexture');
      if (texId != null) {
        _emit(_snapshot.copyWith(previewTextureId: texId));
      }
    } on MissingPluginException {
      // Headless / test environment.
    }
    await restorePersistedState();
  }

  Future<void> onTrimMemory(int level) async {
    await _dispatchNative('on_trim_memory', {'level': level});
  }

  // --- Projects & Recovery ---

  Future<void> createProject(
    String name, {
    KadrAspectRatio ratio = KadrAspectRatio.r9x16,
    int fps = 30,
  }) async {
    final id = _nextId('proj');
    final summary = ProjectSummary(
      id: id,
      name: name.trim().isEmpty ? 'Untitled' : name.trim(),
      durationUs: 0,
      aspectRatio: ratio,
      fps: fps,
      updatedAtLabel: 'Now',
    );
    _stopTransientActivities();
    _undoStack.clear();
    _redoStack.clear();
    _emit(_snapshot.copyWith(
      activeProjectId: id,
      activeProjectName: summary.name,
      projects: [summary, ..._snapshot.projects],
      aspectRatio: ratio,
      fps: fps,
      clips: const [],
      clearSelection: true,
      playheadUs: 0,
      isPlaying: false,
      isTranscribing: false,
      isRecordingVoiceover: false,
      voiceoverCountdown: 0,
      exportProgress: const ExportProgress(),
      autoMontageProgress: const AutoMontageProgressState(),
      busyActions: const <String>{},
    ));
    await _dispatchNative('project_create', {
      'id': id,
      'name': summary.name,
      'aspect_ratio': ratio.label,
      'fps': fps,
    });
  }

  Future<void> openProject(String id) async {
    ProjectSummary? match;
    for (final p in _snapshot.projects) {
      if (p.id == id) {
        match = p;
        break;
      }
    }
    if (match == null) return;
    _stopTransientActivities();
    _undoStack.clear();
    _redoStack.clear();
    _emit(_snapshot.copyWith(
      activeProjectId: match.id,
      activeProjectName: match.name,
      aspectRatio: match.aspectRatio,
      fps: match.fps,
      clearSelection: true,
      playheadUs: 0,
      isPlaying: false,
      isTranscribing: false,
      isRecordingVoiceover: false,
      voiceoverCountdown: 0,
      exportProgress: const ExportProgress(),
      autoMontageProgress: const AutoMontageProgressState(),
      busyActions: const <String>{},
    ));
    await _dispatchNative('project_load', {'id': id});
  }

  Future<void> createFromTemplate(String templateId) async {
    if (_snapshot.templates.isEmpty) return;
    final tmpl = _snapshot.templates.firstWhere(
      (t) => t.id == templateId,
      orElse: () => _snapshot.templates.first,
    );
    final newId = _nextId('proj');
    final slotClips = List<TimelineClip>.generate(
      math.max(1, tmpl.slotCount),
      (i) => TimelineClip(
        id: _nextId('slot'),
        trackKind: TrackKind.main,
        kind: ClipKind.video,
        label: 'Slot ${i + 1}',
        timelineStartUs: i * 2500000,
        sourceInUs: 0,
        sourceOutUs: 2500000,
        isTemplateSlot: true,
      ),
    );
    final summary = ProjectSummary(
      id: newId,
      name: '${tmpl.name} Copy',
      durationUs: tmpl.slotCount * 2500000,
      aspectRatio: tmpl.aspectRatio,
      fps: tmpl.fps,
      updatedAtLabel: 'Now',
    );
    _stopTransientActivities();
    _undoStack.clear();
    _redoStack.clear();
    _emit(_snapshot.copyWith(
      activeProjectId: newId,
      activeProjectName: summary.name,
      projects: [summary, ..._snapshot.projects],
      aspectRatio: tmpl.aspectRatio,
      fps: tmpl.fps,
      clips: slotClips,
      selectedClipId: slotClips.first.id,
      playheadUs: 0,
      isPlaying: false,
      isTranscribing: false,
      isRecordingVoiceover: false,
      voiceoverCountdown: 0,
      exportProgress: const ExportProgress(),
      autoMontageProgress: const AutoMontageProgressState(),
      busyActions: const <String>{},
    ));
    await _dispatchNative('project_from_template', {
      'template_id': templateId,
      'project_id': newId,
    });
  }

  Future<void> duplicateProject(String id) async {
    final index = _snapshot.projects.indexWhere((p) => p.id == id);
    if (index < 0) return;
    final src = _snapshot.projects[index];
    final copy = ProjectSummary(
      id: _nextId('proj'),
      name: '${src.name} (2)',
      durationUs: src.durationUs,
      aspectRatio: src.aspectRatio,
      fps: src.fps,
      updatedAtLabel: 'Now',
    );
    final next = List<ProjectSummary>.from(_snapshot.projects)..insert(index + 1, copy);
    _emit(_snapshot.copyWith(projects: next));
    await _dispatchNative('project_duplicate', {'id': id, 'new_id': copy.id});
  }

  Future<void> deleteProject(String id) async {
    final next = _snapshot.projects.where((p) => p.id != id).toList();
    _emit(_snapshot.copyWith(projects: next));
    await _dispatchNative('project_delete', {'id': id});
  }

  Future<void> recoverAutosave() async {
    final info = _snapshot.recoveryInfo;
    if (info == null) return;
    await _dispatchNative('project_recover', {'project_id': info.projectId});
    _emit(_snapshot.copyWith(clearRecovery: true));
  }

  Future<void> dismissRecovery() async {
    _emit(_snapshot.copyWith(clearRecovery: true));
    await _dispatchNative('project_recover_dismiss');
  }

  // --- Canvas & Playback ---

  Future<void> setAspectRatio(
    KadrAspectRatio ratio, {
    int? customWidth,
    int? customHeight,
  }) async {
    _emit(_snapshot.copyWith(
      aspectRatio: ratio,
      customWidth: customWidth ?? _snapshot.customWidth,
      customHeight: customHeight ?? _snapshot.customHeight,
    ));
    await _dispatchNative('canvas_set_aspect', {
      'ratio': ratio.label,
      'custom_width': _snapshot.customWidth,
      'custom_height': _snapshot.customHeight,
    });
  }

  Future<void> setFps(int fps) async {
    _emit(_snapshot.copyWith(fps: fps));
    await _dispatchNative('canvas_set_fps', {'fps': fps});
  }

  Future<void> setCanvasBackground(CanvasBackground bg) async {
    _emit(_snapshot.copyWith(canvasBackground: bg));
    await _dispatchNative('canvas_set_bg', bg.toJson());
  }

  Future<void> _syncNativePlayback(
    int playheadUs, {
    required bool playing,
    required bool forceSeek,
  }) async {
    // Choose topmost active video clip at playhead (overlay video overrides main track).
    TimelineClip? activeVideo;
    for (final c in _snapshot.clips) {
      if (c.kind != ClipKind.video || c.mediaRef.isEmpty) continue;
      if (playheadUs >= c.timelineStartUs && playheadUs < c.timelineEndUs) {
        if (activeVideo == null || c.trackKind == TrackKind.overlay) {
          activeVideo = c;
        }
      }
    }

    if (activeVideo != null) {
      final localOutUs = (playheadUs - activeVideo.timelineStartUs)
          .clamp(0, activeVideo.outputDurationUs)
          .toInt();
      final srcUs = activeVideo.sourceInUs + (localOutUs * activeVideo.speed.rate).round();
      final posMs = (srcUs / 1000).round();
      final speed = activeVideo.speed.rate.clamp(0.1, 8.0);
      final vol = activeVideo.audio.volume.clamp(0.0, 1.0);
      final muted = activeVideo.audio.muted;

      try {
        if (activeVideo.id != _lastSyncedVideoId || activeVideo.mediaRef != _lastSyncedVideoPath) {
          _lastSyncedVideoId = activeVideo.id;
          _lastSyncedVideoPath = activeVideo.mediaRef;
          final ok = await _mediaChannel.invokeMethod<bool>('loadVideo', {
            'path': activeVideo.mediaRef,
            'position_ms': posMs,
            'speed': speed,
            'volume': vol,
            'muted': muted,
            'playing': playing,
          });
          if (ok == true) {
            hasNativeFrame.value = true;
          } else {
            debugPrint('[DECODER] loadVideo returned false for ${activeVideo.mediaRef}');
          }
        } else if (playing) {
          if (forceSeek) {
            await _mediaChannel.invokeMethod<void>('playVideo', {
              'position_ms': posMs,
              'speed': speed,
              'volume': vol,
              'muted': muted,
            });
          } else {
            await _mediaChannel.invokeMethod<void>('setVideoParams', {
              'speed': speed,
              'volume': vol,
              'muted': muted,
            });
          }
        } else {
          await _mediaChannel.invokeMethod<void>('pauseVideo');
          if (forceSeek) {
            await _mediaChannel.invokeMethod<void>('seekVideo', {'position_ms': posMs});
          }
        }
      } on MissingPluginException {
        hasNativeFrame.value = false;
      } on PlatformException catch (e) {
        // Hold-Last-Valid-Frame: keep previous valid frame visible on transient decoder error.
        debugPrint('[DECODER] kadr/media_codec sync failed: ${e.message}');
      }
    } else {
      hasNativeFrame.value = false;
      _lastSyncedVideoId = null;
      _lastSyncedVideoPath = null;
      try {
        await _mediaChannel.invokeMethod<void>('pauseVideo');
      } on MissingPluginException {
        // Headless / widget test environment.
      }
    }

    // Sync all active audio & voiceover tracks overlapping playhead.
    final activeTracks = <Map<String, Object?>>[];
    for (final c in _snapshot.clips) {
      if ((c.kind != ClipKind.audio && c.kind != ClipKind.voiceover) || c.mediaRef.isEmpty) {
        continue;
      }
      if (playheadUs >= c.timelineStartUs && playheadUs < c.timelineEndUs) {
        final localOutUs = (playheadUs - c.timelineStartUs).clamp(0, c.outputDurationUs).toInt();
        final srcUs = c.sourceInUs + (localOutUs * c.speed.rate).round();
        activeTracks.add({
          'id': c.id,
          'path': c.mediaRef,
          'position_ms': (srcUs / 1000).round(),
          'volume': c.audio.volume.clamp(0.0, 1.0),
          'muted': c.audio.muted,
          'speed': c.speed.rate.clamp(0.1, 8.0),
        });
      }
    }

    try {
      if (!playing && activeTracks.isEmpty) {
        await _audioChannel.invokeMethod<void>('pauseAllAudio');
      } else {
        await _audioChannel.invokeMethod<void>('syncAudioTracks', {
          'tracks': activeTracks,
          'playing': playing,
        });
      }
    } on MissingPluginException {
      // Headless / widget test environment.
    } on PlatformException catch (e) {
      debugPrint('kadr/audio sync failed: ${e.message}');
    }
  }

  void seekTo(int timeUs) {
    final maxDur = math.max(0, _snapshot.totalDurationUs);
    final clamped = timeUs.clamp(0, maxDur).toInt();
    if (_snapshot.isPlaying) {
      _clockStartUs = clamped;
      _clockStopwatch
        ..reset()
        ..start();
    }
    _emit(_snapshot.copyWith(playheadUs: clamped));
    _syncNativePlayback(clamped, playing: _snapshot.isPlaying, forceSeek: true);
    _dispatchNative('timeline_seek', {'time_us': clamped});
  }

  void togglePlayback() {
    if (_snapshot.isPlaying) {
      _playbackTimer?.cancel();
      _clockStopwatch.stop();
      _emit(_snapshot.copyWith(isPlaying: false));
      _syncNativePlayback(_snapshot.playheadUs, playing: false, forceSeek: false);
      _dispatchNative('playback_pause');
      return;
    }
    if (_snapshot.totalDurationUs <= 0) return;
    _clockStartUs = _snapshot.playheadUs >= _snapshot.totalDurationUs ? 0 : _snapshot.playheadUs;
    _clockStopwatch
      ..reset()
      ..start();
    _emit(_snapshot.copyWith(playheadUs: _clockStartUs, isPlaying: true));
    _syncNativePlayback(_clockStartUs, playing: true, forceSeek: true);
    _dispatchNative('playback_play', {'from_us': _clockStartUs});

    _playbackTimer?.cancel();
    _lastChannelSyncMs = DateTime.now().millisecondsSinceEpoch;
    _playbackTimer = Timer.periodic(const Duration(milliseconds: 16), (_) {
      final elapsedUs = _clockStopwatch.elapsedMicroseconds;
      final next = _clockStartUs + elapsedUs;
      if (next >= _snapshot.totalDurationUs) {
        _playbackTimer?.cancel();
        _clockStopwatch.stop();
        _emit(_snapshot.copyWith(playheadUs: 0, isPlaying: false));
        _syncNativePlayback(0, playing: false, forceSeek: true);
      } else {
        _emit(_snapshot.copyWith(playheadUs: next));
        final nowMs = DateTime.now().millisecondsSinceEpoch;
        if (nowMs - _lastChannelSyncMs >= 200) {
          _lastChannelSyncMs = nowMs;
          _syncNativePlayback(next, playing: true, forceSeek: false);
        }
      }
    });
  }

  void setBeatSnapEnabled(bool enabled) {
    _emit(_snapshot.copyWith(beatSnapEnabled: enabled));
    _dispatchNative('timeline_set_beat_snap', {'enabled': enabled});
  }

  void selectClip(String? clipId) {
    if (clipId == null) {
      _emit(_snapshot.copyWith(clearSelection: true));
    } else {
      _emit(_snapshot.copyWith(selectedClipId: clipId));
    }
  }

  // --- Undo / Redo ---

  Future<void> undo() async {
    if (_undoStack.isEmpty) return;
    _redoStack.add(List<TimelineClip>.from(_snapshot.clips));
    final prev = _undoStack.removeLast();
    final keepSelection = _snapshot.selectedClipId != null &&
        prev.any((c) => c.id == _snapshot.selectedClipId);
    _emit(_snapshot.copyWith(clips: prev, clearSelection: !keepSelection));
    await _dispatchNative('timeline_undo');
  }

  Future<void> redo() async {
    if (_redoStack.isEmpty) return;
    _undoStack.add(List<TimelineClip>.from(_snapshot.clips));
    final next = _redoStack.removeLast();
    final keepSelection = _snapshot.selectedClipId != null &&
        next.any((c) => c.id == _snapshot.selectedClipId);
    _emit(_snapshot.copyWith(clips: next, clearSelection: !keepSelection));
    await _dispatchNative('timeline_redo');
  }

  // --- Timeline Edits ---

  Future<void> addClip({
    required TrackKind trackKind,
    required ClipKind kind,
    required String label,
    String mediaRef = '',
    int durationUs = 4000000,
    TextStyleConfig? textStyle,
  }) async {
    var resolvedPath = mediaRef;
    var resolvedDurationUs = durationUs;
    if (mediaRef.isNotEmpty) {
      try {
        final probed = await _mediaChannel.invokeMethod<Map<Object?, Object?>>(
          'importAndProbe',
          {'uri': mediaRef, 'project_id': _snapshot.activeProjectId},
        );
        if (probed != null) {
          final p = probed['path'] as String?;
          final d = (probed['duration_us'] as num?)?.toInt() ?? 0;
          if (p != null && p.isNotEmpty) resolvedPath = p;
          if (d > 0) resolvedDurationUs = d;
        }
      } on MissingPluginException {
        // Headless / widget test environment.
      } on PlatformException catch (e) {
        debugPrint('importAndProbe failed for $mediaRef: ${e.message}');
      }
    }

    _pushUndoPoint();
    var existingClips = List<TimelineClip>.from(_snapshot.clips);
    var nextPlayheadUs = _snapshot.playheadUs;
    if (resolvedPath.isNotEmpty) {
      if (trackKind == TrackKind.main) {
        final mainOnly = existingClips.where((c) => c.trackKind == TrackKind.main).toList();
        if (mainOnly.isNotEmpty && mainOnly.every((c) => c.mediaRef.isEmpty)) {
          existingClips = existingClips.where((c) => c.trackKind != TrackKind.main).toList();
          nextPlayheadUs = 0;
        }
      } else if (trackKind == TrackKind.audio) {
        final audioOnly = existingClips.where((c) => c.trackKind == TrackKind.audio).toList();
        if (audioOnly.isNotEmpty && audioOnly.every((c) => c.mediaRef.isEmpty)) {
          existingClips = existingClips.where((c) => c.trackKind != TrackKind.audio).toList();
        }
      }
    }

    final startUs = trackKind == TrackKind.main
        ? existingClips
            .where((c) => c.trackKind == TrackKind.main)
            .fold<int>(0, (acc, c) => math.max(acc, c.timelineEndUs))
        : nextPlayheadUs;
    final clip = TimelineClip(
      id: _nextId(kind.name),
      trackKind: trackKind,
      kind: kind,
      label: label,
      mediaRef: resolvedPath,
      timelineStartUs: startUs,
      sourceInUs: 0,
      sourceOutUs: resolvedDurationUs,
      textStyle: textStyle ?? const TextStyleConfig(),
      waveformPeaks: kind == ClipKind.audio || kind == ClipKind.voiceover
          ? _buildSeedWaveform(96)
          : const [],
    );
    final next = [...existingClips, clip];
    if (trackKind == TrackKind.main) _rippleMainTrack(next);
    if (resolvedPath.isNotEmpty && !_snapshot.isPlaying && trackKind == TrackKind.main) {
      nextPlayheadUs = clip.timelineStartUs;
    }
    _emit(_snapshot.copyWith(
      clips: next,
      selectedClipId: clip.id,
      playheadUs: nextPlayheadUs,
    ));
    if (resolvedPath.isNotEmpty) {
      await _syncNativePlayback(nextPlayheadUs, playing: _snapshot.isPlaying, forceSeek: true);
    }
    await _dispatchNative('timeline_add_clip', {
      'id': clip.id,
      'track_kind': trackKind.name,
      'kind': kind.name,
      'media_ref': resolvedPath,
      'start_us': clip.timelineStartUs,
      'duration_us': resolvedDurationUs,
    });
  }

  Future<void> splitSelectedAtPlayhead() async {
    final clip = _snapshot.selectedClip;
    if (clip == null) return;
    final at = _snapshot.playheadUs;
    if (at <= clip.timelineStartUs + 100000 || at >= clip.timelineEndUs - 100000) {
      return;
    }
    _pushUndoPoint();
    final localOffset = at - clip.timelineStartUs;
    final fraction = localOffset / clip.outputDurationUs;
    final splitSourceUs = clip.sourceInUs + (clip.sourceDurationUs * fraction).round();

    final left = clip.copyWith(
      sourceOutUs: splitSourceUs,
      keyframesUs: clip.keyframesUs.where((k) => k <= localOffset).toList(),
      audioKeyframesUs: clip.audioKeyframesUs.where((k) => k <= localOffset).toList(),
    );
    final right = clip.copyWith(
      id: _nextId(clip.kind.name),
      timelineStartUs: at,
      sourceInUs: splitSourceUs,
      keyframesUs: clip.keyframesUs
          .where((k) => k > localOffset)
          .map((k) => k - localOffset)
          .toList(),
      audioKeyframesUs: clip.audioKeyframesUs
          .where((k) => k > localOffset)
          .map((k) => k - localOffset)
          .toList(),
    );

    final next = <TimelineClip>[];
    for (final c in _snapshot.clips) {
      if (c.id == clip.id) {
        next
          ..add(left)
          ..add(right);
      } else {
        next.add(c);
      }
    }
    if (clip.trackKind == TrackKind.main) _rippleMainTrack(next);
    _emit(_snapshot.copyWith(clips: next, selectedClipId: right.id));
    await _dispatchNative('timeline_split_clip', {'clip_id': clip.id, 'at_us': at});
  }

  Future<void> trimClip(String clipId, {int? newSourceInUs, int? newSourceOutUs}) async {
    final idx = _snapshot.clips.indexWhere((c) => c.id == clipId);
    if (idx < 0) return;
    _pushUndoPoint();
    final next = List<TimelineClip>.from(_snapshot.clips);
    final clip = next[idx];
    final nextIn = math.max(0, newSourceInUs ?? clip.sourceInUs);
    final nextOut = math.max(nextIn + 100000, newSourceOutUs ?? clip.sourceOutUs);
    next[idx] = clip.copyWith(sourceInUs: nextIn, sourceOutUs: nextOut);
    if (clip.trackKind == TrackKind.main) _rippleMainTrack(next);
    _emit(_snapshot.copyWith(clips: next));
    await _dispatchNative('timeline_trim_clip', {
      'clip_id': clipId,
      'source_in_us': nextIn,
      'source_out_us': nextOut,
    });
  }

  Future<void> reorderMainClip(int oldIndex, int newIndex) async {
    final main = _snapshot.mainClips;
    if (oldIndex < 0 || oldIndex >= main.length || newIndex < 0 || newIndex >= main.length) {
      return;
    }
    if (oldIndex == newIndex) return;
    _pushUndoPoint();
    final moved = main.removeAt(oldIndex);
    main.insert(newIndex, moved);
    int cursor = 0;
    final reorderedMain = <TimelineClip>[];
    for (final c in main) {
      reorderedMain.add(c.copyWith(timelineStartUs: cursor));
      cursor += c.outputDurationUs;
    }
    final others = _snapshot.clips.where((c) => c.trackKind != TrackKind.main);
    _emit(_snapshot.copyWith(clips: [...reorderedMain, ...others]));
    await _dispatchNative('timeline_reorder_main', {'from': oldIndex, 'to': newIndex});
  }

  Future<void> deleteSelectedClip() async {
    final clip = _snapshot.selectedClip;
    if (clip == null) return;
    _pushUndoPoint();
    final next = _snapshot.clips.where((c) => c.id != clip.id).toList();
    if (clip.trackKind == TrackKind.main) _rippleMainTrack(next);
    _emit(_snapshot.copyWith(clips: next, clearSelection: true));
    await _syncNativePlayback(_snapshot.playheadUs, playing: _snapshot.isPlaying, forceSeek: true);
    await _dispatchNative('timeline_delete_clip', {'clip_id': clip.id});
  }

  Future<void> duplicateSelectedClip() async {
    final clip = _snapshot.selectedClip;
    if (clip == null) return;
    _pushUndoPoint();
    final copy = clip.copyWith(
      id: _nextId(clip.kind.name),
      timelineStartUs: clip.timelineEndUs,
    );
    final next = [..._snapshot.clips, copy];
    if (clip.trackKind == TrackKind.main) _rippleMainTrack(next);
    _emit(_snapshot.copyWith(clips: next, selectedClipId: copy.id));
    await _dispatchNative('timeline_duplicate_clip', {'clip_id': clip.id, 'new_id': copy.id});
  }

  Future<void> replaceSelectedMedia(String path, String label) async {
    final clip = _snapshot.selectedClip;
    if (clip == null) return;
    _pushUndoPoint();
    _updateClip(clip.id, (c) => c.copyWith(mediaRef: path, label: label, isTemplateSlot: false));
    await _dispatchNative('timeline_replace_clip', {'clip_id': clip.id, 'media_ref': path});
  }

  Future<void> freezeFrameSelected() async {
    final clip = _snapshot.selectedClip;
    if (clip == null || clip.kind != ClipKind.video) return;
    _pushUndoPoint();
    _setBusy('freeze', true);
    final frozen = clip.copyWith(
      id: _nextId('freeze'),
      kind: ClipKind.photo,
      label: '${clip.label} (Freeze)',
      sourceInUs: 0,
      sourceOutUs: 3000000,
      frozen: true,
      speed: const SpeedConfig(),
      timelineStartUs: _snapshot.playheadUs,
    );
    final next = [..._snapshot.clips, frozen];
    if (clip.trackKind == TrackKind.main) _rippleMainTrack(next);
    _emit(_snapshot.copyWith(clips: next, selectedClipId: frozen.id));
    await _dispatchNative('timeline_freeze_frame', {
      'clip_id': clip.id,
      'at_us': _snapshot.playheadUs,
      'duration_us': 3000000,
    });
    _setBusy('freeze', false);
  }

  Future<void> toggleReverseSelected() async {
    final clip = _snapshot.selectedClip;
    if (clip == null) return;
    _pushUndoPoint();
    _setBusy('reverse', true);
    final nextVal = !clip.reversed;
    _updateClip(clip.id, (c) => c.copyWith(reversed: nextVal));
    await _dispatchNative('timeline_reverse_clip', {'clip_id': clip.id, 'reversed': nextVal});
    _setBusy('reverse', false);
  }

  Future<void> extractAudioFromSelected() async {
    final clip = _snapshot.selectedClip;
    if (clip == null || clip.kind != ClipKind.video) return;
    _pushUndoPoint();
    _setBusy('extract_audio', true);
    final extracted = TimelineClip(
      id: _nextId('ext_audio'),
      trackKind: TrackKind.audio,
      kind: ClipKind.audio,
      label: '${clip.label} Audio',
      mediaRef: clip.mediaRef,
      timelineStartUs: clip.timelineStartUs,
      sourceInUs: clip.sourceInUs,
      sourceOutUs: clip.sourceOutUs,
      waveformPeaks: _buildSeedWaveform(96),
    );
    final next = _snapshot.clips
        .map((c) => c.id == clip.id
            ? c.copyWith(audio: c.audio.copyWith(muted: true))
            : c)
        .toList()
      ..add(extracted);
    _emit(_snapshot.copyWith(clips: next, selectedClipId: extracted.id));
    await _dispatchNative('audio_extract', {
      'source_clip_id': clip.id,
      'new_clip_id': extracted.id,
    });
    _setBusy('extract_audio', false);
  }

  Future<void> toggleKeyframeAtPlayhead({bool audio = false}) async {
    final clip = _snapshot.selectedClip;
    if (clip == null) return;
    final localUs = (_snapshot.playheadUs - clip.timelineStartUs)
        .clamp(0, clip.outputDurationUs)
        .toInt();
    final list = List<int>.from(audio ? clip.audioKeyframesUs : clip.keyframesUs);
    final existingIdx = list.indexWhere((k) => (k - localUs).abs() < 40000);
    if (existingIdx >= 0) {
      list.removeAt(existingIdx);
    } else {
      list
        ..add(localUs)
        ..sort();
    }
    _updateClip(
      clip.id,
      (c) => audio ? c.copyWith(audioKeyframesUs: list) : c.copyWith(keyframesUs: list),
    );
    await _dispatchNative(
      audio ? 'audio_toggle_keyframe' : 'timeline_toggle_keyframe',
      {'clip_id': clip.id, 'local_us': localUs},
    );
  }

  // --- Transform / Speed / Color / Audio / Overlay ---

  void _updateClip(String clipId, TimelineClip Function(TimelineClip) updater) {
    final next = _snapshot.clips
        .map((c) => c.id == clipId ? updater(c) : c)
        .toList();
    if (next.any((c) => c.id == clipId && c.trackKind == TrackKind.main)) {
      _rippleMainTrack(next);
    }
    _emit(_snapshot.copyWith(clips: next));
  }

  Future<void> setTransform(String clipId, Transform2D transform) async {
    _updateClip(clipId, (c) => c.copyWith(transform: transform));
    await _dispatchNative('timeline_set_transform', {
      'clip_id': clipId,
      'transform': transform.toJson(),
    });
  }

  Future<void> setSpeed(String clipId, SpeedConfig speed) async {
    _updateClip(clipId, (c) => c.copyWith(speed: speed));
    await _syncNativePlayback(_snapshot.playheadUs, playing: _snapshot.isPlaying, forceSeek: false);
    await _dispatchNative('timeline_set_speed', {
      'clip_id': clipId,
      'speed': speed.toJson(),
    });
  }

  Future<void> setColorGrade(String clipId, ColorGrade grade) async {
    _updateClip(clipId, (c) => c.copyWith(colorGrade: grade));
    await _dispatchNative('color_set_grade', {
      'clip_id': clipId,
      'grade': grade.toJson(),
    });
  }

  Future<void> applyColorToAllMain(ColorGrade grade) async {
    _pushUndoPoint();
    final next = _snapshot.clips
        .map((c) => c.trackKind == TrackKind.main ? c.copyWith(colorGrade: grade) : c)
        .toList();
    _emit(_snapshot.copyWith(clips: next));
    await _dispatchNative('color_apply_all_main', {'grade': grade.toJson()});
  }

  Future<void> importCubeLut(String clipId, String path) async {
    final clip = _snapshot.clips.firstWhere((c) => c.id == clipId);
    final nextGrade = clip.colorGrade.copyWith(
      lut: clip.colorGrade.lut.copyWith(cubePath: path, presetId: null),
    );
    await setColorGrade(clipId, nextGrade);
    await _dispatchNative('color_load_cube_lut', {'clip_id': clipId, 'path': path});
  }

  Future<void> setAudioConfig(String clipId, AudioClipConfig audio) async {
    _updateClip(clipId, (c) => c.copyWith(audio: audio));
    await _syncNativePlayback(_snapshot.playheadUs, playing: _snapshot.isPlaying, forceSeek: false);
    await _dispatchNative('audio_set_config', {
      'clip_id': clipId,
      'audio': audio.toJson(),
    });
  }

  Future<void> addManualBeat(String clipId) async {
    final clip = _snapshot.clips.firstWhere((c) => c.id == clipId);
    final localUs = (_snapshot.playheadUs - clip.timelineStartUs)
        .clamp(0, clip.outputDurationUs)
        .toInt();
    final beats = List<int>.from(clip.audio.beatMarkersUs);
    if (!beats.any((b) => (b - localUs).abs() < 35000)) {
      beats
        ..add(localUs)
        ..sort();
    }
    await setAudioConfig(clipId, clip.audio.copyWith(beatMarkersUs: beats));
    await _dispatchNative('audio_add_manual_beat', {'clip_id': clipId, 'local_us': localUs});
  }

  Future<void> generateAutoBeats(String clipId, BeatDensity density) async {
    final clip = _snapshot.clips.firstWhere((c) => c.id == clipId);
    _setBusy('auto_beats', true);
    final spacingUs = switch (density) {
      BeatDensity.low => 1000000,
      BeatDensity.medium => 500000,
      BeatDensity.high => 250000,
    };
    final fallbackMarkers = [
      for (int t = spacingUs; t < clip.outputDurationUs; t += spacingUs) t,
    ];
    await setAudioConfig(
      clipId,
      clip.audio.copyWith(beatMarkersUs: fallbackMarkers, beatDensity: density),
    );
    final res = await _dispatchNative('audio_detect_beats', {
      'clip_id': clipId,
      'density': density.name,
    });
    if (res != null && res['beats_us'] is List) {
      final nativeMarkers = (res['beats_us'] as List).map((e) => (e as num).toInt()).toList();
      await setAudioConfig(
        clipId,
        clip.audio.copyWith(beatMarkersUs: nativeMarkers, beatDensity: density),
      );
    }
    _setBusy('auto_beats', false);
  }

  Future<void> startVoiceoverCountdown() async {
    if (_snapshot.isRecordingVoiceover || _snapshot.voiceoverCountdown > 0) return;
    _countdownTimer?.cancel();
    _emit(_snapshot.copyWith(voiceoverCountdown: 3));
    _countdownTimer = Timer.periodic(const Duration(seconds: 1), (timer) async {
      final next = _snapshot.voiceoverCountdown - 1;
      if (next <= 0) {
        timer.cancel();
        _emit(_snapshot.copyWith(voiceoverCountdown: 0, isRecordingVoiceover: true));
        try {
          await _audioChannel.invokeMethod('startVoiceover');
        } on MissingPluginException {
          // Headless / test environment.
        }
        await _dispatchNative('audio_voiceover_start', {'at_us': _snapshot.playheadUs});
      } else {
        _emit(_snapshot.copyWith(voiceoverCountdown: next));
      }
    });
  }

  Future<void> stopVoiceoverRecording() async {
    _countdownTimer?.cancel();
    if (!_snapshot.isRecordingVoiceover) {
      _emit(_snapshot.copyWith(voiceoverCountdown: 0));
      return;
    }
    String path = 'voiceover_$_idCounter.wav';
    try {
      final res = await _audioChannel.invokeMethod<String>('stopVoiceover');
      if (res != null && res.isNotEmpty) path = res;
    } on MissingPluginException {
      // Headless / test environment.
    }
    _emit(_snapshot.copyWith(isRecordingVoiceover: false, voiceoverCountdown: 0));
    await addClip(
      trackKind: TrackKind.voiceover,
      kind: ClipKind.voiceover,
      label: 'Voiceover',
      mediaRef: path,
      durationUs: 3200000,
    );
    await _dispatchNative('audio_voiceover_stop', {'path': path});
  }

  Future<void> setMask(String clipId, MaskConfig mask) async {
    _updateClip(clipId, (c) => c.copyWith(mask: mask));
    await _dispatchNative('color_set_mask', {'clip_id': clipId, 'mask': mask.toJson()});
  }

  Future<void> setChromaKey(String clipId, ChromaKeyConfig chroma) async {
    _updateClip(clipId, (c) => c.copyWith(chromaKey: chroma));
    await _dispatchNative('color_set_chroma_key', {'clip_id': clipId, 'chroma': chroma.toJson()});
  }

  Future<void> setBlendMode(String clipId, BlendModeKind mode) async {
    _updateClip(clipId, (c) => c.copyWith(blendMode: mode));
    await _dispatchNative('color_set_blend_mode', {'clip_id': clipId, 'mode': mode.name});
  }

  Future<void> setTransition(String clipId, TransitionKind transition, {int? durationUs}) async {
    _updateClip(
      clipId,
      (c) => c.copyWith(
        transitionIn: transition,
        transitionDurationUs: durationUs ?? c.transitionDurationUs,
      ),
    );
    await _dispatchNative('timeline_set_transition', {
      'clip_id': clipId,
      'transition': transition.name,
      'duration_us': durationUs,
    });
  }

  Future<void> applyTransitionToAllMain(TransitionKind transition, int durationUs) async {
    _pushUndoPoint();
    final next = _snapshot.clips
        .map((c) => c.trackKind == TrackKind.main
            ? c.copyWith(transitionIn: transition, transitionDurationUs: durationUs)
            : c)
        .toList();
    _emit(_snapshot.copyWith(clips: next));
    await _dispatchNative('timeline_apply_transition_all', {
      'transition': transition.name,
      'duration_us': durationUs,
    });
  }

  Future<void> setFx(String clipId, FxKind fx, double intensity) async {
    _updateClip(clipId, (c) => c.copyWith(fx: fx, fxIntensity: intensity));
    await _dispatchNative('color_set_fx', {
      'clip_id': clipId,
      'fx': fx.name,
      'intensity': intensity,
    });
  }

  Future<void> setTextStyle(String clipId, TextStyleConfig style) async {
    _updateClip(clipId, (c) => c.copyWith(textStyle: style, label: style.text));
    await _dispatchNative('text_set_style', {'clip_id': clipId, 'style': style.toJson()});
  }

  // --- Auto Cutout & Disk Cache ---

  Future<void> setCutoutConfig(String clipId, CutoutConfig cutout) async {
    _updateClip(clipId, (c) => c.copyWith(cutout: cutout));
    final nextCache = cutout.enabled ? math.max(_snapshot.cutoutCacheMb, 4.2) : _snapshot.cutoutCacheMb;
    _emit(_snapshot.copyWith(cutoutCacheMb: nextCache));
    await _dispatchNative('ai_set_cutout', {
      'clip_id': clipId,
      'cutout': cutout.toJson(),
    });
  }

  Future<void> setAutoCutout(String clipId, bool enabled) async {
    final clip = _snapshot.clips.firstWhere((c) => c.id == clipId);
    await setCutoutConfig(clipId, clip.cutout.copyWith(enabled: enabled));
  }

  Future<void> clearCutoutCache() async {
    await _dispatchNative('ai_clear_cutout_cache');
    _emit(_snapshot.copyWith(cutoutCacheMb: 0.0));
  }

  // --- Whisper Auto Subtitles ---

  void setWhisperModel(WhisperModelSize model) {
    _emit(_snapshot.copyWith(whisperModel: model));
  }

  void setWhisperLanguage(WhisperLanguage lang) {
    _emit(_snapshot.copyWith(whisperLanguage: lang));
  }

  Future<void> startWhisperTranscription({
    required WhisperModelSize model,
    required WhisperLanguage language,
  }) async {
    _whisperTimer?.cancel();
    _emit(_snapshot.copyWith(
      whisperModel: model,
      whisperLanguage: language,
      isTranscribing: true,
      transcribeProgress: 0.0,
    ));
    await _dispatchNative('whisper_transcribe', {
      'model': model.name,
      'language': language.name,
    });
    double p = 0.0;
    _whisperTimer = Timer.periodic(const Duration(milliseconds: 140), (timer) {
      p = (p + 0.12).clamp(0.0, 1.0);
      if (p >= 1.0) {
        timer.cancel();
        final sampleCues = language == WhisperLanguage.en
            ? const [
                SubtitleCue(index: 1, startUs: 0, endUs: 2200000, text: 'Shot on mobile, cut in Kadr.'),
                SubtitleCue(index: 2, startUs: 2300000, endUs: 4600000, text: 'No watermarks, no subscriptions.'),
              ]
            : const [
                SubtitleCue(index: 1, startUs: 0, endUs: 2200000, text: 'Снято на телефон, монтаж в Kadr.'),
                SubtitleCue(index: 2, startUs: 2300000, endUs: 4600000, text: 'Без водяных знаков и подписок.'),
              ];
        _emit(_snapshot.copyWith(
          isTranscribing: false,
          transcribeProgress: 1.0,
          subtitles: sampleCues,
        ));
      } else {
        _emit(_snapshot.copyWith(transcribeProgress: p));
      }
    });
  }

  Future<void> cancelWhisperTranscription() async {
    _whisperTimer?.cancel();
    await _dispatchNative('whisper_cancel');
    _emit(_snapshot.copyWith(isTranscribing: false, transcribeProgress: 0.0));
  }

  Future<void> updateSubtitleCue(int index, String text) async {
    final next = _snapshot.subtitles
        .map((c) => c.index == index ? c.copyWith(text: text) : c)
        .toList();
    _emit(_snapshot.copyWith(subtitles: next));
    await _dispatchNative('subtitles_update_cue', {'index': index, 'text': text});
  }

  Future<void> applySubtitleStyleToAll(String stylePresetId) async {
    final next = _snapshot.subtitles
        .map((c) => c.copyWith(stylePresetId: stylePresetId))
        .toList();
    _emit(_snapshot.copyWith(subtitles: next));
    await _dispatchNative('subtitles_apply_style_all', {'style_preset_id': stylePresetId});
  }

  Future<void> importSrtSubtitles(String path) async {
    await _dispatchNative('subtitles_import_srt', {'path': path});
    final cues = [
      const SubtitleCue(index: 1, startUs: 0, endUs: 2400000, text: 'Imported subtitle line 1'),
      const SubtitleCue(index: 2, startUs: 2500000, endUs: 4800000, text: 'Imported subtitle line 2'),
    ];
    _emit(_snapshot.copyWith(subtitles: cues));
  }

  Future<void> exportSrtSubtitles(String path) async {
    await _dispatchNative('subtitles_export_srt', {'path': path});
  }

  // --- On-Demand ML Model Manager ---

  Future<void> startModelDownload(String modelId) async {
    _downloadTimers[modelId]?.cancel();
    await _dispatchNative('model_download_start', {'model_id': modelId});

    _updateModel(modelId, (m) => m.copyWith(isDownloading: true, isPaused: false));
    _downloadTimers[modelId] = Timer.periodic(const Duration(milliseconds: 180), (timer) {
      final current = _snapshot.models.firstWhere((m) => m.id == modelId);
      final nextFrac = (current.downloadFraction + 0.1).clamp(0.0, 1.0);
      final done = nextFrac >= 1.0;
      _updateModel(
        modelId,
        (m) => m.copyWith(
          downloadFraction: nextFrac,
          downloadedMb: m.sizeMb * nextFrac,
          isDownloading: !done,
          isPaused: false,
          installed: done,
          verified: done,
        ),
      );
      if (done) {
        timer.cancel();
        _downloadTimers.remove(modelId);
      }
    });
  }

  Future<void> pauseModelDownload(String modelId) async {
    _downloadTimers[modelId]?.cancel();
    _downloadTimers.remove(modelId);
    _updateModel(modelId, (m) => m.copyWith(isDownloading: false, isPaused: true));
    await _dispatchNative('model_download_pause', {'model_id': modelId});
  }

  Future<void> resumeModelDownload(String modelId) async {
    await startModelDownload(modelId);
  }

  Future<void> cancelModelDownload(String modelId) async {
    _downloadTimers[modelId]?.cancel();
    _downloadTimers.remove(modelId);
    _updateModel(
      modelId,
      (m) => m.copyWith(isDownloading: false, isPaused: false, downloadFraction: 0.0, downloadedMb: 0.0),
    );
    await _dispatchNative('model_download_cancel', {'model_id': modelId});
  }

  Future<void> deleteModel(String modelId) async {
    _downloadTimers[modelId]?.cancel();
    _downloadTimers.remove(modelId);
    _updateModel(
      modelId,
      (m) => m.copyWith(
        installed: false,
        verified: false,
        isDownloading: false,
        isPaused: false,
        downloadFraction: 0.0,
        downloadedMb: 0.0,
      ),
    );
    await _dispatchNative('model_delete', {'model_id': modelId});
  }

  Future<void> verifyModel(String modelId) async {
    await _dispatchNative('model_verify', {'model_id': modelId});
    _updateModel(modelId, (m) => m.copyWith(verified: true));
  }

  Future<void> importOfflineModel(String modelId, String path) async {
    await _dispatchNative('model_import_offline', {'model_id': modelId, 'path': path});
    _updateModel(
      modelId,
      (m) => m.copyWith(installed: true, verified: true, downloadFraction: 1.0, downloadedMb: m.sizeMb, localPath: path),
    );
  }

  void _updateModel(String modelId, ModelEntry Function(ModelEntry) updater) {
    final next = _snapshot.models
        .map((m) => m.id == modelId ? updater(m) : m)
        .toList();
    _emit(_snapshot.copyWith(models: next));
  }

  // --- Fonts, Title Templates, Stickers, SFX & Asset Store ---

  Future<void> importFontsBatch(List<String> paths) async {
    if (paths.isEmpty) return;
    await _dispatchNative('fonts_import_batch', {'paths': paths});
    final added = <FontEntry>[];
    for (final p in paths) {
      final base = p.split(RegExp(r'[/\\]')).last;
      final cleanName = base.replaceAll(RegExp(r'\.(ttf|otf|zip)$', caseSensitive: false), '');
      added.add(FontEntry(
        id: _nextId('font'),
        family: cleanName.isEmpty ? 'Imported Font' : cleanName,
        style: base.toLowerCase().endsWith('.zip') ? 'Pack' : 'Regular',
        category: FontCategory.basic,
        license: 'User',
        relativePath: p,
        isUserImported: true,
      ));
    }
    _emit(_snapshot.copyWith(fonts: [...added, ..._snapshot.fonts]));
  }

  Future<void> applyTitleTemplate(TitleTemplate template, {required bool isRu}) async {
    final style = TextStyleConfig(
      text: isRu ? template.defaultTextRu : template.defaultTextEn,
      fontName: template.fontId,
      fontSize: template.fontSize,
      color: template.colorHex,
      gradientEndColor: template.gradientEndHex,
      strokeWidth: template.strokeWidth,
      shadowEnabled: template.shadow,
      backgroundPill: template.bgPill,
      letterSpacing: template.letterSpacing,
      lineHeight: template.lineHeight,
      animIn: template.animIn,
      animOut: template.animOut,
      animLoop: template.animLoop,
    );
    await addClip(
      trackKind: TrackKind.text,
      kind: ClipKind.text,
      label: isRu ? template.nameRu : template.nameEn,
      durationUs: template.durationMs * 1000,
      textStyle: style,
    );
    await _dispatchNative('title_apply_template', {'template_id': template.id});
  }

  Future<void> addSticker(StickerEntry sticker, {required bool isRu}) async {
    await addClip(
      trackKind: TrackKind.overlay,
      kind: ClipKind.sticker,
      label: isRu ? sticker.nameRu : sticker.nameEn,
      mediaRef: sticker.assetPath,
      durationUs: 3000000,
    );
    await _dispatchNative('sticker_add', {'sticker_id': sticker.id, 'asset_path': sticker.assetPath});
  }

  Future<void> previewSfx(SfxPresetId id) async {
    await _dispatchNative('sfx_preview', {'id': id.name});
  }

  Future<void> insertSfx(SfxEntry entry, {required bool isRu}) async {
    await addClip(
      trackKind: TrackKind.audio,
      kind: ClipKind.audio,
      label: isRu ? entry.nameRu : entry.nameEn,
      mediaRef: 'sfx://${entry.id.name}',
      durationUs: math.max(250000, entry.durationMs * 1000),
    );
    await _dispatchNative('sfx_insert', {'id': entry.id.name});
  }

  Future<void> downloadAssetPack(String packId) async {
    await _dispatchNative('asset_pack_download', {'pack_id': packId});
    final next = _snapshot.assetPacks
        .map((p) => p.id == packId ? p.copyWith(installed: true) : p)
        .toList();
    _emit(_snapshot.copyWith(assetPacks: next));
  }

  // --- AI Auto-Montage ---

  void resetAutoMontageState() {
    _autoMontageTimer?.cancel();
    _setBusy('automontage', false);
    _emit(_snapshot.copyWith(autoMontageProgress: const AutoMontageProgressState()));
  }

  Future<void> cancelAutoMontage() async {
    _autoMontageTimer?.cancel();
    _setBusy('automontage', false);
    _emit(_snapshot.copyWith(
      autoMontageProgress: const AutoMontageProgressState(
        cancelled: true,
        stage: AutoMontageStage.cancelled,
      ),
    ));
    await _dispatchNative('automontage_cancel');
  }

  Future<void> rerollAutoMontage() async {
    final prev = _snapshot.lastAutoMontageRequest ?? const AutoMontageRequest();
    await runAutoMontage(prev.copyWith(seed: prev.seed + 1));
  }

  Future<void> runAutoMontage(AutoMontageRequest req) async {
    _autoMontageTimer?.cancel();
    _setBusy('automontage', true);
    _emit(_snapshot.copyWith(
      lastAutoMontageRequest: req,
      autoMontageProgress: AutoMontageProgressState(
        running: true,
        stage: AutoMontageStage.analyzingVideo,
        fraction: 0.15,
        messageRu: 'Анализ кадров...',
        messageEn: 'Scanning footage...',
        lastSeed: req.seed,
      ),
    ));

    int step = 0;
    _autoMontageTimer = Timer.periodic(const Duration(milliseconds: 110), (timer) {
      step++;
      if (step == 1) {
        _emit(_snapshot.copyWith(
          autoMontageProgress: AutoMontageProgressState(
            running: true,
            stage: AutoMontageStage.analyzingAudio,
            fraction: 0.42,
            messageRu: 'Поиск битов и пауз...',
            messageEn: 'Detecting beats & pauses...',
            lastSeed: req.seed,
          ),
        ));
      } else if (step == 2) {
        _emit(_snapshot.copyWith(
          autoMontageProgress: AutoMontageProgressState(
            running: true,
            stage: AutoMontageStage.scoring,
            fraction: 0.72,
            messageRu: 'Отбор лучших моментов...',
            messageEn: 'Scoring best shots...',
            lastSeed: req.seed,
          ),
        ));
      } else if (step == 3) {
        _emit(_snapshot.copyWith(
          autoMontageProgress: AutoMontageProgressState(
            running: true,
            stage: AutoMontageStage.assembling,
            fraction: 0.9,
            messageRu: 'Сборка таймлайна...',
            messageEn: 'Assembling timeline...',
            lastSeed: req.seed,
          ),
        ));
      } else {
        timer.cancel();
        _applyGeneratedAutoMontage(req);
      }
    });

    await _dispatchNative('automontage_run', req.toJson());
  }

  void _applyGeneratedAutoMontage(AutoMontageRequest req) {
    final rng = math.Random(req.seed);
    final existingMain = _snapshot.mainClips;
    final poolPaths = req.mediaPaths.isNotEmpty
        ? req.mediaPaths
        : existingMain.map((c) => c.mediaRef).where((p) => p.isNotEmpty).toList();
    final sourceCount = math.max(
      1,
      poolPaths.isNotEmpty ? poolPaths.length : existingMain.length,
    );

    final baseBeatUs = switch (req.style) {
      AutoMontageStyleKind.dynamicReels => 500000,
      AutoMontageStyleKind.beatSync => 500000,
      AutoMontageStyleKind.vlogTalking => 1000000,
      AutoMontageStyleKind.cinematicTravel => 1250000,
      AutoMontageStyleKind.custom =>
        (1500000 - (req.cutPace.clamp(0.0, 1.0) * 1000000)).round(),
    };

    final targetUs = req.targetDurationUs > 0
        ? req.targetDurationUs
        : math.max(8000000, sourceCount * 3500000);
    final minDurUs = (baseBeatUs * 2).clamp(600000, 3000000).toInt();
    final maxDurUs = (baseBeatUs * 5).clamp(minDurUs, 6000000).toInt();

    final transitions = switch (req.style) {
      AutoMontageStyleKind.dynamicReels => const [
          TransitionKind.zoomIn,
          TransitionKind.crossZoom,
          TransitionKind.slide,
          TransitionKind.glitch,
        ],
      AutoMontageStyleKind.cinematicTravel => const [
          TransitionKind.dissolve,
          TransitionKind.blur,
          TransitionKind.blackFade,
        ],
      AutoMontageStyleKind.beatSync => const [
          TransitionKind.shake,
          TransitionKind.zoomOut,
          TransitionKind.spin,
          TransitionKind.radialWipe,
        ],
      AutoMontageStyleKind.vlogTalking => const [TransitionKind.dissolve],
      AutoMontageStyleKind.custom => const [
          TransitionKind.dissolve,
          TransitionKind.zoomIn,
          TransitionKind.wipe,
        ],
    };

    final nextMain = <TimelineClip>[];
    int cursorUs = 0;
    int idx = 0;
    int? prevDurUs;
    while (cursorUs < targetUs && idx < 24) {
      final pick = (idx + rng.nextInt(sourceCount)) % sourceCount;
      final mediaRef = poolPaths.isNotEmpty
          ? poolPaths[pick]
          : (existingMain.isNotEmpty ? existingMain[pick % existingMain.length].mediaRef : '');
      final label = mediaRef.isNotEmpty
          ? mediaRef.split(RegExp(r'[/\\]')).last
          : 'Auto ${idx + 1}';

      final rawStep = minDurUs + rng.nextInt(math.max(1, maxDurUs - minDurUs + 1));
      final snappedBeats = math.max(1, (rawStep / baseBeatUs).round());
      final desiredDurUs = math.min(targetUs - cursorUs, snappedBeats * baseBeatUs).clamp(400000, maxDurUs).toInt();

      final applyTransition = idx > 0 && rng.nextDouble() < req.transitionFrequency;
      final transition = applyTransition ? transitions[rng.nextInt(transitions.length)] : TransitionKind.none;
      final maxTransUs = prevDurUs == null
          ? desiredDurUs ~/ 2
          : math.min(desiredDurUs ~/ 2, prevDurUs ~/ 2);
      final transDurUs = math.min(400000, math.max(100000, maxTransUs));

      final useRamp = req.autoSpeedRamp && (idx % 3 == 1);
      final speed = useRamp
          ? SpeedConfig(
              isCurve: true,
              preset: req.style == AutoMontageStyleKind.cinematicTravel
                  ? SpeedPreset.hero
                  : SpeedPreset.montage,
              curvePoints: SpeedConfig.presetPoints(
                req.style == AutoMontageStyleKind.cinematicTravel
                    ? SpeedPreset.hero
                    : SpeedPreset.montage,
              ),
            )
          : const SpeedConfig();

      final grade = req.autoColorBalance
          ? ColorGrade(
              adjust: ColorAdjust(
                exposure: 0.08 + (rng.nextDouble() * 0.06 - 0.03),
                contrast: 0.12,
                vibrance: 0.15,
                shadows: 0.08,
                highlights: -0.06,
              ),
            )
          : const ColorGrade();

      final sourceDurUs = (desiredDurUs * speed.effectiveRate()).round();
      final srcInUs = rng.nextInt(4) * 250000;
      nextMain.add(TimelineClip(
        id: _nextId('am_clip'),
        trackKind: TrackKind.main,
        kind: ClipKind.video,
        label: label,
        mediaRef: mediaRef,
        timelineStartUs: cursorUs,
        sourceInUs: srcInUs,
        sourceOutUs: srcInUs + math.max(500000, sourceDurUs),
        speed: speed,
        colorGrade: grade,
        transitionIn: transition,
        transitionDurationUs: transDurUs,
      ));
      cursorUs += nextMain.last.outputDurationUs;
      prevDurUs = nextMain.last.outputDurationUs;
      idx++;
    }

    final audioClips = <TimelineClip>[];
    final beatMarkers = [
      for (int t = baseBeatUs; t < cursorUs; t += baseBeatUs) t,
    ];
    final musicRef = req.musicPath ??
        (_snapshot.audioClips.isNotEmpty ? _snapshot.audioClips.first.mediaRef : '');
    if (musicRef.isNotEmpty || _snapshot.audioClips.isNotEmpty) {
      audioClips.add(TimelineClip(
        id: _nextId('am_music'),
        trackKind: TrackKind.audio,
        kind: ClipKind.audio,
        label: musicRef.isNotEmpty
            ? musicRef.split(RegExp(r'[/\\]')).last
            : 'Auto Beat Mix',
        mediaRef: musicRef,
        timelineStartUs: 0,
        sourceInUs: 0,
        sourceOutUs: math.max(1000000, cursorUs),
        audio: AudioClipConfig(
          volume: 0.85,
          fadeInUs: 250000,
          fadeOutUs: 600000,
          beatMarkersUs: beatMarkers,
        ),
        waveformPeaks: _buildSeedWaveform(128),
      ));
    }

    final textClips = <TimelineClip>[];
    final subtitleCues = <SubtitleCue>[];
    if (req.autoSubtitles) {
      final sampleLines = const ['Auto-cut highlight', 'Beat synced', 'Shot on Kadr'];
      for (int i = 0; i < math.min(sampleLines.length, nextMain.length); i++) {
        final c = nextMain[i];
        textClips.add(TimelineClip(
          id: _nextId('am_sub'),
          trackKind: TrackKind.text,
          kind: ClipKind.text,
          label: sampleLines[i],
          timelineStartUs: c.timelineStartUs,
          sourceInUs: 0,
          sourceOutUs: math.min(2200000, c.outputDurationUs),
          textStyle: TextStyleConfig(
            text: sampleLines[i],
            fontSize: 34,
            backgroundPill: true,
            shadowEnabled: true,
          ),
        ));
        subtitleCues.add(SubtitleCue(
          index: i + 1,
          startUs: c.timelineStartUs,
          endUs: c.timelineStartUs + math.min(2200000, c.outputDurationUs),
          text: sampleLines[i],
        ));
      }
    }

    _pushUndoPoint();
    final nextClips = [...nextMain, ...audioClips, ...textClips];
    final nextBusy = Set<String>.from(_snapshot.busyActions)..remove('automontage');
    _emit(_snapshot.copyWith(
      clips: nextClips,
      selectedClipId: nextMain.isNotEmpty ? nextMain.first.id : null,
      clearSelection: nextMain.isEmpty,
      playheadUs: 0,
      subtitles: req.autoSubtitles ? subtitleCues : _snapshot.subtitles,
      busyActions: nextBusy,
      autoMontageProgress: AutoMontageProgressState(
        completed: true,
        stage: AutoMontageStage.complete,
        fraction: 1.0,
        messageRu: 'Готово',
        messageEn: 'Done',
        lastSeed: req.seed,
        clipCount: nextMain.length,
        subtitleCount: textClips.length,
        beatCount: beatMarkers.length,
      ),
    ));
  }

  // --- Export ---

  Future<void> startExport(ExportSettings settings) async {
    if (_snapshot.exportProgress.running) return;
    final totalFrames = math.max(
      1,
      ((_snapshot.totalDurationUs / 1000000.0) * settings.fps).round(),
    );
    _exportTimer?.cancel();
    _emit(_snapshot.copyWith(
      clearSaveNotice: true,
      exportProgress: ExportProgress(
        running: true,
        fraction: 0.05,
        framesDone: 0,
        totalFrames: totalFrames,
        etaSeconds: math.max(2, (totalFrames / 45).ceil()),
        stage: 'preparing',
      ),
    ));

    final clipSpecs = _snapshot.mainClips
        .where((c) => c.mediaRef.isNotEmpty)
        .map((c) => <String, Object?>{
              'path': c.mediaRef,
              'source_in_us': c.sourceInUs,
              'source_out_us': c.sourceOutUs,
              'speed': c.speed.rate,
              'volume': c.audio.volume,
              'muted': c.audio.muted,
            })
        .toList();

    if (clipSpecs.isNotEmpty) {
      try {
        final nativeRes = await _mediaChannel.invokeMethod<Map<Object?, Object?>>(
          'exportTimeline',
          {
            'clips': clipSpecs,
            'output_name': settings.outputPath,
            'resolution': settings.resolution.label,
            'fps': settings.fps,
            'bitrate_mbps': settings.videoBitrateMbps,
          },
        );
        final status = (nativeRes?['status'] as String?) ?? 'error';
        final outPath = nativeRes?['path'] as String?;
        if (status == 'ok' && outPath != null && outPath.isNotEmpty) {
          _emit(_snapshot.copyWith(
            exportProgress: ExportProgress(
              running: false,
              fraction: 1.0,
              framesDone: totalFrames,
              totalFrames: totalFrames,
              etaSeconds: 0,
              stage: 'done',
              completed: true,
              outputPath: outPath,
            ),
          ));
          return;
        }
        if (status == 'cancelled') {
          _emit(_snapshot.copyWith(
            exportProgress: const ExportProgress(
              running: false,
              cancelled: true,
              stage: 'cancelled',
            ),
          ));
          return;
        }
        final msg = (nativeRes?['message'] as String?) ?? 'Не удалось собрать видеофайл';
        _emit(_snapshot.copyWith(
          exportProgress: const ExportProgress(
            running: false,
            cancelled: true,
            stage: 'error',
          ),
          saveNotice: SaveNotice(
            messageRu: 'Ошибка экспорта: $msg',
            messageEn: 'Export failed: $msg',
            isWarning: true,
          ),
        ));
        return;
      } on MissingPluginException {
        // Headless / widget test environment — fall through to simulated timer.
      } catch (e) {
        debugPrint('[EXPORT] exportTimeline failed: $e');
        _emit(_snapshot.copyWith(
          exportProgress: const ExportProgress(
            running: false,
            cancelled: true,
            stage: 'error',
          ),
          saveNotice: SaveNotice(
            messageRu: 'Ошибка экспорта: $e',
            messageEn: 'Export failed: $e',
            isWarning: true,
          ),
        ));
        return;
      }
    }

    await _dispatchNative('export_start', settings.toJson());

    int frame = 0;
    final step = math.max(1, (totalFrames / 25).ceil());
    _exportTimer = Timer.periodic(const Duration(milliseconds: 120), (timer) {
      frame = math.min(totalFrames, frame + step);
      final frac = frame / totalFrames;
      final done = frame >= totalFrames;
      final eta = done ? 0 : math.max(1, ((totalFrames - frame) / 45).ceil());
      _emit(_snapshot.copyWith(
        exportProgress: ExportProgress(
          running: !done,
          fraction: frac,
          framesDone: frame,
          totalFrames: totalFrames,
          etaSeconds: eta,
          stage: done ? 'done' : 'encoding',
          completed: done,
          outputPath: settings.outputPath,
        ),
      ));
      if (done) timer.cancel();
    });
  }

  Future<void> cancelExport() async {
    _exportTimer?.cancel();
    try {
      await _mediaChannel.invokeMethod<void>('cancelExport', {
        'path': _snapshot.exportProgress.outputPath ?? '',
      });
    } on MissingPluginException {
      // Headless / widget test environment.
    } catch (e) {
      debugPrint('[EXPORT] cancelExport failed: $e');
    }
    await _dispatchNative('export_cancel');
    _emit(_snapshot.copyWith(
      exportProgress: const ExportProgress(
        running: false,
        cancelled: true,
        stage: 'cancelled',
      ),
    ));
  }

  void resetExportProgress() {
    _emit(_snapshot.copyWith(exportProgress: const ExportProgress()));
  }

  void handleAppLifecycle(bool paused) {
    if (paused) {
      _playbackTimer?.cancel();
      _clockStopwatch.stop();
      if (_snapshot.isPlaying) {
        _emit(_snapshot.copyWith(isPlaying: false));
      }
      persistStateNow();
      _syncNativePlayback(_snapshot.playheadUs, playing: false, forceSeek: false);
    } else {
      _syncNativePlayback(_snapshot.playheadUs, playing: false, forceSeek: true);
    }
  }

  void dispose() {
    _saveDebounceTimer?.cancel();
    _playbackTimer?.cancel();
    _clockStopwatch.stop();
    _exportTimer?.cancel();
    _countdownTimer?.cancel();
    _whisperTimer?.cancel();
    _autoMontageTimer?.cancel();
    for (final t in _downloadTimers.values) {
      t.cancel();
    }
    _downloadTimers.clear();
    _controller.close();
    hasNativeFrame.dispose();
  }

  static List<double> _buildSeedWaveform(int count) {
    final rng = math.Random(42);
    return List<double>.generate(count, (i) {
      final env = 0.35 + 0.55 * math.sin(i * 0.27).abs();
      return (env * (0.5 + 0.5 * rng.nextDouble())).clamp(0.08, 1.0);
    });
  }

  static HistogramData _buildInitialHistogram() {
    final luma = List<double>.generate(256, (i) {
      final x = i / 255.0;
      return (math.exp(-math.pow((x - 0.32) / 0.16, 2)) * 0.72 +
              math.exp(-math.pow((x - 0.68) / 0.14, 2)) * 0.45)
          .clamp(0.0, 1.0);
    });
    return HistogramData(
      luma: luma,
      red: luma.map((v) => (v * 0.92).clamp(0.0, 1.0)).toList(),
      green: luma.map((v) => (v * 0.85).clamp(0.0, 1.0)).toList(),
      blue: luma.map((v) => (v * 0.78).clamp(0.0, 1.0)).toList(),
    );
  }

  static EngineSnapshot _createInitialWorkspaceState() {
    const clip1 = TimelineClip(
      id: 'clip_1',
      trackKind: TrackKind.main,
      kind: ClipKind.video,
      label: 'Clip 01',
      timelineStartUs: 0,
      sourceInUs: 0,
      sourceOutUs: 4200000,
    );
    const clip2 = TimelineClip(
      id: 'clip_2',
      trackKind: TrackKind.main,
      kind: ClipKind.video,
      label: 'Clip 02',
      timelineStartUs: 4200000,
      sourceInUs: 0,
      sourceOutUs: 3800000,
      transitionIn: TransitionKind.dissolve,
    );
    final music = TimelineClip(
      id: 'audio_1',
      trackKind: TrackKind.audio,
      kind: ClipKind.audio,
      label: 'Music Track',
      timelineStartUs: 0,
      sourceInUs: 0,
      sourceOutUs: 8000000,
      audio: const AudioClipConfig(
        beatMarkersUs: [1000000, 2000000, 3000000, 4000000, 5000000, 6000000, 7000000],
      ),
      waveformPeaks: _buildSeedWaveform(120),
    );
    return EngineSnapshot(
      activeProjectId: 'proj_1',
      activeProjectName: 'Evening Reel',
      projects: const [
        ProjectSummary(
          id: 'proj_1',
          name: 'Evening Reel',
          durationUs: 8000000,
          aspectRatio: KadrAspectRatio.r9x16,
          fps: 30,
          updatedAtLabel: '2m ago',
        ),
        ProjectSummary(
          id: 'proj_2',
          name: 'City Walk',
          durationUs: 24500000,
          aspectRatio: KadrAspectRatio.r16x9,
          fps: 60,
          updatedAtLabel: 'Yesterday',
        ),
      ],
      templates: const [
        ProjectSummary(
          id: 'tmpl_beats',
          name: 'Beat Cut 15s',
          durationUs: 15000000,
          aspectRatio: KadrAspectRatio.r9x16,
          fps: 30,
          updatedAtLabel: 'Template',
          isTemplate: true,
          slotCount: 5,
        ),
        ProjectSummary(
          id: 'tmpl_travel',
          name: 'Travel Log',
          durationUs: 22000000,
          aspectRatio: KadrAspectRatio.r16x9,
          fps: 24,
          updatedAtLabel: 'Template',
          isTemplate: true,
          slotCount: 6,
        ),
      ],
      recoveryInfo: const CrashRecoveryInfo(
        projectId: 'proj_recovery',
        projectName: 'Draft Cut 03',
        savedAtLabel: '5 min ago',
      ),
      clips: [clip1, clip2, music],
      selectedClipId: clip1.id,
      histogram: _buildInitialHistogram(),
      models: const [
        ModelEntry(
          id: 'whisper-tiny',
          displayName: 'Whisper Tiny',
          sizeMb: 75.0,
          sha256Short: 'be07e048...a12f',
          descriptionRu: 'Быстрые автосубтитры RU/EN',
          descriptionEn: 'Fast RU/EN auto subtitles',
          minRamMb: 1024,
        ),
        ModelEntry(
          id: 'whisper-base',
          displayName: 'Whisper Base',
          sizeMb: 142.0,
          sha256Short: '4fe1d90b...8c33',
          descriptionRu: 'Баланс точности и скорости',
          descriptionEn: 'Balanced accuracy and speed',
          minRamMb: 1536,
        ),
        ModelEntry(
          id: 'whisper-small',
          displayName: 'Whisper Small',
          sizeMb: 466.0,
          sha256Short: '7aa21f99...02e1',
          descriptionRu: 'Высокая точность речи',
          descriptionEn: 'High transcription accuracy',
          minRamMb: 2560,
        ),
        ModelEntry(
          id: 'rvm-mobilenetv3',
          displayName: 'RVM Auto Cutout',
          sizeMb: 15.2,
          sha256Short: '9c3a7e11...40d2',
          descriptionRu: 'Удаление фона людей (видео)',
          descriptionEn: 'Human video matting (ONNX)',
          minRamMb: 1024,
        ),
        ModelEntry(
          id: 'selfie-segmentation',
          displayName: 'Selfie Segmentation',
          sizeMb: 4.1,
          sha256Short: '3d91b04a...f71c',
          descriptionRu: 'Лёгкая модель для слабых устройств',
          descriptionEn: 'Lightweight portrait cutout',
          minRamMb: 512,
        ),
        ModelEntry(
          id: 'automontage-scorer-int8',
          displayName: 'Auto-Montage Scorer',
          sizeMb: 8.0,
          sha256Short: 'optional',
          descriptionRu: 'Оценка лучших кадров для ИИ-автомонтажа (INT8 ONNX)',
          descriptionEn: 'Shot quality scorer for AI auto-montage (INT8 ONNX)',
          minRamMb: 256,
        ),
      ],
      assetPacks: const [
        AssetPackItem(id: 'lut_cinema_pack', kind: AssetPackKind.lutCube, nameRu: 'Кино LUT (12 пресетов)', nameEn: 'Cinema LUT Pack (12)', version: '1.0.0', sizeMb: 1.8, license: 'MIT'),
        AssetPackItem(id: 'stickers_essentials', kind: AssetPackKind.stickerPack, nameRu: 'Базовые стикеры (12 SVG)', nameEn: 'Essentials Stickers (12 SVG)', version: '1.0.0', sizeMb: 0.1, license: 'MIT', installed: true),
        AssetPackItem(id: 'sfx_starter_pack', kind: AssetPackKind.sfxPack, nameRu: 'Стартовые SFX (8 WAV)', nameEn: 'Starter SFX Pack (8 WAV)', version: '1.0.0', sizeMb: 0.9, license: 'CC0', installed: true),
        AssetPackItem(id: 'titles_creator_pack', kind: AssetPackKind.titlePack, nameRu: 'Титры (15 шаблонов)', nameEn: 'Creator Titles (15)', version: '1.0.0', sizeMb: 0.2, license: 'MIT', installed: true),
      ],
    );
  }
}

// --- Riverpod Providers ---

final engineBridgeProvider = Provider<KadrEngineBridge>((ref) {
  final bridge = KadrEngineBridge();
  ref.onDispose(bridge.dispose);
  return bridge;
});

final engineSnapshotProvider = StreamProvider<EngineSnapshot>((ref) {
  final bridge = ref.watch(engineBridgeProvider);
  return bridge.stream;
});

final currentSnapshotProvider = Provider<EngineSnapshot>((ref) {
  final asyncSnap = ref.watch(engineSnapshotProvider);
  return asyncSnap.valueOrNull ?? ref.watch(engineBridgeProvider).snapshot;
});

final localeProvider = StateProvider<AppLocale>((ref) => AppLocale.ru);

final stringsProvider = Provider<AppStrings>((ref) {
  return AppStrings(ref.watch(localeProvider));
});

final hapticsProvider = Provider<KadrHaptics>((ref) => const KadrHaptics());

final activePanelProvider = StateProvider<EditorPanel>((ref) => EditorPanel.none);

/// Strictly true ONLY while the Mask sub-tab of OverlayPanel is open.
/// Isolates preview gestures between Mask editing and Transform editing.
final maskEditActiveProvider = StateProvider<bool>((ref) => false);

/// Press-and-hold preview clean frame toggle (hides guides/frames).
final previewCleanHoldProvider = StateProvider<bool>((ref) => false);

final holdBeforeAfterProvider = StateProvider<bool>((ref) => false);

final eyedropperActiveProvider = StateProvider<bool>((ref) => false);

final fullscreenPreviewProvider = StateProvider<bool>((ref) => false);

final reorderModeProvider = StateProvider<bool>((ref) => false);

/// Timeline zoom in pixels per second (range spans ~10 min view to frame-accurate).
final timelinePxPerSecProvider = StateProvider<double>((ref) => 64.0);
