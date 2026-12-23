import 'package:file_picker/file_picker.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/bridge.dart';
import '../../core/models.dart';
import '../../core/theme.dart';

/// Unified Content Library & Font Picker sheet:
/// - 5 VN font categories + 7 open-source Cyrillic/Latin fonts + live preview + batch `.ttf/.otf/.zip` import
/// - 15 parametric animated Title Templates
/// - 12 SVG Stickers
/// - 8 procedural SFX preview/insert
/// - Asset Store (`assets_manifest.json`) packs
class FontPickerSheet extends ConsumerStatefulWidget {
  const FontPickerSheet({super.key, this.initialTab = 0});
  final int initialTab;

  @override
  ConsumerState<FontPickerSheet> createState() => _FontPickerSheetState();
}

class _FontPickerSheetState extends ConsumerState<FontPickerSheet> {
  late int _sectionTab;
  FontCategory _fontCategory = FontCategory.basic;

  @override
  void initState() {
    super.initState();
    _sectionTab = widget.initialTab;
  }

  Future<void> _batchImportFonts() async {
    final res = await FilePicker.platform.pickFiles(
      allowMultiple: true,
      type: FileType.custom,
      allowedExtensions: ['ttf', 'otf', 'zip'],
    );
    if (res == null || res.files.isEmpty) return;
    final paths = res.files.map((f) => f.path ?? f.name).toList();
    await ref.read(engineBridgeProvider).importFontsBatch(paths);
  }

  @override
  Widget build(BuildContext context) {
    final snap = ref.watch(currentSnapshotProvider);
    final strings = ref.watch(stringsProvider);
    final bridge = ref.read(engineBridgeProvider);
    final clip = snap.selectedClip;

    return SafeArea(
      child: SizedBox(
        height: 460,
        child: Padding(
          padding: const EdgeInsets.fromLTRB(14, 12, 14, 14),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Center(
                child: Container(
                  width: 36,
                  height: 4,
                  margin: const EdgeInsets.only(bottom: 10),
                  decoration: BoxDecoration(
                    color: KadrColors.border,
                    borderRadius: BorderRadius.circular(2),
                  ),
                ),
              ),
              SizedBox(
                height: 36,
                child: ListView(
                  scrollDirection: Axis.horizontal,
                  children: [
                    _SectionChip(strings.fontsTab, _sectionTab == 0, () => setState(() => _sectionTab = 0)),
                    _SectionChip(strings.titlesTab, _sectionTab == 1, () => setState(() => _sectionTab = 1)),
                    _SectionChip(strings.stickersTab, _sectionTab == 2, () => setState(() => _sectionTab = 2)),
                    _SectionChip(strings.sfxTab, _sectionTab == 3, () => setState(() => _sectionTab = 3)),
                    _SectionChip(strings.storeTab, _sectionTab == 4, () => setState(() => _sectionTab = 4)),
                  ],
                ),
              ),
              const SizedBox(height: 10),
              Expanded(
                child: switch (_sectionTab) {
                  0 => _buildFontsSection(snap, clip, strings, bridge),
                  1 => _buildTitlesSection(strings, bridge),
                  2 => _buildStickersSection(strings, bridge),
                  3 => _buildSfxSection(strings, bridge),
                  _ => _buildStoreSection(snap, strings, bridge),
                },
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildFontsSection(
    EngineSnapshot snap,
    TimelineClip? clip,
    dynamic strings,
    KadrEngineBridge bridge,
  ) {
    final filtered = snap.fonts
        .where((f) => f.isUserImported || f.category == _fontCategory)
        .toList();

    return Column(
      children: [
        Row(
          children: [
            Expanded(
              child: SizedBox(
                height: 32,
                child: ListView.separated(
                  scrollDirection: Axis.horizontal,
                  itemCount: FontCategory.values.length,
                  separatorBuilder: (_, __) => const SizedBox(width: 6),
                  itemBuilder: (context, index) {
                    final cat = FontCategory.values[index];
                    final active = cat == _fontCategory;
                    return ChoiceChip(
                      label: Text(strings.fontCategoryLabel(cat) as String, style: const TextStyle(fontSize: 10.5)),
                      selected: active,
                      selectedColor: KadrColors.accentYellow,
                      labelStyle: TextStyle(color: active ? KadrColors.canvas : KadrColors.textPrimary),
                      onSelected: (_) => setState(() => _fontCategory = cat),
                    );
                  },
                ),
              ),
            ),
            const SizedBox(width: 8),
            OutlinedButton.icon(
              style: OutlinedButton.styleFrom(
                foregroundColor: KadrColors.accentCyan,
                side: const BorderSide(color: KadrColors.accentCyan),
                padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
              ),
              onPressed: _batchImportFonts,
              icon: const Icon(Icons.folder_zip_outlined, size: 15),
              label: Text(strings.fontImport as String, style: const TextStyle(fontSize: 10.5)),
            ),
          ],
        ),
        const SizedBox(height: 10),
        Expanded(
          child: ListView.separated(
            itemCount: filtered.length,
            separatorBuilder: (_, __) => const SizedBox(height: 8),
            itemBuilder: (context, index) {
              final font = filtered[index];
              return InkWell(
                onTap: () {
                  if (clip != null) {
                    bridge.setTextStyle(
                      clip.id,
                      clip.textStyle.copyWith(fontName: font.family, fontPath: font.relativePath),
                    );
                  }
                  Navigator.of(context).pop();
                },
                borderRadius: BorderRadius.circular(8),
                child: Container(
                  padding: const EdgeInsets.all(12),
                  decoration: BoxDecoration(
                    color: KadrColors.card,
                    borderRadius: BorderRadius.circular(8),
                    border: Border.all(color: KadrColors.divider),
                  ),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Row(
                        children: [
                          Text(font.family, style: const TextStyle(fontWeight: FontWeight.w700, fontSize: 13)),
                          const SizedBox(width: 6),
                          Text(font.style, style: const TextStyle(color: KadrColors.textMuted, fontSize: 10.5)),
                          const Spacer(),
                          Text(font.license, style: const TextStyle(color: KadrColors.accentCyan, fontSize: 10)),
                        ],
                      ),
                      const SizedBox(height: 4),
                      Text(
                        strings.samplePreview as String,
                        style: const TextStyle(fontSize: 16, fontWeight: FontWeight.w600, color: KadrColors.textPrimary),
                      ),
                    ],
                  ),
                ),
              );
            },
          ),
        ),
      ],
    );
  }

  Widget _buildTitlesSection(dynamic strings, KadrEngineBridge bridge) {
    final isRu = strings.isRu as bool;
    return GridView.builder(
      gridDelegate: const SliverGridDelegateWithFixedCrossAxisCount(
        crossAxisCount: 3,
        mainAxisSpacing: 8,
        crossAxisSpacing: 8,
        childAspectRatio: 1.05,
      ),
      itemCount: kStarterTitleTemplates.length,
      itemBuilder: (context, index) {
        final tmpl = kStarterTitleTemplates[index];
        return InkWell(
          onTap: () async {
            await bridge.applyTitleTemplate(tmpl, isRu: isRu);
            if (context.mounted) Navigator.of(context).pop();
          },
          borderRadius: BorderRadius.circular(8),
          child: Container(
            padding: const EdgeInsets.all(8),
            decoration: BoxDecoration(
              color: KadrColors.card,
              borderRadius: BorderRadius.circular(8),
              border: Border.all(color: KadrColors.divider),
            ),
            child: Column(
              mainAxisAlignment: MainAxisAlignment.center,
              children: [
                Text(
                  isRu ? tmpl.defaultTextRu : tmpl.defaultTextEn,
                  maxLines: 2,
                  textAlign: TextAlign.center,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    color: tmpl.bgPill && tmpl.colorHex == 0xFF0D0D0E
                        ? KadrColors.accentYellow
                        : Color(tmpl.colorHex),
                    fontSize: 12,
                    fontWeight: FontWeight.w700,
                  ),
                ),
                const SizedBox(height: 6),
                Text(
                  isRu ? tmpl.nameRu : tmpl.nameEn,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: const TextStyle(color: KadrColors.textSecondary, fontSize: 9.5),
                ),
              ],
            ),
          ),
        );
      },
    );
  }

  Widget _buildStickersSection(dynamic strings, KadrEngineBridge bridge) {
    final isRu = strings.isRu as bool;
    return GridView.builder(
      gridDelegate: const SliverGridDelegateWithFixedCrossAxisCount(
        crossAxisCount: 4,
        mainAxisSpacing: 8,
        crossAxisSpacing: 8,
        childAspectRatio: 0.92,
      ),
      itemCount: kStarterStickers.length,
      itemBuilder: (context, index) {
        final st = kStarterStickers[index];
        return InkWell(
          onTap: () async {
            await bridge.addSticker(st, isRu: isRu);
            if (context.mounted) Navigator.of(context).pop();
          },
          borderRadius: BorderRadius.circular(8),
          child: Container(
            padding: const EdgeInsets.all(6),
            decoration: BoxDecoration(
              color: KadrColors.card,
              borderRadius: BorderRadius.circular(8),
              border: Border.all(color: KadrColors.divider),
            ),
            child: Column(
              mainAxisAlignment: MainAxisAlignment.center,
              children: [
                const Icon(Icons.auto_awesome_outlined, color: KadrColors.accentYellow, size: 24),
                const SizedBox(height: 4),
                Text(
                  isRu ? st.nameRu : st.nameEn,
                  maxLines: 2,
                  textAlign: TextAlign.center,
                  overflow: TextOverflow.ellipsis,
                  style: const TextStyle(fontSize: 9.5, color: KadrColors.textPrimary),
                ),
              ],
            ),
          ),
        );
      },
    );
  }

  Widget _buildSfxSection(dynamic strings, KadrEngineBridge bridge) {
    final isRu = strings.isRu as bool;
    return ListView.separated(
      itemCount: kStarterSfx.length,
      separatorBuilder: (_, __) => const SizedBox(height: 6),
      itemBuilder: (context, index) {
        final sfx = kStarterSfx[index];
        return Container(
          padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
          decoration: BoxDecoration(
            color: KadrColors.card,
            borderRadius: BorderRadius.circular(8),
          ),
          child: Row(
            children: [
              IconButton(
                padding: EdgeInsets.zero,
                constraints: const BoxConstraints(),
                icon: const Icon(Icons.play_arrow_rounded, color: KadrColors.accentCyan),
                onPressed: () => bridge.previewSfx(sfx.id),
              ),
              const SizedBox(width: 10),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(isRu ? sfx.nameRu : sfx.nameEn, style: const TextStyle(fontSize: 13, fontWeight: FontWeight.w600)),
                    Text('${sfx.category} · ${sfx.durationMs} ms', style: const TextStyle(color: KadrColors.textSecondary, fontSize: 10.5)),
                  ],
                ),
              ),
              FilledButton(
                style: FilledButton.styleFrom(
                  backgroundColor: KadrColors.accentYellow,
                  foregroundColor: KadrColors.canvas,
                  padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 4),
                  minimumSize: const Size(0, 30),
                ),
                onPressed: () async {
                  await bridge.insertSfx(sfx, isRu: isRu);
                  if (context.mounted) Navigator.of(context).pop();
                },
                child: Text(strings.apply as String, style: const TextStyle(fontSize: 11, fontWeight: FontWeight.w700)),
              ),
            ],
          ),
        );
      },
    );
  }

  Widget _buildStoreSection(EngineSnapshot snap, dynamic strings, KadrEngineBridge bridge) {
    final isRu = strings.isRu as bool;
    return ListView.separated(
      itemCount: snap.assetPacks.length,
      separatorBuilder: (_, __) => const SizedBox(height: 8),
      itemBuilder: (context, index) {
        final pack = snap.assetPacks[index];
        return Container(
          padding: const EdgeInsets.all(12),
          decoration: BoxDecoration(
            color: KadrColors.card,
            borderRadius: BorderRadius.circular(8),
          ),
          child: Row(
            children: [
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(isRu ? pack.nameRu : pack.nameEn, style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 13)),
                    Text(
                      'v${pack.version} · ${pack.sizeMb.toStringAsFixed(1)} MB · ${pack.license}',
                      style: const TextStyle(color: KadrColors.textSecondary, fontSize: 10.5),
                    ),
                  ],
                ),
              ),
              if (pack.installed)
                Text(strings.installed as String, style: const TextStyle(color: KadrColors.success, fontSize: 11, fontWeight: FontWeight.w600))
              else
                FilledButton(
                  style: FilledButton.styleFrom(
                    backgroundColor: KadrColors.accentCyan,
                    foregroundColor: KadrColors.canvas,
                    minimumSize: const Size(0, 30),
                  ),
                  onPressed: () => bridge.downloadAssetPack(pack.id),
                  child: Text(strings.download as String, style: const TextStyle(fontSize: 11, fontWeight: FontWeight.w700)),
                ),
            ],
          ),
        );
      },
    );
  }
}

class _SectionChip extends StatelessWidget {
  const _SectionChip(this.label, this.active, this.onTap);
  final String label;
  final bool active;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return GestureDetector(
      onTap: onTap,
      child: Container(
        margin: const EdgeInsets.only(right: 6),
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
        alignment: Alignment.center,
        decoration: BoxDecoration(
          color: active ? KadrColors.cardElevated : KadrColors.card,
          borderRadius: BorderRadius.circular(KadrSpacing.radiusPill),
          border: Border.all(color: active ? KadrColors.accentYellow : Colors.transparent),
        ),
        child: Text(
          label,
          style: TextStyle(
            color: active ? KadrColors.textPrimary : KadrColors.textSecondary,
            fontSize: 12,
            fontWeight: FontWeight.w600,
          ),
        ),
      ),
    );
  }
}
