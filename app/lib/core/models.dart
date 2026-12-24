import 'dart:math' as math;

/// Supported canvas aspect ratios matching engine_timeline::AspectRatio.
enum KadrAspectRatio {
  r9x16('9:16', 9 / 16),
  r16x9('16:9', 16 / 9),
  r1x1('1:1', 1.0),
  r4x5('4:5', 4 / 5),
  r3x4('3:4', 3 / 4),
  r235x1('2.35:1', 2.35),
  original('Original', 9 / 16),
  custom('Custom', 9 / 16);

  const KadrAspectRatio(this.label, this.ratio);
  final String label;
  final double ratio;
}

enum CanvasBgKind { color, gradient, blurSource, image }

class CanvasBackground {
  const CanvasBackground({
    this.kind = CanvasBgKind.color,
    this.primaryColor = 0xFF000000,
    this.secondaryColor = 0xFF1A1A1C,
    this.blurRadius = 24.0,
    this.imagePath,
  });

  final CanvasBgKind kind;
  final int primaryColor;
  final int secondaryColor;
  final double blurRadius;
  final String? imagePath;

  CanvasBackground copyWith({
    CanvasBgKind? kind,
    int? primaryColor,
    int? secondaryColor,
    double? blurRadius,
    String? imagePath,
  }) {
    return CanvasBackground(
      kind: kind ?? this.kind,
      primaryColor: primaryColor ?? this.primaryColor,
      secondaryColor: secondaryColor ?? this.secondaryColor,
      blurRadius: blurRadius ?? this.blurRadius,
      imagePath: imagePath ?? this.imagePath,
    );
  }

  Map<String, Object?> toJson() => {
        'kind': kind.name,
        'primary_color': primaryColor,
        'secondary_color': secondaryColor,
        'blur_radius': blurRadius,
        'image_path': imagePath,
      };
}

enum TrackKind { main, overlay, text, audio, voiceover }

enum ClipKind { video, photo, gif, sticker, text, audio, voiceover }

enum EditorPanel { none, speed, color, audio, overlay }

enum MaskShape { none, linear, mirror, radial, rect, heart, star }

enum BlendModeKind {
  normal,
  darken,
  multiply,
  colorBurn,
  lighten,
  screen,
  overlay,
  softLight,
  hardLight,
  difference,
  exclusion,
}

/// 13 active GPU transitions + None, aligned with engine_timeline & engine_render.
enum TransitionKind {
  none,
  dissolve,
  blackFade,
  whiteFade,
  zoomIn,
  zoomOut,
  slide,
  wipe,
  blur,
  glitch,
  shake,
  spin,
  radialWipe,
  crossZoom,
}

/// 12 active GPU FX + None, aligned with engine_timeline & engine_render.
enum FxKind {
  none,
  glitch,
  chromaticAberration,
  vhs,
  filmGrain,
  flash,
  blur,
  zoomPulse,
  shake,
  halation,
  prismSplit,
  vignettePulse,
  retroScanlines,
}

enum SpeedPreset { montage, hero, bullet, jumpCut, flashIn, flashOut }

enum BeatDensity { low, medium, high }

enum VoiceChangerPreset { none, chipmunk, deep, robot, echo, telephone }

enum TextAnimationKind { none, fade, slide, pop, typewriter, bounce, pulse }

enum HslChannel { red, orange, yellow, green, aqua, blue, purple, magenta }

enum CurveChannel { master, red, green, blue }

enum ExportResolution {
  p720('720p', 720, 1280),
  p1080('1080p', 1080, 1920),
  k2('2K', 1440, 2560),
  k4('4K', 2160, 3840);

  const ExportResolution(this.label, this.shortSide, this.longSide);
  final String label;
  final int shortSide;
  final int longSide;
}

enum ExportCodec { h264, h265 }

enum MipLevel { detail1px, medium4px, overview16px }

enum WhisperModelSize { tiny, base, small }

enum WhisperLanguage { auto, ru, en }

enum FontCategory {
  basic,
  boldHeadline,
  cyrillicDisplay,
  handwritten,
  monospace,
}

enum SfxPresetId {
  whoosh,
  pop,
  click,
  cameraShutter,
  bassDrop,
  riser,
  ding,
  glitchZap,
}

enum AssetPackKind { font, lutCube, stickerPack, sfxPack, titlePack }

enum SaveDestinationKind { appInternal, externalFolder }

enum ExportDestinationKind { galleryPhotos, externalFiles }

class StoragePreferences {
  const StoragePreferences({
    this.projectMode = SaveDestinationKind.appInternal,
    this.externalFolderUri,
    this.externalFolderName,
    this.exportMode = ExportDestinationKind.galleryPhotos,
    this.rememberProjectChoice = false,
    this.rememberExportChoice = false,
  });

  final SaveDestinationKind projectMode;
  final String? externalFolderUri;
  final String? externalFolderName;
  final ExportDestinationKind exportMode;
  final bool rememberProjectChoice;
  final bool rememberExportChoice;

  StoragePreferences copyWith({
    SaveDestinationKind? projectMode,
    String? externalFolderUri,
    String? externalFolderName,
    bool clearExternalFolder = false,
    ExportDestinationKind? exportMode,
    bool? rememberProjectChoice,
    bool? rememberExportChoice,
  }) {
    return StoragePreferences(
      projectMode: projectMode ?? this.projectMode,
      externalFolderUri: clearExternalFolder ? null : (externalFolderUri ?? this.externalFolderUri),
      externalFolderName: clearExternalFolder ? null : (externalFolderName ?? this.externalFolderName),
      exportMode: exportMode ?? this.exportMode,
      rememberProjectChoice: rememberProjectChoice ?? this.rememberProjectChoice,
      rememberExportChoice: rememberExportChoice ?? this.rememberExportChoice,
    );
  }

  Map<String, Object?> toJson() => {
        'project_mode': projectMode.name,
        'external_folder_uri': externalFolderUri,
        'external_folder_name': externalFolderName,
        'export_mode': exportMode.name,
        'remember_project_choice': rememberProjectChoice,
        'remember_export_choice': rememberExportChoice,
      };

  static StoragePreferences fromJson(Map<String, dynamic> map) {
    final pMode = map['project_mode'] == SaveDestinationKind.externalFolder.name
        ? SaveDestinationKind.externalFolder
        : SaveDestinationKind.appInternal;
    final eMode = map['export_mode'] == ExportDestinationKind.externalFiles.name
        ? ExportDestinationKind.externalFiles
        : ExportDestinationKind.galleryPhotos;
    return StoragePreferences(
      projectMode: pMode,
      externalFolderUri: map['external_folder_uri'] as String?,
      externalFolderName: map['external_folder_name'] as String?,
      exportMode: eMode,
      rememberProjectChoice: map['remember_project_choice'] as bool? ?? false,
      rememberExportChoice: map['remember_export_choice'] as bool? ?? false,
    );
  }
}

class SaveNotice {
  const SaveNotice({
    required this.messageRu,
    required this.messageEn,
    this.isWarning = false,
    this.canChangeFolder = false,
  });

  final String messageRu;
  final String messageEn;
  final bool isWarning;
  final bool canChangeFolder;
}

enum AutoMontageStyleKind {
  dynamicReels,
  vlogTalking,
  cinematicTravel,
  beatSync,
  custom,
}

enum AutoMontageStage {
  idle,
  analyzingVideo,
  analyzingAudio,
  scoring,
  assembling,
  complete,
  cancelled,
}

class AutoMontagePresetMeta {
  const AutoMontagePresetMeta({
    required this.style,
    required this.nameRu,
    required this.nameEn,
    required this.descRu,
    required this.descEn,
    required this.cutPace,
    required this.transitionFrequency,
    required this.autoColorBalance,
    required this.autoSpeedRamp,
    required this.trimSilence,
    required this.autoSubtitles,
  });

  final AutoMontageStyleKind style;
  final String nameRu;
  final String nameEn;
  final String descRu;
  final String descEn;
  final double cutPace;
  final double transitionFrequency;
  final bool autoColorBalance;
  final bool autoSpeedRamp;
  final bool trimSilence;
  final bool autoSubtitles;
}

const List<AutoMontagePresetMeta> kAutoMontagePresets = [
  AutoMontagePresetMeta(
    style: AutoMontageStyleKind.dynamicReels,
    nameRu: 'Динамичный Reels',
    nameEn: 'Dynamic Reels',
    descRu: 'Быстрые склейки, зум и рампы скорости',
    descEn: 'Fast cuts, zooms, and speed ramps',
    cutPace: 0.82,
    transitionFrequency: 0.45,
    autoColorBalance: true,
    autoSpeedRamp: true,
    trimSilence: true,
    autoSubtitles: false,
  ),
  AutoMontagePresetMeta(
    style: AutoMontageStyleKind.vlogTalking,
    nameRu: 'Влог / Речь',
    nameEn: 'Talking Vlog',
    descRu: 'Вырезка пауз и автосубтитры',
    descEn: 'Silence trimming with auto subtitles',
    cutPace: 0.48,
    transitionFrequency: 0.15,
    autoColorBalance: true,
    autoSpeedRamp: false,
    trimSilence: true,
    autoSubtitles: true,
  ),
  AutoMontagePresetMeta(
    style: AutoMontageStyleKind.cinematicTravel,
    nameRu: 'Кино / Путешествия',
    nameEn: 'Cinematic Travel',
    descRu: 'Плавные наплывы, мягкий цвет и длинные планы',
    descEn: 'Smooth dissolves, balanced color, longer shots',
    cutPace: 0.28,
    transitionFrequency: 0.65,
    autoColorBalance: true,
    autoSpeedRamp: true,
    trimSilence: false,
    autoSubtitles: false,
  ),
  AutoMontagePresetMeta(
    style: AutoMontageStyleKind.beatSync,
    nameRu: 'Под бит',
    nameEn: 'Beat Sync',
    descRu: 'Склейки строго в сильные доли музыки',
    descEn: 'Cuts locked strictly to music beats',
    cutPace: 0.72,
    transitionFrequency: 0.55,
    autoColorBalance: true,
    autoSpeedRamp: true,
    trimSilence: false,
    autoSubtitles: false,
  ),
  AutoMontagePresetMeta(
    style: AutoMontageStyleKind.custom,
    nameRu: 'Свой стиль',
    nameEn: 'Custom',
    descRu: 'Ручная настройка темпа, переходов и эффектов',
    descEn: 'Manual pace, transitions, and toggles',
    cutPace: 0.55,
    transitionFrequency: 0.35,
    autoColorBalance: true,
    autoSpeedRamp: false,
    trimSilence: false,
    autoSubtitles: false,
  ),
];

class AutoMontageRequest {
  const AutoMontageRequest({
    this.style = AutoMontageStyleKind.dynamicReels,
    this.targetDurationUs = 30000000,
    this.cutPace = 0.75,
    this.transitionFrequency = 0.4,
    this.autoColorBalance = true,
    this.autoSpeedRamp = true,
    this.trimSilence = true,
    this.autoSubtitles = false,
    this.seed = 42,
    this.mediaPaths = const [],
    this.musicPath,
  });

  final AutoMontageStyleKind style;

  /// Target duration in microseconds (0 = Auto from source clips).
  final int targetDurationUs;
  final double cutPace;
  final double transitionFrequency;
  final bool autoColorBalance;
  final bool autoSpeedRamp;
  final bool trimSilence;
  final bool autoSubtitles;
  final int seed;
  final List<String> mediaPaths;
  final String? musicPath;

  AutoMontageRequest copyWith({
    AutoMontageStyleKind? style,
    int? targetDurationUs,
    double? cutPace,
    double? transitionFrequency,
    bool? autoColorBalance,
    bool? autoSpeedRamp,
    bool? trimSilence,
    bool? autoSubtitles,
    int? seed,
    List<String>? mediaPaths,
    String? musicPath,
    bool clearMusic = false,
  }) {
    return AutoMontageRequest(
      style: style ?? this.style,
      targetDurationUs: targetDurationUs ?? this.targetDurationUs,
      cutPace: cutPace ?? this.cutPace,
      transitionFrequency: transitionFrequency ?? this.transitionFrequency,
      autoColorBalance: autoColorBalance ?? this.autoColorBalance,
      autoSpeedRamp: autoSpeedRamp ?? this.autoSpeedRamp,
      trimSilence: trimSilence ?? this.trimSilence,
      autoSubtitles: autoSubtitles ?? this.autoSubtitles,
      seed: seed ?? this.seed,
      mediaPaths: mediaPaths ?? this.mediaPaths,
      musicPath: clearMusic ? null : (musicPath ?? this.musicPath),
    );
  }

  Map<String, Object?> toJson() => {
        'style': style.name,
        'target_duration_us': targetDurationUs,
        'cut_pace': cutPace,
        'transition_frequency': transitionFrequency,
        'auto_color_balance': autoColorBalance,
        'auto_speed_ramp': autoSpeedRamp,
        'trim_silence': trimSilence,
        'auto_subtitles': autoSubtitles,
        'seed': seed,
        'media_paths': mediaPaths,
        'music_path': musicPath,
      };
}

class AutoMontageProgressState {
  const AutoMontageProgressState({
    this.running = false,
    this.completed = false,
    this.cancelled = false,
    this.stage = AutoMontageStage.idle,
    this.fraction = 0.0,
    this.messageRu = '',
    this.messageEn = '',
    this.lastSeed = 42,
    this.clipCount = 0,
    this.subtitleCount = 0,
    this.beatCount = 0,
    this.usedOnnx = false,
  });

  final bool running;
  final bool completed;
  final bool cancelled;
  final AutoMontageStage stage;
  final double fraction;
  final String messageRu;
  final String messageEn;
  final int lastSeed;
  final int clipCount;
  final int subtitleCount;
  final int beatCount;
  final bool usedOnnx;
}

class CutoutConfig {
  const CutoutConfig({
    this.enabled = false,
    this.feather = 0.1,
    this.expand = 0.0,
    this.invert = false,
  });

  final bool enabled;

  /// Edge softness in [0.0, 1.0].
  final double feather;

  /// Edge expand/contract in [-1.0, 1.0].
  final double expand;

  final bool invert;

  CutoutConfig copyWith({
    bool? enabled,
    double? feather,
    double? expand,
    bool? invert,
  }) {
    return CutoutConfig(
      enabled: enabled ?? this.enabled,
      feather: feather ?? this.feather,
      expand: expand ?? this.expand,
      invert: invert ?? this.invert,
    );
  }

  Map<String, Object?> toJson() => {
        'enabled': enabled,
        'feather': feather,
        'expand': expand,
        'invert': invert,
      };
}

class SpeedControlPoint {
  const SpeedControlPoint({required this.x, required this.y});

  final double x;
  final double y;

  SpeedControlPoint copyWith({double? x, double? y}) =>
      SpeedControlPoint(x: x ?? this.x, y: y ?? this.y);

  Map<String, Object?> toJson() => {'x': x, 'y': y};
}

class SpeedConfig {
  const SpeedConfig({
    this.isCurve = false,
    this.rate = 1.0,
    this.keepPitch = true,
    this.preset,
    this.curvePoints = const [
      SpeedControlPoint(x: 0.0, y: 1.0),
      SpeedControlPoint(x: 1.0, y: 1.0),
    ],
  });

  final bool isCurve;
  final double rate;
  final bool keepPitch;
  final SpeedPreset? preset;
  final List<SpeedControlPoint> curvePoints;

  static List<SpeedControlPoint> presetPoints(SpeedPreset preset) {
    return switch (preset) {
      SpeedPreset.montage => const [
          SpeedControlPoint(x: 0.0, y: 1.0),
          SpeedControlPoint(x: 0.25, y: 3.2),
          SpeedControlPoint(x: 0.55, y: 0.5),
          SpeedControlPoint(x: 0.8, y: 2.5),
          SpeedControlPoint(x: 1.0, y: 1.0),
        ],
      SpeedPreset.hero => const [
          SpeedControlPoint(x: 0.0, y: 1.0),
          SpeedControlPoint(x: 0.35, y: 2.8),
          SpeedControlPoint(x: 0.5, y: 0.35),
          SpeedControlPoint(x: 0.7, y: 2.8),
          SpeedControlPoint(x: 1.0, y: 1.0),
        ],
      SpeedPreset.bullet => const [
          SpeedControlPoint(x: 0.0, y: 4.0),
          SpeedControlPoint(x: 0.4, y: 0.3),
          SpeedControlPoint(x: 0.7, y: 0.3),
          SpeedControlPoint(x: 1.0, y: 3.5),
        ],
      SpeedPreset.jumpCut => const [
          SpeedControlPoint(x: 0.0, y: 0.8),
          SpeedControlPoint(x: 0.45, y: 0.8),
          SpeedControlPoint(x: 0.5, y: 4.5),
          SpeedControlPoint(x: 0.58, y: 0.8),
          SpeedControlPoint(x: 1.0, y: 0.8),
        ],
      SpeedPreset.flashIn => const [
          SpeedControlPoint(x: 0.0, y: 5.0),
          SpeedControlPoint(x: 0.35, y: 1.0),
          SpeedControlPoint(x: 1.0, y: 1.0),
        ],
      SpeedPreset.flashOut => const [
          SpeedControlPoint(x: 0.0, y: 1.0),
          SpeedControlPoint(x: 0.65, y: 1.0),
          SpeedControlPoint(x: 1.0, y: 5.0),
        ],
    };
  }

  double effectiveRate() {
    if (!isCurve || curvePoints.length < 2) {
      return rate.clamp(0.1, 8.0);
    }
    double sumInv = 0;
    const samples = 24;
    for (int i = 0; i < samples; i++) {
      final u = (i + 0.5) / samples;
      final v = sampleCurve(u).clamp(0.1, 8.0);
      sumInv += 1.0 / v;
    }
    return (samples / sumInv).clamp(0.1, 8.0);
  }

  double sampleCurve(double u) {
    if (curvePoints.isEmpty) return 1.0;
    if (u <= curvePoints.first.x) return curvePoints.first.y;
    if (u >= curvePoints.last.x) return curvePoints.last.y;
    for (int i = 0; i < curvePoints.length - 1; i++) {
      final p0 = curvePoints[i];
      final p1 = curvePoints[i + 1];
      if (u >= p0.x && u <= p1.x) {
        final span = math.max(1e-6, p1.x - p0.x);
        final t = (u - p0.x) / span;
        final smooth = t * t * (3 - 2 * t);
        return p0.y + (p1.y - p0.y) * smooth;
      }
    }
    return 1.0;
  }

  SpeedConfig copyWith({
    bool? isCurve,
    double? rate,
    bool? keepPitch,
    SpeedPreset? preset,
    bool clearPreset = false,
    List<SpeedControlPoint>? curvePoints,
  }) {
    return SpeedConfig(
      isCurve: isCurve ?? this.isCurve,
      rate: rate ?? this.rate,
      keepPitch: keepPitch ?? this.keepPitch,
      preset: clearPreset ? null : (preset ?? this.preset),
      curvePoints: curvePoints ?? this.curvePoints,
    );
  }

  Map<String, Object?> toJson() => {
        'is_curve': isCurve,
        'rate': rate,
        'keep_pitch': keepPitch,
        'preset': preset?.name,
        'curve_points': curvePoints.map((p) => p.toJson()).toList(),
      };
}

class ColorAdjust {
  const ColorAdjust({
    this.exposure = 0,
    this.contrast = 0,
    this.brightness = 0,
    this.saturation = 0,
    this.vibrance = 0,
    this.temperature = 0,
    this.tint = 0,
    this.highlights = 0,
    this.shadows = 0,
    this.fade = 0,
    this.sharpen = 0,
    this.vignette = 0,
    this.grain = 0,
  });

  final double exposure;
  final double contrast;
  final double brightness;
  final double saturation;
  final double vibrance;
  final double temperature;
  final double tint;
  final double highlights;
  final double shadows;
  final double fade;
  final double sharpen;
  final double vignette;
  final double grain;

  double valueFor(String key) => switch (key) {
        'exposure' => exposure,
        'contrast' => contrast,
        'brightness' => brightness,
        'saturation' => saturation,
        'vibrance' => vibrance,
        'temperature' => temperature,
        'tint' => tint,
        'highlights' => highlights,
        'shadows' => shadows,
        'fade' => fade,
        'sharpen' => sharpen,
        'vignette' => vignette,
        'grain' => grain,
        _ => 0,
      };

  ColorAdjust withKey(String key, double value) => ColorAdjust(
        exposure: key == 'exposure' ? value : exposure,
        contrast: key == 'contrast' ? value : contrast,
        brightness: key == 'brightness' ? value : brightness,
        saturation: key == 'saturation' ? value : saturation,
        vibrance: key == 'vibrance' ? value : vibrance,
        temperature: key == 'temperature' ? value : temperature,
        tint: key == 'tint' ? value : tint,
        highlights: key == 'highlights' ? value : highlights,
        shadows: key == 'shadows' ? value : shadows,
        fade: key == 'fade' ? value : fade,
        sharpen: key == 'sharpen' ? value : sharpen,
        vignette: key == 'vignette' ? value : vignette,
        grain: key == 'grain' ? value : grain,
      );

  Map<String, double> toJson() => {
        'exposure': exposure,
        'contrast': contrast,
        'brightness': brightness,
        'saturation': saturation,
        'vibrance': vibrance,
        'temperature': temperature,
        'tint': tint,
        'highlights': highlights,
        'shadows': shadows,
        'fade': fade,
        'sharpen': sharpen,
        'vignette': vignette,
        'grain': grain,
      };
}

class CurvePoint {
  const CurvePoint(this.x, this.y);
  final double x;
  final double y;

  Map<String, double> toJson() => {'x': x, 'y': y};
}

class RgbCurves {
  const RgbCurves({
    this.master = const [CurvePoint(0, 0), CurvePoint(1, 1)],
    this.red = const [CurvePoint(0, 0), CurvePoint(1, 1)],
    this.green = const [CurvePoint(0, 0), CurvePoint(1, 1)],
    this.blue = const [CurvePoint(0, 0), CurvePoint(1, 1)],
  });

  final List<CurvePoint> master;
  final List<CurvePoint> red;
  final List<CurvePoint> green;
  final List<CurvePoint> blue;

  List<CurvePoint> forChannel(CurveChannel c) => switch (c) {
        CurveChannel.master => master,
        CurveChannel.red => red,
        CurveChannel.green => green,
        CurveChannel.blue => blue,
      };

  RgbCurves withChannel(CurveChannel c, List<CurvePoint> pts) {
    return RgbCurves(
      master: c == CurveChannel.master ? pts : master,
      red: c == CurveChannel.red ? pts : red,
      green: c == CurveChannel.green ? pts : green,
      blue: c == CurveChannel.blue ? pts : blue,
    );
  }

  Map<String, Object?> toJson() => {
        'master': master.map((p) => p.toJson()).toList(),
        'red': red.map((p) => p.toJson()).toList(),
        'green': green.map((p) => p.toJson()).toList(),
        'blue': blue.map((p) => p.toJson()).toList(),
      };
}

class HslAdjustment {
  const HslAdjustment({this.hue = 0, this.saturation = 0, this.luminance = 0});
  final double hue;
  final double saturation;
  final double luminance;

  HslAdjustment copyWith({double? hue, double? saturation, double? luminance}) =>
      HslAdjustment(
        hue: hue ?? this.hue,
        saturation: saturation ?? this.saturation,
        luminance: luminance ?? this.luminance,
      );

  Map<String, double> toJson() => {
        'hue': hue,
        'saturation': saturation,
        'luminance': luminance,
      };
}

class HslConfig {
  const HslConfig({this.channels = const {}});
  final Map<HslChannel, HslAdjustment> channels;

  HslAdjustment forChannel(HslChannel ch) =>
      channels[ch] ?? const HslAdjustment();

  HslConfig withChannel(HslChannel ch, HslAdjustment value) {
    final next = Map<HslChannel, HslAdjustment>.from(channels);
    next[ch] = value;
    return HslConfig(channels: next);
  }

  Map<String, Object?> toJson() => {
        for (final entry in channels.entries)
          entry.key.name: entry.value.toJson(),
      };
}

class LutConfig {
  const LutConfig({this.presetId, this.cubePath, this.intensity = 1.0});
  final String? presetId;
  final String? cubePath;
  final double intensity;

  LutConfig copyWith({
    String? presetId,
    String? cubePath,
    double? intensity,
    bool clearSource = false,
  }) {
    return LutConfig(
      presetId: clearSource ? null : (presetId ?? this.presetId),
      cubePath: clearSource ? null : (cubePath ?? this.cubePath),
      intensity: intensity ?? this.intensity,
    );
  }

  Map<String, Object?> toJson() => {
        'preset_id': presetId,
        'cube_path': cubePath,
        'intensity': intensity,
      };
}

class ColorGrade {
  const ColorGrade({
    this.adjust = const ColorAdjust(),
    this.curves = const RgbCurves(),
    this.hsl = const HslConfig(),
    this.lut = const LutConfig(),
  });

  final ColorAdjust adjust;
  final RgbCurves curves;
  final HslConfig hsl;
  final LutConfig lut;

  ColorGrade copyWith({
    ColorAdjust? adjust,
    RgbCurves? curves,
    HslConfig? hsl,
    LutConfig? lut,
  }) {
    return ColorGrade(
      adjust: adjust ?? this.adjust,
      curves: curves ?? this.curves,
      hsl: hsl ?? this.hsl,
      lut: lut ?? this.lut,
    );
  }

  Map<String, Object?> toJson() => {
        'adjust': adjust.toJson(),
        'curves': curves.toJson(),
        'hsl': hsl.toJson(),
        'lut': lut.toJson(),
      };
}

class MaskConfig {
  const MaskConfig({
    this.shape = MaskShape.none,
    this.centerX = 0.5,
    this.centerY = 0.5,
    this.scaleX = 0.5,
    this.scaleY = 0.5,
    this.rotationDeg = 0.0,
    this.feather = 0.05,
    this.invert = false,
  });

  final MaskShape shape;
  final double centerX;
  final double centerY;
  final double scaleX;
  final double scaleY;
  final double rotationDeg;
  final double feather;
  final bool invert;

  MaskConfig copyWith({
    MaskShape? shape,
    double? centerX,
    double? centerY,
    double? scaleX,
    double? scaleY,
    double? rotationDeg,
    double? feather,
    bool? invert,
  }) {
    return MaskConfig(
      shape: shape ?? this.shape,
      centerX: centerX ?? this.centerX,
      centerY: centerY ?? this.centerY,
      scaleX: scaleX ?? this.scaleX,
      scaleY: scaleY ?? this.scaleY,
      rotationDeg: rotationDeg ?? this.rotationDeg,
      feather: feather ?? this.feather,
      invert: invert ?? this.invert,
    );
  }

  Map<String, Object?> toJson() => {
        'shape': shape.name,
        'center_x': centerX,
        'center_y': centerY,
        'scale_x': scaleX,
        'scale_y': scaleY,
        'rotation_deg': rotationDeg,
        'feather': feather,
        'invert': invert,
      };
}

class ChromaKeyConfig {
  const ChromaKeyConfig({
    this.enabled = false,
    this.keyColor = 0xFF00C853,
    this.intensity = 0.35,
    this.spill = 0.25,
    this.smooth = 0.15,
  });

  final bool enabled;
  final int keyColor;
  final double intensity;
  final double spill;
  final double smooth;

  ChromaKeyConfig copyWith({
    bool? enabled,
    int? keyColor,
    double? intensity,
    double? spill,
    double? smooth,
  }) {
    return ChromaKeyConfig(
      enabled: enabled ?? this.enabled,
      keyColor: keyColor ?? this.keyColor,
      intensity: intensity ?? this.intensity,
      spill: spill ?? this.spill,
      smooth: smooth ?? this.smooth,
    );
  }

  Map<String, Object?> toJson() => {
        'enabled': enabled,
        'key_color': keyColor,
        'intensity': intensity,
        'spill': spill,
        'smooth': smooth,
      };
}

class Transform2D {
  const Transform2D({
    this.x = 0.0,
    this.y = 0.0,
    this.scale = 1.0,
    this.rotationDeg = 0.0,
    this.opacity = 1.0,
    this.mirrorX = false,
    this.flipY = false,
  });

  final double x;
  final double y;
  final double scale;
  final double rotationDeg;
  final double opacity;
  final bool mirrorX;
  final bool flipY;

  Transform2D copyWith({
    double? x,
    double? y,
    double? scale,
    double? rotationDeg,
    double? opacity,
    bool? mirrorX,
    bool? flipY,
  }) {
    return Transform2D(
      x: x ?? this.x,
      y: y ?? this.y,
      scale: scale ?? this.scale,
      rotationDeg: rotationDeg ?? this.rotationDeg,
      opacity: opacity ?? this.opacity,
      mirrorX: mirrorX ?? this.mirrorX,
      flipY: flipY ?? this.flipY,
    );
  }

  Map<String, Object?> toJson() => {
        'x': x,
        'y': y,
        'scale': scale,
        'rotation_deg': rotationDeg,
        'opacity': opacity,
        'mirror_x': mirrorX,
        'flip_y': flipY,
      };
}

class AudioClipConfig {
  const AudioClipConfig({
    this.volume = 1.0,
    this.muted = false,
    this.fadeInUs = 0,
    this.fadeOutUs = 0,
    this.denoise = 0.0,
    this.voiceChanger = VoiceChangerPreset.none,
    this.beatMarkersUs = const [],
    this.beatDensity = BeatDensity.medium,
  });

  final double volume;
  final bool muted;
  final int fadeInUs;
  final int fadeOutUs;
  final double denoise;
  final VoiceChangerPreset voiceChanger;
  final List<int> beatMarkersUs;
  final BeatDensity beatDensity;

  AudioClipConfig copyWith({
    double? volume,
    bool? muted,
    int? fadeInUs,
    int? fadeOutUs,
    double? denoise,
    VoiceChangerPreset? voiceChanger,
    List<int>? beatMarkersUs,
    BeatDensity? beatDensity,
  }) {
    return AudioClipConfig(
      volume: volume ?? this.volume,
      muted: muted ?? this.muted,
      fadeInUs: fadeInUs ?? this.fadeInUs,
      fadeOutUs: fadeOutUs ?? this.fadeOutUs,
      denoise: denoise ?? this.denoise,
      voiceChanger: voiceChanger ?? this.voiceChanger,
      beatMarkersUs: beatMarkersUs ?? this.beatMarkersUs,
      beatDensity: beatDensity ?? this.beatDensity,
    );
  }

  Map<String, Object?> toJson() => {
        'volume': volume,
        'muted': muted,
        'fade_in_us': fadeInUs,
        'fade_out_us': fadeOutUs,
        'denoise': denoise,
        'voice_changer': voiceChanger.name,
        'beat_markers_us': beatMarkersUs,
        'beat_density': beatDensity.name,
      };
}

class TextStyleConfig {
  const TextStyleConfig({
    this.text = 'Kadr',
    this.fontPath,
    this.fontName = 'Inter',
    this.fontSize = 42,
    this.color = 0xFFFFFFFF,
    this.gradientEndColor,
    this.strokeWidth = 0,
    this.strokeColor = 0xFF000000,
    this.shadowEnabled = false,
    this.backgroundPill = false,
    this.backgroundColor = 0x99000000,
    this.letterSpacing = 0.0,
    this.lineHeight = 1.2,
    this.animIn = TextAnimationKind.none,
    this.animOut = TextAnimationKind.none,
    this.animLoop = TextAnimationKind.none,
  });

  final String text;
  final String? fontPath;
  final String fontName;
  final double fontSize;
  final int color;
  final int? gradientEndColor;
  final double strokeWidth;
  final int strokeColor;
  final bool shadowEnabled;
  final bool backgroundPill;
  final int backgroundColor;
  final double letterSpacing;
  final double lineHeight;
  final TextAnimationKind animIn;
  final TextAnimationKind animOut;
  final TextAnimationKind animLoop;

  TextStyleConfig copyWith({
    String? text,
    String? fontPath,
    String? fontName,
    double? fontSize,
    int? color,
    int? gradientEndColor,
    bool clearGradient = false,
    double? strokeWidth,
    int? strokeColor,
    bool? shadowEnabled,
    bool? backgroundPill,
    int? backgroundColor,
    double? letterSpacing,
    double? lineHeight,
    TextAnimationKind? animIn,
    TextAnimationKind? animOut,
    TextAnimationKind? animLoop,
  }) {
    return TextStyleConfig(
      text: text ?? this.text,
      fontPath: fontPath ?? this.fontPath,
      fontName: fontName ?? this.fontName,
      fontSize: fontSize ?? this.fontSize,
      color: color ?? this.color,
      gradientEndColor:
          clearGradient ? null : (gradientEndColor ?? this.gradientEndColor),
      strokeWidth: strokeWidth ?? this.strokeWidth,
      strokeColor: strokeColor ?? this.strokeColor,
      shadowEnabled: shadowEnabled ?? this.shadowEnabled,
      backgroundPill: backgroundPill ?? this.backgroundPill,
      backgroundColor: backgroundColor ?? this.backgroundColor,
      letterSpacing: letterSpacing ?? this.letterSpacing,
      lineHeight: lineHeight ?? this.lineHeight,
      animIn: animIn ?? this.animIn,
      animOut: animOut ?? this.animOut,
      animLoop: animLoop ?? this.animLoop,
    );
  }

  Map<String, Object?> toJson() => {
        'text': text,
        'font_path': fontPath,
        'font_name': fontName,
        'font_size': fontSize,
        'color': color,
        'gradient_end_color': gradientEndColor,
        'stroke_width': strokeWidth,
        'stroke_color': strokeColor,
        'shadow_enabled': shadowEnabled,
        'background_pill': backgroundPill,
        'background_color': backgroundColor,
        'letter_spacing': letterSpacing,
        'line_height': lineHeight,
        'anim_in': animIn.name,
        'anim_out': animOut.name,
        'anim_loop': animLoop.name,
      };
}

class TimelineClip {
  const TimelineClip({
    required this.id,
    required this.trackKind,
    required this.kind,
    required this.label,
    required this.timelineStartUs,
    required this.sourceInUs,
    required this.sourceOutUs,
    this.mediaRef = '',
    this.trackIndex = 0,
    this.speed = const SpeedConfig(),
    this.reversed = false,
    this.frozen = false,
    this.cutout = const CutoutConfig(),
    this.transform = const Transform2D(),
    this.colorGrade = const ColorGrade(),
    this.mask = const MaskConfig(),
    this.chromaKey = const ChromaKeyConfig(),
    this.blendMode = BlendModeKind.normal,
    this.fx = FxKind.none,
    this.fxIntensity = 0.6,
    this.transitionIn = TransitionKind.none,
    this.transitionDurationUs = 400000,
    this.audio = const AudioClipConfig(),
    this.textStyle = const TextStyleConfig(),
    this.keyframesUs = const [],
    this.audioKeyframesUs = const [],
    this.waveformPeaks = const [],
    this.isTemplateSlot = false,
    this.mediaMissing = false,
  });

  final String id;
  final TrackKind trackKind;
  final ClipKind kind;
  final String label;
  final String mediaRef;
  final int trackIndex;
  final int timelineStartUs;
  final int sourceInUs;
  final int sourceOutUs;
  final SpeedConfig speed;
  final bool reversed;
  final bool frozen;
  final CutoutConfig cutout;
  final Transform2D transform;
  final ColorGrade colorGrade;
  final MaskConfig mask;
  final ChromaKeyConfig chromaKey;
  final BlendModeKind blendMode;
  final FxKind fx;
  final double fxIntensity;
  final TransitionKind transitionIn;
  final int transitionDurationUs;
  final AudioClipConfig audio;
  final TextStyleConfig textStyle;
  final List<int> keyframesUs;
  final List<int> audioKeyframesUs;
  final List<double> waveformPeaks;
  final bool isTemplateSlot;
  final bool mediaMissing;

  bool get autoCutout => cutout.enabled;

  int get sourceDurationUs => math.max(100000, sourceOutUs - sourceInUs);

  int get outputDurationUs {
    final eff = speed.effectiveRate();
    return math.max(100000, (sourceDurationUs / eff).round());
  }

  int get timelineEndUs => timelineStartUs + outputDurationUs;

  TimelineClip copyWith({
    String? id,
    TrackKind? trackKind,
    ClipKind? kind,
    String? label,
    String? mediaRef,
    int? trackIndex,
    int? timelineStartUs,
    int? sourceInUs,
    int? sourceOutUs,
    SpeedConfig? speed,
    bool? reversed,
    bool? frozen,
    CutoutConfig? cutout,
    bool? autoCutout,
    Transform2D? transform,
    ColorGrade? colorGrade,
    MaskConfig? mask,
    ChromaKeyConfig? chromaKey,
    BlendModeKind? blendMode,
    FxKind? fx,
    double? fxIntensity,
    TransitionKind? transitionIn,
    int? transitionDurationUs,
    AudioClipConfig? audio,
    TextStyleConfig? textStyle,
    List<int>? keyframesUs,
    List<int>? audioKeyframesUs,
    List<double>? waveformPeaks,
    bool? isTemplateSlot,
    bool? mediaMissing,
  }) {
    return TimelineClip(
      id: id ?? this.id,
      trackKind: trackKind ?? this.trackKind,
      kind: kind ?? this.kind,
      label: label ?? this.label,
      mediaRef: mediaRef ?? this.mediaRef,
      trackIndex: trackIndex ?? this.trackIndex,
      timelineStartUs: timelineStartUs ?? this.timelineStartUs,
      sourceInUs: sourceInUs ?? this.sourceInUs,
      sourceOutUs: sourceOutUs ?? this.sourceOutUs,
      speed: speed ?? this.speed,
      reversed: reversed ?? this.reversed,
      frozen: frozen ?? this.frozen,
      cutout: cutout ??
          (autoCutout != null ? this.cutout.copyWith(enabled: autoCutout) : this.cutout),
      transform: transform ?? this.transform,
      colorGrade: colorGrade ?? this.colorGrade,
      mask: mask ?? this.mask,
      chromaKey: chromaKey ?? this.chromaKey,
      blendMode: blendMode ?? this.blendMode,
      fx: fx ?? this.fx,
      fxIntensity: fxIntensity ?? this.fxIntensity,
      transitionIn: transitionIn ?? this.transitionIn,
      transitionDurationUs: transitionDurationUs ?? this.transitionDurationUs,
      audio: audio ?? this.audio,
      textStyle: textStyle ?? this.textStyle,
      keyframesUs: keyframesUs ?? this.keyframesUs,
      audioKeyframesUs: audioKeyframesUs ?? this.audioKeyframesUs,
      waveformPeaks: waveformPeaks ?? this.waveformPeaks,
      isTemplateSlot: isTemplateSlot ?? this.isTemplateSlot,
      mediaMissing: mediaMissing ?? this.mediaMissing,
    );
  }
}

class ProjectSummary {
  const ProjectSummary({
    required this.id,
    required this.name,
    required this.durationUs,
    required this.aspectRatio,
    required this.fps,
    required this.updatedAtLabel,
    this.isTemplate = false,
    this.slotCount = 0,
  });

  final String id;
  final String name;
  final int durationUs;
  final KadrAspectRatio aspectRatio;
  final int fps;
  final String updatedAtLabel;
  final bool isTemplate;
  final int slotCount;
}

class CrashRecoveryInfo {
  const CrashRecoveryInfo({
    required this.projectId,
    required this.projectName,
    required this.savedAtLabel,
  });

  final String projectId;
  final String projectName;
  final String savedAtLabel;
}

class ModelEntry {
  const ModelEntry({
    required this.id,
    required this.displayName,
    required this.sizeMb,
    required this.sha256Short,
    this.descriptionRu = '',
    this.descriptionEn = '',
    this.minRamMb = 1024,
    this.installed = false,
    this.verified = false,
    this.isDownloading = false,
    this.isPaused = false,
    this.downloadFraction = 0.0,
    this.downloadedMb = 0.0,
    this.localPath,
  });

  final String id;
  final String displayName;
  final double sizeMb;
  final String sha256Short;
  final String descriptionRu;
  final String descriptionEn;
  final int minRamMb;
  final bool installed;
  final bool verified;
  final bool isDownloading;
  final bool isPaused;
  final double downloadFraction;
  final double downloadedMb;
  final String? localPath;

  ModelEntry copyWith({
    bool? installed,
    bool? verified,
    bool? isDownloading,
    bool? isPaused,
    double? downloadFraction,
    double? downloadedMb,
    String? localPath,
  }) {
    return ModelEntry(
      id: id,
      displayName: displayName,
      sizeMb: sizeMb,
      sha256Short: sha256Short,
      descriptionRu: descriptionRu,
      descriptionEn: descriptionEn,
      minRamMb: minRamMb,
      installed: installed ?? this.installed,
      verified: verified ?? this.verified,
      isDownloading: isDownloading ?? this.isDownloading,
      isPaused: isPaused ?? this.isPaused,
      downloadFraction: downloadFraction ?? this.downloadFraction,
      downloadedMb: downloadedMb ?? this.downloadedMb,
      localPath: localPath ?? this.localPath,
    );
  }
}

class FontEntry {
  const FontEntry({
    required this.id,
    required this.family,
    required this.style,
    required this.category,
    required this.license,
    required this.relativePath,
    this.supportsCyrillic = true,
    this.supportsLatin = true,
    this.isUserImported = false,
  });

  final String id;
  final String family;
  final String style;
  final FontCategory category;
  final String license;
  final String relativePath;
  final bool supportsCyrillic;
  final bool supportsLatin;
  final bool isUserImported;
}

class TitleTemplate {
  const TitleTemplate({
    required this.id,
    required this.nameRu,
    required this.nameEn,
    required this.defaultTextRu,
    required this.defaultTextEn,
    required this.fontId,
    required this.fontSize,
    required this.colorHex,
    this.gradientEndHex,
    this.strokeWidth = 0,
    this.shadow = true,
    this.bgPill = false,
    this.letterSpacing = 0.0,
    this.lineHeight = 1.2,
    this.animIn = TextAnimationKind.fade,
    this.animOut = TextAnimationKind.fade,
    this.animLoop = TextAnimationKind.none,
    this.durationMs = 3000,
  });

  final String id;
  final String nameRu;
  final String nameEn;
  final String defaultTextRu;
  final String defaultTextEn;
  final String fontId;
  final double fontSize;
  final int colorHex;
  final int? gradientEndHex;
  final double strokeWidth;
  final bool shadow;
  final bool bgPill;
  final double letterSpacing;
  final double lineHeight;
  final TextAnimationKind animIn;
  final TextAnimationKind animOut;
  final TextAnimationKind animLoop;
  final int durationMs;
}

class StickerEntry {
  const StickerEntry({
    required this.id,
    required this.nameRu,
    required this.nameEn,
    required this.category,
    required this.assetPath,
  });

  final String id;
  final String nameRu;
  final String nameEn;
  final String category;
  final String assetPath;
}

class SfxEntry {
  const SfxEntry({
    required this.id,
    required this.nameRu,
    required this.nameEn,
    required this.category,
    required this.durationMs,
  });

  final SfxPresetId id;
  final String nameRu;
  final String nameEn;
  final String category;
  final int durationMs;
}

class AssetPackItem {
  const AssetPackItem({
    required this.id,
    required this.kind,
    required this.nameRu,
    required this.nameEn,
    required this.version,
    required this.sizeMb,
    required this.license,
    this.installed = false,
  });

  final String id;
  final AssetPackKind kind;
  final String nameRu;
  final String nameEn;
  final String version;
  final double sizeMb;
  final String license;
  final bool installed;

  AssetPackItem copyWith({bool? installed}) => AssetPackItem(
        id: id,
        kind: kind,
        nameRu: nameRu,
        nameEn: nameEn,
        version: version,
        sizeMb: sizeMb,
        license: license,
        installed: installed ?? this.installed,
      );
}

class SubtitleCue {
  const SubtitleCue({
    required this.index,
    required this.startUs,
    required this.endUs,
    required this.text,
    this.stylePresetId,
  });

  final int index;
  final int startUs;
  final int endUs;
  final String text;
  final String? stylePresetId;

  SubtitleCue copyWith({String? text, String? stylePresetId}) => SubtitleCue(
        index: index,
        startUs: startUs,
        endUs: endUs,
        text: text ?? this.text,
        stylePresetId: stylePresetId ?? this.stylePresetId,
      );
}

class ExportSettings {
  const ExportSettings({
    this.resolution = ExportResolution.p1080,
    this.fps = 30,
    this.codec = ExportCodec.h264,
    this.videoBitrateMbps = 18.0,
    this.audioBitrateKbps = 192,
    this.outputPath = '',
  });

  final ExportResolution resolution;
  final int fps;
  final ExportCodec codec;
  final double videoBitrateMbps;
  final int audioBitrateKbps;
  final String outputPath;

  double estimateSizeMb(int durationUs) {
    final seconds = math.max(0.0, durationUs / 1000000.0);
    final videoBits = videoBitrateMbps * 1000000.0 * seconds;
    final audioBits = audioBitrateKbps * 1000.0 * seconds;
    return ((videoBits + audioBits) / 8.0 / (1024.0 * 1024.0)) * 1.04;
  }

  ExportSettings copyWith({
    ExportResolution? resolution,
    int? fps,
    ExportCodec? codec,
    double? videoBitrateMbps,
    int? audioBitrateKbps,
    String? outputPath,
  }) {
    return ExportSettings(
      resolution: resolution ?? this.resolution,
      fps: fps ?? this.fps,
      codec: codec ?? this.codec,
      videoBitrateMbps: videoBitrateMbps ?? this.videoBitrateMbps,
      audioBitrateKbps: audioBitrateKbps ?? this.audioBitrateKbps,
      outputPath: outputPath ?? this.outputPath,
    );
  }

  Map<String, Object?> toJson() => {
        'resolution': resolution.label,
        'fps': fps,
        'codec': codec.name,
        'video_bitrate_mbps': videoBitrateMbps,
        'audio_bitrate_kbps': audioBitrateKbps,
        'output_path': outputPath,
      };
}

class ExportProgress {
  const ExportProgress({
    this.running = false,
    this.fraction = 0.0,
    this.framesDone = 0,
    this.totalFrames = 0,
    this.etaSeconds = 0,
    this.stage = 'idle',
    this.completed = false,
    this.cancelled = false,
    this.outputPath,
  });

  final bool running;
  final double fraction;
  final int framesDone;
  final int totalFrames;
  final int etaSeconds;
  final String stage;
  final bool completed;
  final bool cancelled;
  final String? outputPath;
}

class HistogramData {
  const HistogramData({
    this.luma = const [],
    this.red = const [],
    this.green = const [],
    this.blue = const [],
  });

  final List<double> luma;
  final List<double> red;
  final List<double> green;
  final List<double> blue;

  bool get isEmpty => luma.isEmpty;
}

class BuiltinLutPreset {
  const BuiltinLutPreset({
    required this.id,
    required this.category,
    required this.nameEn,
    required this.nameRu,
    required this.swatchHex,
  });

  final String id;
  final String category;
  final String nameEn;
  final String nameRu;
  final int swatchHex;
}

const List<BuiltinLutPreset> kBuiltinLutPresets = [
  BuiltinLutPreset(id: 'cinematic_01', category: 'Cinematic', nameEn: 'Cinema', nameRu: 'Кино', swatchHex: 0xFF3E5C76),
  BuiltinLutPreset(id: 'vintage_01', category: 'Vintage', nameEn: 'Vintage', nameRu: 'Винтаж', swatchHex: 0xFF8C6D46),
  BuiltinLutPreset(id: 'teal_orange_01', category: 'Teal & Orange', nameEn: 'Teal/Orange', nameRu: 'Бирюза/Оранж', swatchHex: 0xFF2B7A78),
  BuiltinLutPreset(id: 'bw_film_01', category: 'B&W Film', nameEn: 'B&W Film', nameRu: 'Ч/Б плёнка', swatchHex: 0xFF5C5C60),
  BuiltinLutPreset(id: 'warm_portrait_01', category: 'Warm Portrait', nameEn: 'Warm', nameRu: 'Тёплый', swatchHex: 0xFFB07D62),
  BuiltinLutPreset(id: 'moody_01', category: 'Moody', nameEn: 'Moody', nameRu: 'Мрачный', swatchHex: 0xFF37474F),
];

const List<FontEntry> kStarterFonts = [
  FontEntry(id: 'inter', family: 'Inter', style: 'Regular / Bold', category: FontCategory.basic, license: 'SIL OFL', relativePath: 'assets/fonts/Inter.ttf'),
  FontEntry(id: 'montserrat', family: 'Montserrat', style: 'Variable', category: FontCategory.boldHeadline, license: 'SIL OFL', relativePath: 'assets/fonts/Montserrat.ttf'),
  FontEntry(id: 'oswald', family: 'Oswald', style: 'Variable', category: FontCategory.boldHeadline, license: 'SIL OFL', relativePath: 'assets/fonts/Oswald.ttf'),
  FontEntry(id: 'bebas_neue', family: 'Bebas Neue', style: 'Regular', category: FontCategory.cyrillicDisplay, license: 'SIL OFL', relativePath: 'assets/fonts/BebasNeue-Regular.ttf'),
  FontEntry(id: 'playfair_display', family: 'Playfair Display', style: 'Variable', category: FontCategory.cyrillicDisplay, license: 'SIL OFL', relativePath: 'assets/fonts/PlayfairDisplay.ttf'),
  FontEntry(id: 'caveat', family: 'Caveat', style: 'Variable', category: FontCategory.handwritten, license: 'SIL OFL', relativePath: 'assets/fonts/Caveat.ttf'),
  FontEntry(id: 'jetbrains_mono', family: 'JetBrains Mono', style: 'Variable', category: FontCategory.monospace, license: 'SIL OFL', relativePath: 'assets/fonts/JetBrainsMono.ttf'),
];

const List<StickerEntry> kStarterStickers = [
  StickerEntry(id: 'arrow_curve', nameRu: 'Стрелка дуга', nameEn: 'Curve Arrow', category: 'Arrows', assetPath: 'assets/stickers/arrow_curve.svg'),
  StickerEntry(id: 'arrow_bold', nameRu: 'Стрелка жирная', nameEn: 'Bold Arrow', category: 'Arrows', assetPath: 'assets/stickers/arrow_bold.svg'),
  StickerEntry(id: 'badge_new', nameRu: 'Бейдж NEW', nameEn: 'NEW Badge', category: 'Badges', assetPath: 'assets/stickers/badge_new.svg'),
  StickerEntry(id: 'badge_pro', nameRu: 'Бейдж PRO', nameEn: 'PRO Badge', category: 'Badges', assetPath: 'assets/stickers/badge_pro.svg'),
  StickerEntry(id: 'frame_cinema', nameRu: 'Кинорамка', nameEn: 'Cinema Frame', category: 'Frames', assetPath: 'assets/stickers/frame_cinema.svg'),
  StickerEntry(id: 'frame_polaroid', nameRu: 'Полароид', nameEn: 'Polaroid', category: 'Frames', assetPath: 'assets/stickers/frame_polaroid.svg'),
  StickerEntry(id: 'rec_dot', nameRu: 'REC', nameEn: 'REC Dot', category: 'HUD', assetPath: 'assets/stickers/rec_dot.svg'),
  StickerEntry(id: 'star_burst', nameRu: 'Звезда', nameEn: 'Star Burst', category: 'Icons', assetPath: 'assets/stickers/star_burst.svg'),
  StickerEntry(id: 'sparkle', nameRu: 'Искра', nameEn: 'Sparkle', category: 'Icons', assetPath: 'assets/stickers/sparkle.svg'),
  StickerEntry(id: 'speech_bubble', nameRu: 'Облачко', nameEn: 'Speech Bubble', category: 'Icons', assetPath: 'assets/stickers/speech_bubble.svg'),
  StickerEntry(id: 'location_pin', nameRu: 'Геометка', nameEn: 'Location Pin', category: 'HUD', assetPath: 'assets/stickers/location_pin.svg'),
  StickerEntry(id: 'subscribe_pill', nameRu: 'Подписка', nameEn: 'Subscribe', category: 'Badges', assetPath: 'assets/stickers/subscribe_pill.svg'),
];

const List<SfxEntry> kStarterSfx = [
  SfxEntry(id: SfxPresetId.whoosh, nameRu: 'Свуш', nameEn: 'Whoosh', category: 'Transition', durationMs: 420),
  SfxEntry(id: SfxPresetId.pop, nameRu: 'Поп', nameEn: 'Pop', category: 'UI', durationMs: 140),
  SfxEntry(id: SfxPresetId.click, nameRu: 'Клик', nameEn: 'Click', category: 'UI', durationMs: 65),
  SfxEntry(id: SfxPresetId.cameraShutter, nameRu: 'Затвор камеры', nameEn: 'Shutter', category: 'Foley', durationMs: 210),
  SfxEntry(id: SfxPresetId.bassDrop, nameRu: 'Бас-дроп', nameEn: 'Bass Drop', category: 'Impact', durationMs: 950),
  SfxEntry(id: SfxPresetId.riser, nameRu: 'Райзер', nameEn: 'Riser', category: 'Tension', durationMs: 1600),
  SfxEntry(id: SfxPresetId.ding, nameRu: 'Колокольчик', nameEn: 'Ding', category: 'UI', durationMs: 620),
  SfxEntry(id: SfxPresetId.glitchZap, nameRu: 'Глитч-зап', nameEn: 'Glitch Zap', category: 'FX', durationMs: 320),
];

const List<TitleTemplate> kStarterTitleTemplates = [
  TitleTemplate(id: 'title_clean_lower', nameRu: 'Чистая плашка', nameEn: 'Clean Lower', defaultTextRu: 'Заголовок', defaultTextEn: 'Headline', fontId: 'inter', fontSize: 36, colorHex: 0xFFFFFFFF, bgPill: true, letterSpacing: 0.4, animIn: TextAnimationKind.slide),
  TitleTemplate(id: 'title_bold_punch', nameRu: 'Жирный удар', nameEn: 'Bold Punch', defaultTextRu: 'ВНИМАНИЕ', defaultTextEn: 'WATCH THIS', fontId: 'montserrat', fontSize: 58, colorHex: 0xFFF5C518, strokeWidth: 4, animIn: TextAnimationKind.pop),
  TitleTemplate(id: 'title_cinema_open', nameRu: 'Кинотитр', nameEn: 'Cinema Open', defaultTextRu: 'ГЛАВА ПЕРВАЯ', defaultTextEn: 'CHAPTER ONE', fontId: 'playfair_display', fontSize: 46, colorHex: 0xFFF5F5F7, letterSpacing: 4.0, durationMs: 3500),
  TitleTemplate(id: 'title_neon_cyan', nameRu: 'Неон Циан', nameEn: 'Cyan Glow', defaultTextRu: 'НОЧНОЙ ГОРОД', defaultTextEn: 'NIGHT CITY', fontId: 'bebas_neue', fontSize: 62, colorHex: 0xFF00D1FF, gradientEndHex: 0xFFF5C518, strokeWidth: 2, letterSpacing: 2.0, animIn: TextAnimationKind.slide, animLoop: TextAnimationKind.pulse),
  TitleTemplate(id: 'title_hand_note', nameRu: 'От руки', nameEn: 'Hand Note', defaultTextRu: 'Тот самый день', defaultTextEn: 'That one day', fontId: 'caveat', fontSize: 52, colorHex: 0xFFFFF4D6, animIn: TextAnimationKind.typewriter),
  TitleTemplate(id: 'title_code_stamp', nameRu: 'Моноштамп', nameEn: 'Mono Stamp', defaultTextRu: '23:45 // АЛМАТЫ', defaultTextEn: '23:45 // CITY', fontId: 'jetbrains_mono', fontSize: 28, colorHex: 0xFF00D1FF, shadow: false, bgPill: true, letterSpacing: 1.4, animIn: TextAnimationKind.typewriter),
  TitleTemplate(id: 'title_reel_hook', nameRu: 'Хук Reels', nameEn: 'Reel Hook', defaultTextRu: '3 способа', defaultTextEn: '3 quick tips', fontId: 'oswald', fontSize: 54, colorHex: 0xFF0D0D0E, shadow: false, bgPill: true, animIn: TextAnimationKind.bounce),
  TitleTemplate(id: 'title_caption_sub', nameRu: 'Субтитр-плашка', nameEn: 'Caption Pill', defaultTextRu: 'Субтитры здесь', defaultTextEn: 'Captions here', fontId: 'inter', fontSize: 30, colorHex: 0xFFFFFFFF, shadow: false, bgPill: true),
  TitleTemplate(id: 'title_impact_stack', nameRu: 'Контраст стек', nameEn: 'Impact Stack', defaultTextRu: 'СДЕЛАЙ\nГРОМЧЕ', defaultTextEn: 'TURN IT\nLOUDER', fontId: 'bebas_neue', fontSize: 68, colorHex: 0xFFFFFFFF, strokeWidth: 3, letterSpacing: 1.8, lineHeight: 0.96, animIn: TextAnimationKind.pop),
  TitleTemplate(id: 'title_editorial', nameRu: 'Журнальный', nameEn: 'Editorial', defaultTextRu: 'История кадра', defaultTextEn: 'Behind frame', fontId: 'playfair_display', fontSize: 44, colorHex: 0xFFF5C518, gradientEndHex: 0xFFFFFFFF, letterSpacing: 0.6),
  TitleTemplate(id: 'title_vlog_day', nameRu: 'День влога', nameEn: 'Vlog Day', defaultTextRu: 'ДЕНЬ 01', defaultTextEn: 'DAY 01', fontId: 'oswald', fontSize: 48, colorHex: 0xFFFFFFFF, strokeWidth: 2.5, bgPill: true, letterSpacing: 2.2, animIn: TextAnimationKind.slide),
  TitleTemplate(id: 'title_minimal_outro', nameRu: 'Минимал аутро', nameEn: 'Min Outro', defaultTextRu: 'Спасибо за просмотр', defaultTextEn: 'Thanks for watching', fontId: 'inter', fontSize: 34, colorHex: 0xFFF5F5F7, shadow: false, letterSpacing: 1.8),
  TitleTemplate(id: 'title_pulse_cta', nameRu: 'Призыв CTA', nameEn: 'Pulse CTA', defaultTextRu: 'ПОДПИШИСЬ', defaultTextEn: 'FOLLOW', fontId: 'montserrat', fontSize: 42, colorHex: 0xFFFFFFFF, bgPill: true, letterSpacing: 1.0, animIn: TextAnimationKind.bounce, animLoop: TextAnimationKind.pulse),
  TitleTemplate(id: 'title_signature', nameRu: 'Подпись', nameEn: 'Signature', defaultTextRu: 'снято на телефон', defaultTextEn: 'shot on phone', fontId: 'caveat', fontSize: 40, colorHex: 0xFFE0E0E8),
  TitleTemplate(id: 'title_spec_hud', nameRu: 'Камера HUD', nameEn: 'Spec HUD', defaultTextRu: '4K · 60 FPS', defaultTextEn: '4K · 60 FPS', fontId: 'jetbrains_mono', fontSize: 24, colorHex: 0xFFF5C518, shadow: false, bgPill: true, letterSpacing: 1.6, animIn: TextAnimationKind.typewriter),
];

class EngineSnapshot {
  const EngineSnapshot({
    this.activeProjectId = '',
    this.activeProjectName = 'Untitled',
    this.projects = const [],
    this.templates = const [],
    this.recoveryInfo,
    this.aspectRatio = KadrAspectRatio.r9x16,
    this.customWidth = 1080,
    this.customHeight = 1920,
    this.fps = 30,
    this.canvasBackground = const CanvasBackground(),
    this.clips = const [],
    this.selectedClipId,
    this.playheadUs = 0,
    this.isPlaying = false,
    this.canUndo = false,
    this.canRedo = false,
    this.beatSnapEnabled = true,
    this.isRecordingVoiceover = false,
    this.voiceoverCountdown = 0,
    this.histogram = const HistogramData(),
    this.models = const [],
    this.fonts = kStarterFonts,
    this.assetPacks = const [],
    this.subtitles = const [],
    this.whisperModel = WhisperModelSize.tiny,
    this.whisperLanguage = WhisperLanguage.auto,
    this.isTranscribing = false,
    this.transcribeProgress = 0.0,
    this.cutoutCacheMb = 0.0,
    this.exportProgress = const ExportProgress(),
    this.busyActions = const {},
    this.autoMontageProgress = const AutoMontageProgressState(),
    this.lastAutoMontageRequest,
    this.storagePreferences = const StoragePreferences(),
    this.saveNotice,
    this.previewTextureId,
    this.lastCommand,
    this.lastError,
  });

  final String activeProjectId;
  final String activeProjectName;
  final List<ProjectSummary> projects;
  final List<ProjectSummary> templates;
  final CrashRecoveryInfo? recoveryInfo;
  final KadrAspectRatio aspectRatio;
  final int customWidth;
  final int customHeight;
  final int fps;
  final CanvasBackground canvasBackground;
  final List<TimelineClip> clips;
  final String? selectedClipId;
  final int playheadUs;
  final bool isPlaying;
  final bool canUndo;
  final bool canRedo;
  final bool beatSnapEnabled;
  final bool isRecordingVoiceover;
  final int voiceoverCountdown;
  final HistogramData histogram;
  final List<ModelEntry> models;
  final List<FontEntry> fonts;
  final List<AssetPackItem> assetPacks;
  final List<SubtitleCue> subtitles;
  final WhisperModelSize whisperModel;
  final WhisperLanguage whisperLanguage;
  final bool isTranscribing;
  final double transcribeProgress;
  final double cutoutCacheMb;
  final ExportProgress exportProgress;
  final Set<String> busyActions;
  final AutoMontageProgressState autoMontageProgress;
  final AutoMontageRequest? lastAutoMontageRequest;
  final StoragePreferences storagePreferences;
  final SaveNotice? saveNotice;
  final int? previewTextureId;
  final String? lastCommand;
  final String? lastError;

  bool isBusy(String action) => busyActions.contains(action);

  double get totalModelDiskMb {
    double sum = 0;
    for (final m in models) {
      if (m.installed) {
        sum += m.sizeMb;
      } else if (m.downloadedMb > 0) {
        sum += m.downloadedMb;
      }
    }
    return sum;
  }

  TimelineClip? get selectedClip {
    if (selectedClipId == null) return null;
    for (final clip in clips) {
      if (clip.id == selectedClipId) return clip;
    }
    return null;
  }

  List<TimelineClip> get mainClips {
    final list = clips.where((c) => c.trackKind == TrackKind.main).toList();
    list.sort((a, b) => a.timelineStartUs.compareTo(b.timelineStartUs));
    return list;
  }

  List<TimelineClip> get overlayClips {
    final list = clips
        .where((c) => c.trackKind == TrackKind.overlay || c.trackKind == TrackKind.text)
        .toList();
    list.sort((a, b) => a.trackIndex.compareTo(b.trackIndex));
    return list;
  }

  List<TimelineClip> get audioClips {
    final list = clips
        .where((c) => c.trackKind == TrackKind.audio || c.trackKind == TrackKind.voiceover)
        .toList();
    list.sort((a, b) => a.trackIndex.compareTo(b.trackIndex));
    return list;
  }

  List<int> get mainCutBoundariesUs {
    final cuts = <int>{0};
    for (final c in mainClips) {
      cuts.add(c.timelineStartUs);
      cuts.add(c.timelineEndUs);
    }
    final sorted = cuts.toList()..sort();
    return sorted;
  }

  List<int> get allBeatMarkersUs {
    final set = <int>{};
    for (final clip in clips) {
      for (final beat in clip.audio.beatMarkersUs) {
        set.add(clip.timelineStartUs + beat);
      }
    }
    final sorted = set.toList()..sort();
    return sorted;
  }

  int get totalDurationUs {
    int maxEnd = 0;
    for (final clip in clips) {
      if (clip.timelineEndUs > maxEnd) maxEnd = clip.timelineEndUs;
    }
    return maxEnd;
  }

  double get effectiveAspectRatio {
    if (aspectRatio == KadrAspectRatio.custom && customHeight > 0) {
      return customWidth / customHeight;
    }
    return aspectRatio.ratio;
  }

  EngineSnapshot copyWith({
    String? activeProjectId,
    String? activeProjectName,
    List<ProjectSummary>? projects,
    List<ProjectSummary>? templates,
    CrashRecoveryInfo? recoveryInfo,
    bool clearRecovery = false,
    KadrAspectRatio? aspectRatio,
    int? customWidth,
    int? customHeight,
    int? fps,
    CanvasBackground? canvasBackground,
    List<TimelineClip>? clips,
    String? selectedClipId,
    bool clearSelection = false,
    int? playheadUs,
    bool? isPlaying,
    bool? canUndo,
    bool? canRedo,
    bool? beatSnapEnabled,
    bool? isRecordingVoiceover,
    int? voiceoverCountdown,
    HistogramData? histogram,
    List<ModelEntry>? models,
    List<FontEntry>? fonts,
    List<AssetPackItem>? assetPacks,
    List<SubtitleCue>? subtitles,
    WhisperModelSize? whisperModel,
    WhisperLanguage? whisperLanguage,
    bool? isTranscribing,
    double? transcribeProgress,
    double? cutoutCacheMb,
    ExportProgress? exportProgress,
    Set<String>? busyActions,
    AutoMontageProgressState? autoMontageProgress,
    AutoMontageRequest? lastAutoMontageRequest,
    StoragePreferences? storagePreferences,
    SaveNotice? saveNotice,
    bool clearSaveNotice = false,
    int? previewTextureId,
    String? lastCommand,
    String? lastError,
    bool clearError = false,
  }) {
    return EngineSnapshot(
      activeProjectId: activeProjectId ?? this.activeProjectId,
      activeProjectName: activeProjectName ?? this.activeProjectName,
      projects: projects ?? this.projects,
      templates: templates ?? this.templates,
      recoveryInfo: clearRecovery ? null : (recoveryInfo ?? this.recoveryInfo),
      aspectRatio: aspectRatio ?? this.aspectRatio,
      customWidth: customWidth ?? this.customWidth,
      customHeight: customHeight ?? this.customHeight,
      fps: fps ?? this.fps,
      canvasBackground: canvasBackground ?? this.canvasBackground,
      clips: clips ?? this.clips,
      selectedClipId: clearSelection ? null : (selectedClipId ?? this.selectedClipId),
      playheadUs: playheadUs ?? this.playheadUs,
      isPlaying: isPlaying ?? this.isPlaying,
      canUndo: canUndo ?? this.canUndo,
      canRedo: canRedo ?? this.canRedo,
      beatSnapEnabled: beatSnapEnabled ?? this.beatSnapEnabled,
      isRecordingVoiceover: isRecordingVoiceover ?? this.isRecordingVoiceover,
      voiceoverCountdown: voiceoverCountdown ?? this.voiceoverCountdown,
      histogram: histogram ?? this.histogram,
      models: models ?? this.models,
      fonts: fonts ?? this.fonts,
      assetPacks: assetPacks ?? this.assetPacks,
      subtitles: subtitles ?? this.subtitles,
      whisperModel: whisperModel ?? this.whisperModel,
      whisperLanguage: whisperLanguage ?? this.whisperLanguage,
      isTranscribing: isTranscribing ?? this.isTranscribing,
      transcribeProgress: transcribeProgress ?? this.transcribeProgress,
      cutoutCacheMb: cutoutCacheMb ?? this.cutoutCacheMb,
      exportProgress: exportProgress ?? this.exportProgress,
      busyActions: busyActions ?? this.busyActions,
      autoMontageProgress: autoMontageProgress ?? this.autoMontageProgress,
      lastAutoMontageRequest: lastAutoMontageRequest ?? this.lastAutoMontageRequest,
      storagePreferences: storagePreferences ?? this.storagePreferences,
      saveNotice: clearSaveNotice ? null : (saveNotice ?? this.saveNotice),
      previewTextureId: previewTextureId ?? this.previewTextureId,
      lastCommand: lastCommand ?? this.lastCommand,
      lastError: clearError ? null : (lastError ?? this.lastError),
    );
  }
}
