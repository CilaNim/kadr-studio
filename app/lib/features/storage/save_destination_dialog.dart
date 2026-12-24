import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/bridge.dart';
import '../../core/models.dart';
import '../../core/theme.dart';

/// Result returned from [showProjectSaveDestinationDialog].
class SaveDestinationChoice {
  const SaveDestinationChoice({
    required this.mode,
    required this.remember,
  });

  final SaveDestinationKind mode;
  final bool remember;
}

/// Modal dialog asking "Куда сохранить проект?" (App storage vs External folder)
/// with an optional "Запомнить этот выбор" checkbox.
Future<SaveDestinationChoice?> showProjectSaveDestinationDialog(
  BuildContext context,
) {
  return showDialog<SaveDestinationChoice>(
    context: context,
    builder: (_) => const _ProjectSaveDestinationDialog(),
  );
}

class _ProjectSaveDestinationDialog extends ConsumerStatefulWidget {
  const _ProjectSaveDestinationDialog();

  @override
  ConsumerState<_ProjectSaveDestinationDialog> createState() =>
      _ProjectSaveDestinationDialogState();
}

class _ProjectSaveDestinationDialogState
    extends ConsumerState<_ProjectSaveDestinationDialog> {
  SaveDestinationKind _selected = SaveDestinationKind.appInternal;
  bool _remember = false;

  @override
  Widget build(BuildContext context) {
    final strings = ref.watch(stringsProvider);

    return AlertDialog(
      backgroundColor: KadrColors.surface,
      title: Text(strings.whereToSaveProject, style: const TextStyle(fontSize: 17, fontWeight: FontWeight.w700)),
      content: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            _DestinationOptionCard(
              icon: Icons.phone_android_rounded,
              title: strings.appInternalStorage,
              subtitle: strings.appInternalSub,
              selected: _selected == SaveDestinationKind.appInternal,
              onTap: () => setState(() => _selected = SaveDestinationKind.appInternal),
            ),
            const SizedBox(height: 8),
            _DestinationOptionCard(
              icon: Icons.folder_open_rounded,
              title: strings.pickDeviceFolder,
              subtitle: strings.pickDeviceFolderSub,
              selected: _selected == SaveDestinationKind.externalFolder,
              onTap: () => setState(() => _selected = SaveDestinationKind.externalFolder),
            ),
            const SizedBox(height: 8),
            CheckboxListTile(
              contentPadding: EdgeInsets.zero,
              dense: true,
              controlAffinity: ListTileControlAffinity.leading,
              activeColor: KadrColors.accentYellow,
              checkColor: KadrColors.canvas,
              value: _remember,
              onChanged: (v) => setState(() => _remember = v ?? false),
              title: Text(strings.rememberChoice, style: const TextStyle(fontSize: 12.5)),
            ),
          ],
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: Text(strings.cancel, style: const TextStyle(color: KadrColors.textSecondary)),
        ),
        FilledButton(
          style: FilledButton.styleFrom(
            backgroundColor: KadrColors.accentYellow,
            foregroundColor: KadrColors.canvas,
          ),
          onPressed: () => Navigator.of(context).pop(
            SaveDestinationChoice(mode: _selected, remember: _remember),
          ),
          child: Text(strings.confirm, style: const TextStyle(fontWeight: FontWeight.w700)),
        ),
      ],
    );
  }
}

class _DestinationOptionCard extends StatelessWidget {
  const _DestinationOptionCard({
    required this.icon,
    required this.title,
    required this.subtitle,
    required this.selected,
    required this.onTap,
  });

  final IconData icon;
  final String title;
  final String subtitle;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return InkWell(
      onTap: onTap,
      borderRadius: BorderRadius.circular(KadrSpacing.radiusMd),
      child: Container(
        padding: const EdgeInsets.all(12),
        decoration: BoxDecoration(
          color: selected ? KadrColors.cardElevated : KadrColors.card,
          borderRadius: BorderRadius.circular(KadrSpacing.radiusMd),
          border: Border.all(
            color: selected ? KadrColors.accentYellow : KadrColors.divider,
            width: selected ? 1.8 : 1,
          ),
        ),
        child: Row(
          children: [
            Icon(
              icon,
              color: selected ? KadrColors.accentYellow : KadrColors.textSecondary,
              size: 22,
            ),
            const SizedBox(width: 10),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(title, style: const TextStyle(fontSize: 13, fontWeight: FontWeight.w600)),
                  const SizedBox(height: 2),
                  Text(subtitle, style: const TextStyle(color: KadrColors.textSecondary, fontSize: 11)),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}

/// Bottom sheet for *Настройки -> Хранилище* (Storage Settings).
Future<void> showStorageSettingsSheet(BuildContext context) {
  return showModalBottomSheet<void>(
    context: context,
    isScrollControlled: true,
    builder: (_) => const StorageSettingsSheet(),
  );
}

class StorageSettingsSheet extends ConsumerWidget {
  const StorageSettingsSheet({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final snap = ref.watch(currentSnapshotProvider);
    final strings = ref.watch(stringsProvider);
    final bridge = ref.read(engineBridgeProvider);
    final prefs = snap.storagePreferences;

    return SafeArea(
      child: SingleChildScrollView(
        padding: const EdgeInsets.fromLTRB(16, 12, 16, 20),
        child: Column(
          mainAxisSize: MainAxisSize.min,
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
                const Icon(Icons.storage_rounded, color: KadrColors.accentYellow, size: 20),
                const SizedBox(width: 8),
                Text(strings.storageSettings, style: const TextStyle(fontSize: 18, fontWeight: FontWeight.w700)),
                const Spacer(),
                IconButton(
                  onPressed: () => Navigator.of(context).pop(),
                  icon: const Icon(Icons.check_rounded, color: KadrColors.accentYellow),
                ),
              ],
            ),
            const SizedBox(height: 12),
            Text(strings.defaultProjectDest, style: const TextStyle(color: KadrColors.textSecondary, fontSize: 12, fontWeight: FontWeight.w600)),
            const SizedBox(height: 6),
            _DestinationOptionCard(
              icon: Icons.phone_android_rounded,
              title: strings.appInternalStorage,
              subtitle: strings.appInternalSub,
              selected: prefs.projectMode == SaveDestinationKind.appInternal,
              onTap: () => bridge.setStoragePreferences(
                prefs.copyWith(projectMode: SaveDestinationKind.appInternal),
              ),
            ),
            const SizedBox(height: 8),
            _DestinationOptionCard(
              icon: Icons.folder_open_rounded,
              title: strings.pickDeviceFolder,
              subtitle: prefs.externalFolderName ?? strings.noFolderSelected,
              selected: prefs.projectMode == SaveDestinationKind.externalFolder,
              onTap: () => bridge.saveProjectWithDestination(
                mode: SaveDestinationKind.externalFolder,
                remember: prefs.rememberProjectChoice,
              ),
            ),
            if (prefs.externalFolderUri != null)
              Align(
                alignment: Alignment.centerRight,
                child: TextButton(
                  onPressed: () => bridge.setStoragePreferences(
                    prefs.copyWith(
                      projectMode: SaveDestinationKind.appInternal,
                      clearExternalFolder: true,
                    ),
                  ),
                  child: Text(strings.clearFolder, style: const TextStyle(color: KadrColors.danger, fontSize: 11.5)),
                ),
              ),
            SwitchListTile(
              dense: true,
              contentPadding: EdgeInsets.zero,
              title: Text(strings.rememberChoice, style: const TextStyle(fontSize: 13)),
              value: prefs.rememberProjectChoice,
              onChanged: (v) => bridge.setStoragePreferences(
                prefs.copyWith(rememberProjectChoice: v),
              ),
            ),
            const Divider(color: KadrColors.divider, height: 18),
            Text(strings.defaultExportDest, style: const TextStyle(color: KadrColors.textSecondary, fontSize: 12, fontWeight: FontWeight.w600)),
            const SizedBox(height: 6),
            Row(
              children: [
                Expanded(
                  child: ChoiceChip(
                    label: Text(
                      strings.saveToGallery,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: const TextStyle(fontSize: 11.5),
                    ),
                    selected: prefs.exportMode == ExportDestinationKind.galleryPhotos,
                    selectedColor: KadrColors.accentYellow,
                    labelStyle: TextStyle(
                      color: prefs.exportMode == ExportDestinationKind.galleryPhotos
                          ? KadrColors.canvas
                          : KadrColors.textPrimary,
                    ),
                    onSelected: (_) => bridge.setStoragePreferences(
                      prefs.copyWith(exportMode: ExportDestinationKind.galleryPhotos),
                    ),
                  ),
                ),
                const SizedBox(width: 8),
                Expanded(
                  child: ChoiceChip(
                    label: Text(
                      strings.saveToFiles,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: const TextStyle(fontSize: 11.5),
                    ),
                    selected: prefs.exportMode == ExportDestinationKind.externalFiles,
                    selectedColor: KadrColors.accentCyan,
                    labelStyle: TextStyle(
                      color: prefs.exportMode == ExportDestinationKind.externalFiles
                          ? KadrColors.canvas
                          : KadrColors.textPrimary,
                    ),
                    onSelected: (_) => bridge.setStoragePreferences(
                      prefs.copyWith(exportMode: ExportDestinationKind.externalFiles),
                    ),
                  ),
                ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}
