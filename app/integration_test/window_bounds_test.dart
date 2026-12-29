import 'dart:io' show Platform;
import 'dart:ui';

import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:oto/src/platform/window_bounds.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:window_manager/window_manager.dart';

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();

  testWidgets('restores and saves native window bounds', (tester) async {
    const key = 'window_bounds';
    SharedPreferences.setMockInitialValues({key: '40,50,800,600'});
    final prefs = await SharedPreferences.getInstance();
    await initWindowBounds(prefs);

    final window = WindowManager.instance.getCurrent()!;
    // The host can round logical coordinates to physical pixels.
    expect(
      window.bounds.toRect(),
      rectMoreOrLessEquals(const Rect.fromLTWH(40, 50, 800, 600), epsilon: 1),
    );
    const changed = Rect.fromLTWH(80, 90, 850, 650);
    window.bounds = changed.toNative();

    Rect savedBounds() {
      final values = prefs
          .getString(key)!
          .split(',')
          .map(double.parse)
          .toList();
      return Rect.fromLTWH(values[0], values[1], values[2], values[3]);
    }

    final expected = rectMoreOrLessEquals(changed, epsilon: 1);
    final deadline = DateTime.now().add(const Duration(seconds: 5));
    while (!expected.matches(savedBounds(), {}) &&
        DateTime.now().isBefore(deadline)) {
      await tester.pump(const Duration(milliseconds: 50));
    }
    expect(savedBounds(), expected);
  }, skip: !Platform.isWindows);
}
