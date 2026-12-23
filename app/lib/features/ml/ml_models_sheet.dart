import 'package:file_picker/file_picker.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/bridge.dart';
import '../../core/models.dart';
import '../../core/theme.dart';

/// On-demand ML Model Manager sheet keeping APK/IPA lightweight.
/// Supports Whisper Tiny/Base/Small, RVM Auto Cutout, and Selfie Segmentation
/// with download progress, pause/resume/cancel, SHA-256 verification, disk usage,
/// offline file import, and one-tap model deletion.
class MlModelsSheet extends ConsumerWidget {
  const MlModelsSheet({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final snap = ref.watch(currentSnapshotProvider);
    final strings = ref.watch(stringsProvider);
    final bridge = ref.read(engineBridgeProvider);

    return SafeArea(
      child: Padding(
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
                Text(strings.modelManager, style: const TextStyle(fontSize: 17, fontWeight: FontWeight.w700)),
                const Spacer(),
                Container(
                  padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 3),
                  decoration: BoxDecoration(
                    color: KadrColors.card,
                    borderRadius: BorderRadius.circular(KadrSpacing.radiusPill),
                  ),
                  child: Text(
                    '${strings.diskUsage}: ${snap.totalModelDiskMb.toStringAsFixed(1)} MB',
                    style: const TextStyle(color: KadrColors.accentCyan, fontSize: 11, fontWeight: FontWeight.w600),
                  ),
                ),
              ],
            ),
            const SizedBox(height: 12),
            Flexible(
              child: ListView.separated(
                shrinkWrap: true,
                itemCount: snap.models.length,
                separatorBuilder: (_, __) => const SizedBox(height: 8),
                itemBuilder: (context, index) {
                  final model = snap.models[index];
                  return _ModelRow(
                    model: model,
                    isRu: strings.isRu,
                    onDownload: () => bridge.startModelDownload(model.id),
                    onPause: () => bridge.pauseModelDownload(model.id),
                    onResume: () => bridge.resumeModelDownload(model.id),
                    onCancel: () => bridge.cancelModelDownload(model.id),
                    onVerify: () => bridge.verifyModel(model.id),
                    onDelete: () => bridge.deleteModel(model.id),
                    onImportOffline: () async {
                      final res = await FilePicker.platform.pickFiles();
                      if (res != null && res.files.isNotEmpty && res.files.first.path != null) {
                        await bridge.importOfflineModel(model.id, res.files.first.path!);
                      }
                    },
                    strings: strings,
                  );
                },
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _ModelRow extends StatelessWidget {
  const _ModelRow({
    required this.model,
    required this.isRu,
    required this.strings,
    required this.onDownload,
    required this.onPause,
    required this.onResume,
    required this.onCancel,
    required this.onVerify,
    required this.onDelete,
    required this.onImportOffline,
  });

  final ModelEntry model;
  final bool isRu;
  final dynamic strings;
  final VoidCallback onDownload;
  final VoidCallback onPause;
  final VoidCallback onResume;
  final VoidCallback onCancel;
  final VoidCallback onVerify;
  final VoidCallback onDelete;
  final VoidCallback onImportOffline;

  @override
  Widget build(BuildContext context) {
    final desc = isRu ? model.descriptionRu : model.descriptionEn;
    return Container(
      padding: const EdgeInsets.all(12),
      decoration: BoxDecoration(
        color: KadrColors.card,
        borderRadius: BorderRadius.circular(KadrSpacing.radiusMd),
        border: Border.all(
          color: model.installed ? KadrColors.success.withOpacity(0.4) : KadrColors.divider,
        ),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(model.displayName, style: const TextStyle(fontSize: 13.5, fontWeight: FontWeight.w700)),
                    if (desc.isNotEmpty)
                      Text(desc, style: const TextStyle(color: KadrColors.textSecondary, fontSize: 11)),
                  ],
                ),
              ),
              Container(
                padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
                decoration: BoxDecoration(
                  color: model.verified ? KadrColors.success.withOpacity(0.16) : KadrColors.surface,
                  borderRadius: BorderRadius.circular(4),
                ),
                child: Text(
                  model.verified ? 'SHA OK' : 'SHA ${model.sha256Short}',
                  style: TextStyle(
                    color: model.verified ? KadrColors.success : KadrColors.textMuted,
                    fontSize: 9.5,
                    fontWeight: FontWeight.w600,
                  ),
                ),
              ),
            ],
          ),
          const SizedBox(height: 6),
          Text(
            '${model.sizeMb.toStringAsFixed(1)} MB · RAM ${model.minRamMb}+ MB · ${model.installed ? strings.installed : strings.notInstalled}',
            style: const TextStyle(color: KadrColors.textMuted, fontSize: 10.5),
          ),
          if (model.isDownloading || model.isPaused) ...[
            const SizedBox(height: 8),
            LinearProgressIndicator(
              value: model.downloadFraction.clamp(0.0, 1.0),
              minHeight: 5,
              backgroundColor: KadrColors.surface,
              color: KadrColors.accentYellow,
              borderRadius: BorderRadius.circular(3),
            ),
            const SizedBox(height: 4),
            Text(
              '${model.downloadedMb.toStringAsFixed(1)} / ${model.sizeMb.toStringAsFixed(1)} MB (${(model.downloadFraction * 100).round()}%)',
              style: const TextStyle(color: KadrColors.textSecondary, fontSize: 10),
            ),
          ],
          const SizedBox(height: 8),
          Wrap(
            spacing: 6,
            runSpacing: 6,
            children: [
              if (model.installed) ...[
                OutlinedButton(
                  style: OutlinedButton.styleFrom(
                    foregroundColor: KadrColors.accentCyan,
                    side: const BorderSide(color: KadrColors.accentCyan),
                    padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 4),
                    minimumSize: const Size(0, 30),
                  ),
                  onPressed: onVerify,
                  child: Text(strings.verify as String, style: const TextStyle(fontSize: 11)),
                ),
                OutlinedButton(
                  style: OutlinedButton.styleFrom(
                    foregroundColor: KadrColors.danger,
                    side: const BorderSide(color: KadrColors.danger),
                    padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 4),
                    minimumSize: const Size(0, 30),
                  ),
                  onPressed: onDelete,
                  child: Text(strings.deleteModel as String, style: const TextStyle(fontSize: 11)),
                ),
              ] else if (model.isDownloading) ...[
                FilledButton(
                  style: FilledButton.styleFrom(
                    backgroundColor: KadrColors.cardElevated,
                    foregroundColor: KadrColors.textPrimary,
                    padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 4),
                    minimumSize: const Size(0, 30),
                  ),
                  onPressed: onPause,
                  child: Text(strings.pause as String, style: const TextStyle(fontSize: 11)),
                ),
                TextButton(
                  onPressed: onCancel,
                  child: Text(strings.cancel as String, style: const TextStyle(color: KadrColors.danger, fontSize: 11)),
                ),
              ] else if (model.isPaused) ...[
                FilledButton(
                  style: FilledButton.styleFrom(
                    backgroundColor: KadrColors.accentYellow,
                    foregroundColor: KadrColors.canvas,
                    padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 4),
                    minimumSize: const Size(0, 30),
                  ),
                  onPressed: onResume,
                  child: Text(strings.resume as String, style: const TextStyle(fontSize: 11, fontWeight: FontWeight.w700)),
                ),
                TextButton(
                  onPressed: onCancel,
                  child: Text(strings.cancel as String, style: const TextStyle(color: KadrColors.danger, fontSize: 11)),
                ),
              ] else ...[
                FilledButton(
                  style: FilledButton.styleFrom(
                    backgroundColor: KadrColors.accentYellow,
                    foregroundColor: KadrColors.canvas,
                    padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 4),
                    minimumSize: const Size(0, 30),
                  ),
                  onPressed: onDownload,
                  child: Text(strings.download as String, style: const TextStyle(fontSize: 11, fontWeight: FontWeight.w700)),
                ),
                TextButton(
                  onPressed: onImportOffline,
                  child: Text(strings.importOffline as String, style: const TextStyle(color: KadrColors.accentCyan, fontSize: 11)),
                ),
              ],
            ],
          ),
        ],
      ),
    );
  }
}
