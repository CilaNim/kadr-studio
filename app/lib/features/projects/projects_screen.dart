import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/bridge.dart';
import '../../core/l10n.dart';
import '../../core/models.dart';
import '../../core/theme.dart';
import '../automontage/automontage_sheet.dart';
import '../editor/editor_screen.dart';
import '../storage/save_destination_dialog.dart';
import '../timeline/timeline_math.dart';

class ProjectsScreen extends ConsumerStatefulWidget {
  const ProjectsScreen({super.key});

  @override
  ConsumerState<ProjectsScreen> createState() => _ProjectsScreenState();
}

class _ProjectsScreenState extends ConsumerState<ProjectsScreen> {
  int _tabIndex = 0;

  Future<void> _createAndOpen() async {
    final strings = ref.read(stringsProvider);
    final controller = TextEditingController();
    final ratio = await showDialog<KadrAspectRatio>(
      context: context,
      builder: (ctx) => _NewProjectDialog(controller: controller, strings: strings),
    );
    if (ratio == null || !mounted) return;
    final bridge = ref.read(engineBridgeProvider);
    final prefs = ref.read(currentSnapshotProvider).storagePreferences;
    if (!prefs.rememberProjectChoice) {
      final choice = await showProjectSaveDestinationDialog(context);
      if (!mounted) return;
      if (choice != null) {
        await bridge.setStoragePreferences(
          prefs.copyWith(
            projectMode: choice.mode,
            rememberProjectChoice: choice.remember,
          ),
        );
      }
    }
    if (!mounted) return;
    await bridge.createProject(controller.text, ratio: ratio);
    if (!mounted) return;
    Navigator.of(context).push(
      MaterialPageRoute<void>(builder: (_) => const EditorScreen()),
    );
  }

  @override
  Widget build(BuildContext context) {
    final snap = ref.watch(currentSnapshotProvider);
    final strings = ref.watch(stringsProvider);
    final locale = ref.watch(localeProvider);
    final bridge = ref.read(engineBridgeProvider);

    return Scaffold(
      appBar: AppBar(
        title: Row(
          children: [
            Container(
              width: 24,
              height: 24,
              decoration: BoxDecoration(
                color: KadrColors.accentYellow,
                borderRadius: BorderRadius.circular(6),
              ),
              child: const Icon(Icons.movie_filter_rounded, size: 16, color: KadrColors.canvas),
            ),
            const SizedBox(width: 8),
            Text(strings.appTitle),
          ],
        ),
        actions: [
          IconButton(
            tooltip: strings.storageSettings,
            icon: const Icon(Icons.storage_rounded, size: 20, color: KadrColors.textSecondary),
            onPressed: () => showStorageSettingsSheet(context),
          ),
          TextButton(
            onPressed: () {
              ref.read(localeProvider.notifier).state =
                  locale == AppLocale.ru ? AppLocale.en : AppLocale.ru;
            },
            child: Text(
              locale == AppLocale.ru ? 'EN' : 'RU',
              style: const TextStyle(color: KadrColors.textSecondary, fontWeight: FontWeight.w600),
            ),
          ),
        ],
      ),
      floatingActionButton: FloatingActionButton.extended(
        onPressed: _createAndOpen,
        backgroundColor: KadrColors.accentYellow,
        foregroundColor: KadrColors.canvas,
        icon: const Icon(Icons.add_rounded),
        label: Text(strings.newProject, style: const TextStyle(fontWeight: FontWeight.w700)),
      ),
      body: SafeArea(
        child: Column(
        children: [
          if (snap.recoveryInfo != null)
            Container(
              margin: const EdgeInsets.fromLTRB(16, 4, 16, 10),
              padding: const EdgeInsets.all(12),
              decoration: BoxDecoration(
                color: KadrColors.card,
                borderRadius: BorderRadius.circular(KadrSpacing.radiusMd),
                border: Border.all(color: KadrColors.accentYellow.withOpacity(0.6)),
              ),
              child: Row(
                children: [
                  const Icon(Icons.restore_rounded, color: KadrColors.accentYellow, size: 20),
                  const SizedBox(width: 10),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          strings.recoveryTitle,
                          style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 13),
                        ),
                        Text(
                          '${snap.recoveryInfo!.projectName} · ${snap.recoveryInfo!.savedAtLabel}',
                          style: const TextStyle(color: KadrColors.textSecondary, fontSize: 11),
                        ),
                      ],
                    ),
                  ),
                  TextButton(
                    onPressed: bridge.dismissRecovery,
                    child: Text(strings.dismiss, style: const TextStyle(color: KadrColors.textSecondary, fontSize: 12)),
                  ),
                  FilledButton(
                    style: FilledButton.styleFrom(
                      backgroundColor: KadrColors.accentYellow,
                      foregroundColor: KadrColors.canvas,
                      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
                    ),
                    onPressed: () async {
                      await bridge.recoverAutosave();
                      if (!context.mounted) return;
                      Navigator.of(context).push(
                        MaterialPageRoute<void>(builder: (_) => const EditorScreen()),
                      );
                    },
                    child: Text(strings.restore, style: const TextStyle(fontSize: 12, fontWeight: FontWeight.w700)),
                  ),
                ],
              ),
            ),
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 4, 16, 6),
            child: InkWell(
              borderRadius: BorderRadius.circular(KadrSpacing.radiusMd),
              onTap: () {
                showModalBottomSheet<void>(
                  context: context,
                  isScrollControlled: true,
                  builder: (_) => const AutoMontageSheet(openEditorOnFinish: true),
                );
              },
              child: Container(
                padding: const EdgeInsets.all(12),
                decoration: BoxDecoration(
                  gradient: const LinearGradient(
                    colors: [Color(0xFF2B2512), Color(0xFF1A1F26)],
                  ),
                  borderRadius: BorderRadius.circular(KadrSpacing.radiusMd),
                  border: Border.all(color: KadrColors.accentYellow.withOpacity(0.55)),
                ),
                child: Row(
                  children: [
                    Container(
                      width: 38,
                      height: 38,
                      decoration: BoxDecoration(
                        color: KadrColors.accentYellow,
                        borderRadius: BorderRadius.circular(9),
                      ),
                      child: const Icon(Icons.auto_awesome_rounded, color: KadrColors.canvas, size: 22),
                    ),
                    const SizedBox(width: 12),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            strings.autoMontage,
                            style: const TextStyle(fontSize: 14, fontWeight: FontWeight.w700),
                          ),
                          Text(
                            strings.autoMontageSub,
                            style: const TextStyle(color: KadrColors.textSecondary, fontSize: 11),
                          ),
                        ],
                      ),
                    ),
                    const Icon(Icons.chevron_right_rounded, color: KadrColors.accentYellow),
                  ],
                ),
              ),
            ),
          ),
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 6),
            child: Row(
              children: [
                _SegmentTab(
                  label: strings.projects,
                  selected: _tabIndex == 0,
                  onTap: () => setState(() => _tabIndex = 0),
                ),
                const SizedBox(width: 8),
                _SegmentTab(
                  label: strings.templates,
                  selected: _tabIndex == 1,
                  onTap: () => setState(() => _tabIndex = 1),
                ),
              ],
            ),
          ),
          Expanded(
            child: _tabIndex == 0
                ? _buildProjectGrid(snap.projects, strings, bridge)
                : _buildTemplateGrid(snap.templates, strings, bridge),
          ),
        ],
      ),
      ),
    );
  }

  Widget _buildProjectGrid(
    List<ProjectSummary> projects,
    AppStrings strings,
    KadrEngineBridge bridge,
  ) {
    if (projects.isEmpty) {
      return Center(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            const Icon(Icons.video_library_outlined, size: 42, color: KadrColors.textMuted),
            const SizedBox(height: 10),
            Text(strings.noProjects, style: const TextStyle(fontWeight: FontWeight.w600)),
            const SizedBox(height: 4),
            Text(strings.createFirst, style: const TextStyle(color: KadrColors.textSecondary, fontSize: 12)),
          ],
        ),
      );
    }

    return GridView.builder(
      padding: const EdgeInsets.fromLTRB(16, 10, 16, 90),
      gridDelegate: const SliverGridDelegateWithFixedCrossAxisCount(
        crossAxisCount: 2,
        mainAxisSpacing: 12,
        crossAxisSpacing: 12,
        childAspectRatio: 0.92,
      ),
      itemCount: projects.length,
      itemBuilder: (context, index) {
        final project = projects[index];
        return _ProjectCard(
          project: project,
          strings: strings,
          onOpen: () async {
            await bridge.openProject(project.id);
            if (!context.mounted) return;
            Navigator.of(context).push(
              MaterialPageRoute<void>(builder: (_) => const EditorScreen()),
            );
          },
          onDuplicate: () => bridge.duplicateProject(project.id),
          onDelete: () => bridge.deleteProject(project.id),
        );
      },
    );
  }

  Widget _buildTemplateGrid(
    List<ProjectSummary> templates,
    AppStrings strings,
    KadrEngineBridge bridge,
  ) {
    return ListView.separated(
      padding: const EdgeInsets.fromLTRB(16, 10, 16, 90),
      itemCount: templates.length,
      separatorBuilder: (_, __) => const SizedBox(height: 10),
      itemBuilder: (context, index) {
        final tmpl = templates[index];
        return Container(
          padding: const EdgeInsets.all(14),
          decoration: BoxDecoration(
            color: KadrColors.card,
            borderRadius: BorderRadius.circular(KadrSpacing.radiusMd),
            border: Border.all(color: KadrColors.divider),
          ),
          child: Row(
            children: [
              Container(
                width: 64,
                height: 64,
                decoration: BoxDecoration(
                  color: KadrColors.surface,
                  borderRadius: BorderRadius.circular(8),
                ),
                child: const Icon(Icons.auto_awesome_mosaic_outlined, color: KadrColors.accentCyan),
              ),
              const SizedBox(width: 12),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(tmpl.name, style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 15)),
                    const SizedBox(height: 4),
                    Text(
                      '${tmpl.aspectRatio.label} · ${tmpl.fps} fps · ${tmpl.slotCount} ${strings.slotsLabel}',
                      style: const TextStyle(color: KadrColors.textSecondary, fontSize: 12),
                    ),
                  ],
                ),
              ),
              FilledButton(
                style: FilledButton.styleFrom(
                  backgroundColor: KadrColors.accentCyan,
                  foregroundColor: KadrColors.canvas,
                ),
                onPressed: () async {
                  await bridge.createFromTemplate(tmpl.id);
                  if (!context.mounted) return;
                  Navigator.of(context).push(
                    MaterialPageRoute<void>(builder: (_) => const EditorScreen()),
                  );
                },
                child: Text(strings.useTemplate, style: const TextStyle(fontSize: 12, fontWeight: FontWeight.w700)),
              ),
            ],
          ),
        );
      },
    );
  }
}

class _SegmentTab extends StatelessWidget {
  const _SegmentTab({
    required this.label,
    required this.selected,
    required this.onTap,
  });

  final String label;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return GestureDetector(
      onTap: onTap,
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 7),
        decoration: BoxDecoration(
          color: selected ? KadrColors.cardElevated : Colors.transparent,
          borderRadius: BorderRadius.circular(KadrSpacing.radiusPill),
          border: Border.all(
            color: selected ? KadrColors.border : Colors.transparent,
          ),
        ),
        child: Text(
          label,
          style: TextStyle(
            color: selected ? KadrColors.textPrimary : KadrColors.textSecondary,
            fontSize: 13,
            fontWeight: FontWeight.w600,
          ),
        ),
      ),
    );
  }
}

class _ProjectCard extends StatelessWidget {
  const _ProjectCard({
    required this.project,
    required this.strings,
    required this.onOpen,
    required this.onDuplicate,
    required this.onDelete,
  });

  final ProjectSummary project;
  final AppStrings strings;
  final VoidCallback onOpen;
  final VoidCallback onDuplicate;
  final VoidCallback onDelete;

  @override
  Widget build(BuildContext context) {
    return InkWell(
      onTap: onOpen,
      borderRadius: BorderRadius.circular(KadrSpacing.radiusMd),
      child: Container(
        decoration: BoxDecoration(
          color: KadrColors.card,
          borderRadius: BorderRadius.circular(KadrSpacing.radiusMd),
          border: Border.all(color: KadrColors.divider),
        ),
        clipBehavior: Clip.antiAlias,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Expanded(
              child: Container(
                color: KadrColors.surface,
                child: Stack(
                  children: [
                    const Center(
                      child: Icon(Icons.play_arrow_rounded, color: KadrColors.textMuted, size: 36),
                    ),
                    Positioned(
                      bottom: 6,
                      right: 6,
                      child: Container(
                        padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
                        decoration: BoxDecoration(
                          color: KadrColors.canvas.withOpacity(0.75),
                          borderRadius: BorderRadius.circular(4),
                        ),
                        child: Text(
                          TimelineMath.formatDurationShort(project.durationUs),
                          style: const TextStyle(color: KadrColors.textPrimary, fontSize: 10),
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            ),
            Padding(
              padding: const EdgeInsets.fromLTRB(10, 8, 4, 8),
              child: Row(
                children: [
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          project.name,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 13),
                        ),
                        const SizedBox(height: 2),
                        Text(
                          '${project.aspectRatio.label} · ${project.fps} fps',
                          style: const TextStyle(color: KadrColors.textSecondary, fontSize: 10.5),
                        ),
                      ],
                    ),
                  ),
                  PopupMenuButton<String>(
                    iconSize: 18,
                    color: KadrColors.cardElevated,
                    onSelected: (v) {
                      if (v == 'dup') onDuplicate();
                      if (v == 'del') onDelete();
                    },
                    itemBuilder: (_) => [
                      PopupMenuItem(value: 'dup', child: Text(strings.duplicate)),
                      PopupMenuItem(
                        value: 'del',
                        child: Text(strings.delete, style: const TextStyle(color: KadrColors.danger)),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _NewProjectDialog extends StatefulWidget {
  const _NewProjectDialog({required this.controller, required this.strings});
  final TextEditingController controller;
  final AppStrings strings;

  @override
  State<_NewProjectDialog> createState() => _NewProjectDialogState();
}

class _NewProjectDialogState extends State<_NewProjectDialog> {
  KadrAspectRatio _ratio = KadrAspectRatio.r9x16;

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      backgroundColor: KadrColors.surface,
      title: Text(widget.strings.newProject),
      content: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          TextField(
            controller: widget.controller,
            autofocus: true,
            decoration: InputDecoration(
              hintText: 'Reel 01',
              filled: true,
              fillColor: KadrColors.card,
              border: OutlineInputBorder(
                borderRadius: BorderRadius.circular(KadrSpacing.radiusMd),
                borderSide: BorderSide.none,
              ),
            ),
          ),
          const SizedBox(height: 12),
          Wrap(
            spacing: 6,
            runSpacing: 6,
            children: KadrAspectRatio.values.map((r) {
              final selected = r == _ratio;
              return ChoiceChip(
                label: Text(r.label, style: const TextStyle(fontSize: 11)),
                selected: selected,
                selectedColor: KadrColors.accentYellow,
                labelStyle: TextStyle(
                  color: selected ? KadrColors.canvas : KadrColors.textPrimary,
                ),
                onSelected: (_) => setState(() => _ratio = r),
              );
            }).toList(),
          ),
        ],
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: Text(widget.strings.cancel),
        ),
        FilledButton(
          style: FilledButton.styleFrom(
            backgroundColor: KadrColors.accentYellow,
            foregroundColor: KadrColors.canvas,
          ),
          onPressed: () => Navigator.of(context).pop(_ratio),
          child: Text(widget.strings.confirm),
        ),
      ],
    );
  }
}
