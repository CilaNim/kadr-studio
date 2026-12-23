import 'package:flutter/material.dart';
import 'package:flutter_localizations/flutter_localizations.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'core/bridge.dart';
import 'core/l10n.dart';
import 'core/theme.dart';
import 'features/projects/projects_screen.dart';

void main() {
  WidgetsFlutterBinding.ensureInitialized();
  runApp(const ProviderScope(child: KadrApp()));
}

class KadrApp extends ConsumerStatefulWidget {
  const KadrApp({super.key});

  @override
  ConsumerState<KadrApp> createState() => _KadrAppState();
}

class _KadrAppState extends ConsumerState<KadrApp> with WidgetsBindingObserver {
  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }

  @override
  void didHaveMemoryPressure() {
    ref.read(engineBridgeProvider).onTrimMemory(80);
  }

  @override
  Widget build(BuildContext context) {
    final appLocale = ref.watch(localeProvider);
    final locale = appLocale == AppLocale.ru ? const Locale('ru') : const Locale('en');

    return MaterialApp(
      title: 'Kadr Studio',
      debugShowCheckedModeBanner: false,
      theme: buildKadrDarkTheme(),
      locale: locale,
      supportedLocales: const [Locale('ru'), Locale('en')],
      localizationsDelegates: const [
        GlobalMaterialLocalizations.delegate,
        GlobalWidgetsLocalizations.delegate,
        GlobalCupertinoLocalizations.delegate,
      ],
      home: const ProjectsScreen(),
    );
  }
}
