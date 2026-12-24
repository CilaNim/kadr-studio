import 'models.dart';

enum AppLocale { ru, en }

/// Concise, plain Russian and English UI strings styled for a mobile editor.
class AppStrings {
  const AppStrings(this.locale);

  final AppLocale locale;
  bool get isRu => locale == AppLocale.ru;

  String t(String ru, String en) => isRu ? ru : en;

  // App & Projects
  String get appTitle => 'Kadr';
  String get projects => t('Проекты', 'Projects');
  String get templates => t('Шаблоны', 'Templates');
  String get newProject => t('Новый проект', 'New project');
  String get noProjects => t('Пока нет проектов', 'No projects yet');
  String get createFirst => t('Создайте проект и добавьте клипы', 'Create a project and add clips');
  String get open => t('Открыть', 'Open');
  String get duplicate => t('Дублировать', 'Duplicate');
  String get delete => t('Удалить', 'Delete');
  String get restore => t('Восстановить', 'Restore');
  String get dismiss => t('Скрыть', 'Dismiss');
  String get recoveryTitle => t('Найдена резервная копия', 'Autosave found');
  String get slotsLabel => t('слотов', 'slots');
  String get useTemplate => t('Использовать', 'Use template');
  String get rename => t('Переименовать', 'Rename');
  String get cancel => t('Отмена', 'Cancel');
  String get confirm => t('Готово', 'Done');
  String get apply => t('Применить', 'Apply');
  String get applyToAll => t('Ко всем', 'Apply to all');
  String get reset => t('Сброс', 'Reset');
  String get resetAll => t('Сбросить всё', 'Reset all');

  // Top bar & Canvas
  String get export => t('Экспорт', 'Export');
  String get undo => t('Назад', 'Undo');
  String get redo => t('Вперёд', 'Redo');
  String get ratio => t('Формат', 'Ratio');
  String get customSize => t('Свой размер', 'Custom size');
  String get width => t('Ширина', 'Width');
  String get height => t('Высота', 'Height');
  String get background => t('Фон', 'Background');
  String get bgColor => t('Цвет', 'Color');
  String get bgGradient => t('Градиент', 'Gradient');
  String get bgBlur => t('Размытие', 'Blur');
  String get beforeAfter => t('До / После', 'Before / After');
  String get holdToCompare => t('Удерживайте: оригинал', 'Hold: original');

  // Timeline & Toolbar
  String get reorderMode => t('Перестановка: перетащите клип', 'Reorder: drag clips');
  String get addMedia => t('Клип', 'Clip');
  String get addAudio => t('Музыка', 'Music');
  String get addText => t('Текст', 'Text');
  String get addOverlay => t('Слой', 'Overlay');
  String get addSticker => t('Стикер', 'Sticker');
  String get split => t('Разрезать', 'Split');
  String get speed => t('Скорость', 'Speed');
  String get color => t('Цвет', 'Color');
  String get filters => t('Фильтры', 'Filters');
  String get adjust => t('Правка', 'Adjust');
  String get curves => t('Кривые', 'Curves');
  String get hsl => 'HSL';
  String get volume => t('Звук', 'Volume');
  String get extractAudio => t('Извлечь звук', 'Extract audio');
  String get replace => t('Заменить', 'Replace');
  String get freeze => t('Стоп-кадр', 'Freeze');
  String get reverse => t('Реверс', 'Reverse');
  String get mask => t('Маска', 'Mask');
  String get chromaKey => t('Хромакей', 'Chroma key');
  String get blend => t('Наложение', 'Blend');
  String get transition => t('Переход', 'Transition');
  String get fx => t('Эффекты', 'FX');
  String get aiTools => t('ИИ', 'AI');
  String get keyframeAdd => t('+◆ Ключ', '+◆ Keyframe');
  String get keyframeRemove => t('-◆ Ключ', '-◆ Keyframe');
  String get mirror => t('Зеркало', 'Mirror');
  String get flip => t('Отразить', 'Flip');
  String get voiceover => t('Озвучка', 'Voiceover');

  // Speed panel
  String get regular => t('Обычная', 'Regular');
  String get curve => t('Кривая', 'Curve');
  String get keepPitch => t('Сохранять тон', 'Keep pitch');
  String get curveHint => t('Тап: добавить · Перетянуть · Двойной тап: удалить', 'Tap to add · Drag · Double-tap to remove');
  String speedPresetLabel(SpeedPreset p) => switch (p) {
        SpeedPreset.montage => t('Монтаж', 'Montage'),
        SpeedPreset.hero => t('Герой', 'Hero'),
        SpeedPreset.bullet => t('Пуля', 'Bullet'),
        SpeedPreset.jumpCut => t('Джамп-кат', 'Jump cut'),
        SpeedPreset.flashIn => t('Разгон', 'Flash in'),
        SpeedPreset.flashOut => t('Тормоз', 'Flash out'),
      };

  // Color panel
  String get importCube => t('Импорт .cube', 'Import .cube');
  String get intensity => t('Сила', 'Intensity');
  String get curvesHint => t('Тап: точка · За край или двойной тап: удалить', 'Tap to add · Drag out or double-tap to remove');
  String adjustLabel(String key) => switch (key) {
        'exposure' => t('Экспозиция', 'Exposure'),
        'contrast' => t('Контраст', 'Contrast'),
        'brightness' => t('Яркость', 'Brightness'),
        'saturation' => t('Насыщенность', 'Saturation'),
        'vibrance' => t('Сочность', 'Vibrance'),
        'temperature' => t('Температура', 'Temperature'),
        'tint' => t('Оттенок', 'Tint'),
        'highlights' => t('Света', 'Highlights'),
        'shadows' => t('Тени', 'Shadows'),
        'fade' => t('Выцветание', 'Fade'),
        'sharpen' => t('Резкость', 'Sharpen'),
        'vignette' => t('Виньетка', 'Vignette'),
        'grain' => t('Зерно', 'Grain'),
        _ => key,
      };
  String curveChannelLabel(CurveChannel c) => switch (c) {
        CurveChannel.master => t('Общая', 'Master'),
        CurveChannel.red => 'R',
        CurveChannel.green => 'G',
        CurveChannel.blue => 'B',
      };
  String hslChannelLabel(HslChannel ch) => switch (ch) {
        HslChannel.red => t('Красн.', 'Red'),
        HslChannel.orange => t('Оранж.', 'Orange'),
        HslChannel.yellow => t('Жёлт.', 'Yellow'),
        HslChannel.green => t('Зел.', 'Green'),
        HslChannel.aqua => t('Бирюз.', 'Aqua'),
        HslChannel.blue => t('Син.', 'Blue'),
        HslChannel.purple => t('Фиол.', 'Purple'),
        HslChannel.magenta => t('Пурп.', 'Magenta'),
      };
  String get hue => t('Тон', 'Hue');
  String get sat => t('Насыщ.', 'Sat');
  String get lum => t('Ярк.', 'Lum');

  // Audio panel
  String get fadeIn => t('Плавный вход', 'Fade in');
  String get fadeOut => t('Плавный выход', 'Fade out');
  String get beats => t('Биты', 'Beats');
  String get manualBeat => t('+ Бит', '+ Beat');
  String get autoBeats => t('Авто-биты', 'Auto beats');
  String get beatSnap => t('Привязка к битам', 'Snap to beats');
  String get denoise => t('Шумоподавление', 'Denoise');
  String get voiceChanger => t('Голос', 'Voice');
  String get startRecord => t('Запись', 'Record');
  String get stopRecord => t('Стоп', 'Stop');
  String get softLimiterNote => t('Лимитер активен (>100%)', 'Soft limiter active (>100%)');
  String beatDensityLabel(BeatDensity d) => switch (d) {
        BeatDensity.low => t('Редко', 'Low'),
        BeatDensity.medium => t('Средне', 'Medium'),
        BeatDensity.high => t('Часто', 'High'),
      };
  String voicePresetLabel(VoiceChangerPreset p) => switch (p) {
        VoiceChangerPreset.none => t('Обычный', 'Normal'),
        VoiceChangerPreset.chipmunk => t('Бурундук', 'Chipmunk'),
        VoiceChangerPreset.deep => t('Глубокий', 'Deep'),
        VoiceChangerPreset.robot => t('Робот', 'Robot'),
        VoiceChangerPreset.echo => t('Эхо', 'Echo'),
        VoiceChangerPreset.telephone => t('Телефон', 'Telephone'),
      };

  // Overlay, Mask, Cutout, Whisper, Content Store
  String get invert => t('Инверсия', 'Invert');
  String get feather => t('Растушёвка', 'Feather');
  String get edgeExpand => t('Контур', 'Expand');
  String get maskGestureHint => t('Камера заблокирована: двигайте маску и маркер растушёвки на превью', 'Transform locked: drag mask and feather handle on preview');
  String get maskModeBadge => t('Режим маски', 'Mask edit');
  String get eyedropper => t('Пипетка', 'Eyedropper');
  String get spill => t('Убрать зелень', 'Spill');
  String get smooth => t('Сглаживание', 'Smooth');
  String get fontImport => t('Импорт шрифтов', 'Batch import');
  String get openLibrary => t('Шрифты и контент', 'Fonts & library');
  String get stroke => t('Обводка', 'Stroke');
  String get shadow => t('Тень', 'Shadow');
  String get pillBg => t('Подложка', 'Background');
  String get letterSpacing => t('Межбукв.', 'Spacing');
  String get lineHeight => t('Межстроч.', 'Line height');
  String get gradient => t('Градиент', 'Gradient');
  String get animIn => t('Вход', 'In');
  String get animOut => t('Выход', 'Out');
  String get animLoop => t('Цикл', 'Loop');
  String get autoCutout => t('Удалить фон (ИИ)', 'Auto cutout (AI)');
  String get clearCache => t('Очистить кэш', 'Clear cache');
  String get cacheLabel => t('Кэш масок', 'Mask cache');
  String get autoSubtitles => t('Автосубтитры', 'Auto subtitles');
  String get transcribe => t('Распознать', 'Transcribe');
  String get importSrt => t('Импорт .srt', 'Import .srt');
  String get exportSrt => t('Экспорт .srt', 'Export .srt');
  String get modelManager => t('Модели ИИ', 'AI models');
  String get download => t('Скачать', 'Download');
  String get pause => t('Пауза', 'Pause');
  String get resume => t('Продолжить', 'Resume');
  String get deleteModel => t('Удалить модель', 'Delete model');
  String get verify => t('Проверить', 'Verify');
  String get importOffline => t('Импорт файла', 'Import file');
  String get installed => t('Установлена', 'Installed');
  String get notInstalled => t('Не скачана', 'Not installed');
  String get diskUsage => t('Занято на диске', 'Disk usage');
  String get fontsTab => t('Шрифты', 'Fonts');
  String get titlesTab => t('Титры', 'Titles');
  String get stickersTab => t('Стикеры', 'Stickers');
  String get sfxTab => t('SFX', 'SFX');
  String get storeTab => t('Каталог', 'Store');
  String get samplePreview => 'Аа Бб — Aa Bb 123';

  String fontCategoryLabel(FontCategory c) => switch (c) {
        FontCategory.basic => t('Базовые', 'Basic'),
        FontCategory.boldHeadline => t('Жирные', 'Bold'),
        FontCategory.cyrillicDisplay => t('Кириллица', 'Display'),
        FontCategory.handwritten => t('Рукописные', 'Script'),
        FontCategory.monospace => t('Моно', 'Mono'),
      };

  String whisperSizeLabel(WhisperModelSize s) => switch (s) {
        WhisperModelSize.tiny => 'Tiny (~75 MB)',
        WhisperModelSize.base => 'Base (~142 MB)',
        WhisperModelSize.small => 'Small (~466 MB)',
      };

  String whisperLangLabel(WhisperLanguage l) => switch (l) {
        WhisperLanguage.auto => t('Авто', 'Auto'),
        WhisperLanguage.ru => 'RU',
        WhisperLanguage.en => 'EN',
      };

  String maskLabel(MaskShape m) => switch (m) {
        MaskShape.none => t('Нет', 'None'),
        MaskShape.linear => t('Линия', 'Linear'),
        MaskShape.mirror => t('Зеркало', 'Mirror'),
        MaskShape.radial => t('Круг', 'Radial'),
        MaskShape.rect => t('Прямоуг.', 'Rect'),
        MaskShape.heart => t('Сердце', 'Heart'),
        MaskShape.star => t('Звезда', 'Star'),
      };

  String blendLabel(BlendModeKind b) => switch (b) {
        BlendModeKind.normal => t('Обычный', 'Normal'),
        BlendModeKind.darken => t('Затемнение', 'Darken'),
        BlendModeKind.multiply => t('Умножение', 'Multiply'),
        BlendModeKind.colorBurn => t('Затемн. основы', 'Color Burn'),
        BlendModeKind.lighten => t('Осветление', 'Lighten'),
        BlendModeKind.screen => t('Экран', 'Screen'),
        BlendModeKind.overlay => t('Перекрытие', 'Overlay'),
        BlendModeKind.softLight => t('Мягкий свет', 'Soft Light'),
        BlendModeKind.hardLight => t('Жёсткий свет', 'Hard Light'),
        BlendModeKind.difference => t('Разница', 'Difference'),
        BlendModeKind.exclusion => t('Исключение', 'Exclusion'),
      };

  String transitionLabel(TransitionKind tr) => switch (tr) {
        TransitionKind.none => t('Нет', 'None'),
        TransitionKind.dissolve => t('Наплыв', 'Dissolve'),
        TransitionKind.blackFade => t('Чёрный', 'Black fade'),
        TransitionKind.whiteFade => t('Белый', 'White fade'),
        TransitionKind.zoomIn => t('Зум +', 'Zoom in'),
        TransitionKind.zoomOut => t('Зум −', 'Zoom out'),
        TransitionKind.slide => t('Сдвиг', 'Slide'),
        TransitionKind.wipe => t('Шторка', 'Wipe'),
        TransitionKind.blur => t('Размытие', 'Blur'),
        TransitionKind.glitch => t('Глитч', 'Glitch'),
        TransitionKind.shake => t('Тряска', 'Shake'),
        TransitionKind.spin => t('Вращение', 'Spin'),
        TransitionKind.radialWipe => t('Круг. шторка', 'Radial wipe'),
        TransitionKind.crossZoom => t('Кросс-зум', 'Cross zoom'),
      };

  String fxLabel(FxKind f) => switch (f) {
        FxKind.none => t('Нет', 'None'),
        FxKind.glitch => t('Глитч', 'Glitch'),
        FxKind.chromaticAberration => t('Аберрация', 'RGB split'),
        FxKind.vhs => 'VHS',
        FxKind.filmGrain => t('Плёнка', 'Film grain'),
        FxKind.flash => t('Вспышка', 'Flash'),
        FxKind.blur => t('Блюр', 'Blur'),
        FxKind.zoomPulse => t('Пульс', 'Zoom pulse'),
        FxKind.shake => t('Тряска', 'Shake'),
        FxKind.halation => t('Ореол', 'Halation'),
        FxKind.prismSplit => t('Призма', 'Prism'),
        FxKind.vignettePulse => t('Пульс виньет.', 'Vignette pulse'),
        FxKind.retroScanlines => t('Сканлайны', 'Scanlines'),
      };

  String textAnimLabel(TextAnimationKind a) => switch (a) {
        TextAnimationKind.none => t('Нет', 'None'),
        TextAnimationKind.fade => t('Проявление', 'Fade'),
        TextAnimationKind.slide => t('Выезд', 'Slide'),
        TextAnimationKind.pop => t('Поп', 'Pop'),
        TextAnimationKind.typewriter => t('Печать', 'Typewriter'),
        TextAnimationKind.bounce => t('Отскок', 'Bounce'),
        TextAnimationKind.pulse => t('Пульс', 'Pulse'),
      };

  // Export sheet
  String get exportTitle => t('Экспорт видео', 'Export video');
  String get resolution => t('Разрешение', 'Resolution');
  String get fpsLabel => t('Кадры в секунду', 'Frame rate');
  String get codec => t('Кодек', 'Codec');
  String get bitrate => t('Битрейт', 'Bitrate');
  String get estSize => t('Примерный размер', 'Estimated size');
  String get noWatermark => t('Без водяного знака', 'No watermark');
  String get startExport => t('Сохранить видео', 'Export video');
  String get exportDone => t('Видео сохранено', 'Export complete');
  String get exportCancelled => t('Экспорт отменён', 'Export cancelled');
  String get eta => t('Осталось', 'ETA');

  // Auto-Montage
  String get autoMontage => t('ИИ-автомонтаж', 'Auto-montage');
  String get autoMontageSub => t('Подберём кадры, ритм, переходы и цвет', 'Smart cuts, beat sync, transitions, and color');
  String get buildCut => t('Собрать ролик', 'Build cut');
  String get rerollCut => t('Другой вариант (Re-roll)', 'Try another cut (Re-roll)');
  String get openOnTimeline => t('Открыть на таймлайне', 'Open on timeline');
  String get pickMediaFiles => t('Выбрать клипы', 'Pick clips');
  String get pickMusicFile => t('Выбрать музыку', 'Pick music');
  String get usingProjectMedia => t('Клипы текущего проекта', 'Using project clips');
  String get usingProjectMusic => t('Музыка текущего проекта', 'Using project music');
  String get targetDuration => t('Длительность', 'Length');
  String get durationAuto => t('Авто', 'Auto');
  String get cutPace => t('Темп нарезки', 'Cut pace');
  String get transitionFreq => t('Частота переходов', 'Transitions');
  String get autoColor => t('Автоцвет', 'Auto color');
  String get autoSpeedRamp => t('Рампы скорости', 'Speed ramps');
  String get trimSilence => t('Вырезать паузы', 'Trim silence');
  String get addAutoSubtitles => t('Субтитры (Whisper)', 'Subtitles (Whisper)');
  String get autoMontageReady => t('Ролик собран', 'Cut ready');
  String get autoMontageCancelled => t('Сборка отменена', 'Cancelled');
  String autoMontageStageLabel(AutoMontageStage s) => switch (s) {
        AutoMontageStage.idle => '',
        AutoMontageStage.analyzingVideo => t('Анализ кадров...', 'Scanning footage...'),
        AutoMontageStage.analyzingAudio => t('Поиск битов и пауз...', 'Detecting beats & pauses...'),
        AutoMontageStage.scoring => t('Отбор лучших моментов...', 'Scoring best shots...'),
        AutoMontageStage.assembling => t('Сборка таймлайна...', 'Assembling timeline...'),
        AutoMontageStage.complete => t('Готово', 'Done'),
        AutoMontageStage.cancelled => t('Отменено', 'Cancelled'),
      };

  // Storage & "Where to Save?"
  String get whereToSaveProject => t('Куда сохранить проект?', 'Where to save project?');
  String get whereToSaveExport => t('Куда сохранить видео?', 'Where to save video?');
  String get appInternalStorage => t('Память приложения', 'App storage');
  String get appInternalSub => t('Быстро, надёжно и работает офлайн', 'Fast, reliable, works offline');
  String get pickDeviceFolder => t('Выбрать папку на устройстве', 'Choose device folder');
  String get pickDeviceFolderSub => t('Копия проекта в выбранной папке (Файлы / SAF)', 'Save a copy to Files / device folder');
  String get rememberChoice => t('Запомнить этот выбор', 'Remember this choice');
  String get storageSettings => t('Хранилище', 'Storage');
  String get saveToGallery => t('В Галерею / Фото', 'Gallery / Photos');
  String get saveToFiles => t('Выбрать папку (Файлы)', 'Choose folder (Files)');
  String get saveProject => t('Сохранить', 'Save');
  String get saveAs => t('Сохранить как...', 'Save as...');
  String get changeFolder => t('Выбрать другую папку', 'Choose another folder');
  String get missingFileTitle => t('Файл не найден', 'File missing');
  String get missingFileSub => t('Исходник перемещён или удалён', 'Source media was moved or removed');
  String get defaultProjectDest => t('Сохранение проектов', 'Project save location');
  String get defaultExportDest => t('Сохранение экспорта', 'Export destination');
  String get noFolderSelected => t('Папка не выбрана', 'No folder selected');
  String get clearFolder => t('Сбросить папку', 'Clear folder');
  String get savedToGallery => t('Сохранено в Галерею / Фото', 'Saved to Gallery / Photos');
  String get savedToFiles => t('Сохранено в Файлы', 'Saved to Files');
}
