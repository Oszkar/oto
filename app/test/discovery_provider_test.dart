/// Tests for `discoveryProvider`: asserts the terminal `AsyncValue.data`
/// and `AsyncValue.error` states the provider exposes.
///
/// Since v0.5.1 `discoveryProvider` is a class-based async Notifier
/// ([Discovery]) so it can expose `refreshTopology()`. The test seam is now
/// `overrideWith(() => FakeNotifier())` (not `overrideWithValue`): the fake's
/// `build()` returns the fixture or throws, yielding the terminal data/error
/// state synchronously for a `ProviderContainer.read`.
///
/// FRB and a real LAN are bypassed entirely. The compile-level smoke that the
/// generated provider name resolves is implicit (test won't compile otherwise).
library;

import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:oto/src/rust/api.dart' as rust_api;
import 'package:oto/src/state/discovery.dart';

const _fakeTopology = rust_api.Topology(
  speakers: [
    rust_api.DiscoveredSpeaker(
      id: 'RINCON_KITCHEN',
      roomName: 'Kitchen',
      ip: '10.0.0.10',
    ),
  ],
  groups: [
    rust_api.DiscoveredGroup(
      id: 'RINCON_KITCHEN:0',
      coordinator: 'RINCON_KITCHEN',
      members: ['RINCON_KITCHEN'],
    ),
  ],
);

/// Fake [Discovery] whose `build()` returns a Future that resolves immediately
/// to the fixture (settles to `AsyncValue.data` after the microtask drain in
/// `settledState`).
class _DataDiscovery extends Discovery {
  @override
  Future<rust_api.Topology> build() async => _fakeTopology;
}

/// Fake [Discovery] whose `build()` throws, so the container surfaces
/// `AsyncValue.error`.
class _ErrorDiscovery extends Discovery {
  @override
  Future<rust_api.Topology> build() async =>
      throw rust_api.DiscoveryError.noDevicesFound();
}

/// Fake [Discovery] whose `build()` runs [_next] each call (returns a topology
/// or throws) - lets a test succeed first, then fail on the retry.
class _SequenceDiscovery extends Discovery {
  _SequenceDiscovery(this._next);
  final rust_api.Topology Function() _next;
  @override
  Future<rust_api.Topology> build() async => _next();
}

class _AsyncDiscovery extends Discovery {
  _AsyncDiscovery(this.next);
  final Future<rust_api.Topology> Function() next;
  @override
  Future<rust_api.Topology> build() => next();
}

void main() {
  test(
    'user scans are guarded through invalidation; stale result is ignored',
    () async {
      var calls = 0;
      final user = Completer<rust_api.Topology>();
      final automatic = Completer<rust_api.Topology>();
      final c = ProviderContainer(
        overrides: [
          discoveryProvider.overrideWith(
            () => _AsyncDiscovery(() {
              calls++;
              return switch (calls) {
                1 => Future.value(_fakeTopology),
                2 => user.future,
                _ => automatic.future,
              };
            }),
          ),
        ],
      );
      addTearDown(c.dispose);
      c.listen(discoveryProvider, (_, _) {});
      await c.read(discoveryProvider.future);
      final first = c.read(discoveryProvider.notifier).rediscover();
      await c.read(discoveryProvider.notifier).rediscover();
      expect(calls, 2);
      c.invalidate(discoveryProvider);
      final notifier = c.read(discoveryProvider.notifier);
      await notifier.rediscover();
      expect(
        calls,
        3,
        reason: 'only the automatic rebuild starts another scan',
      );
      automatic.complete(_fakeTopology);
      await pumpEventQueue();
      user.completeError(Exception('obsolete user failure'));
      await first;
      expect(c.read(discoveryProvider).hasError, isFalse);
      expect(c.read(discoveryRetryingProvider), isFalse);
    },
  );

  test('user request during initial discovery is suppressed', () async {
    final initial = Completer<rust_api.Topology>();
    var calls = 0;
    final c = ProviderContainer(
      overrides: [
        discoveryProvider.overrideWith(
          () => _AsyncDiscovery(() {
            calls++;
            return initial.future;
          }),
        ),
      ],
    );
    addTearDown(c.dispose);
    c.listen(discoveryProvider, (_, _) {});
    await c.read(discoveryProvider.notifier).rediscover();
    expect(calls, 1);
    expect(c.read(discoveryRetryingProvider), isFalse);
    initial.complete(_fakeTopology);
    await pumpEventQueue();
  });

  group('discoveryProvider', () {
    // Listen (keeping the autoDispose provider mounted across the async gap)
    // and pump microtasks until the loading state settles into the terminal
    // AsyncValue. We assert on the AsyncValue rather than awaiting
    // `provider.future`: a class-Notifier `build()` that throws races
    // autoDispose, so `.future` surfaces a `StateError: disposed during
    // loading` instead of the real error (this Riverpod) - the AsyncValue is
    // the stable seam the old `overrideWithValue` test relied on.
    Future<AsyncValue<rust_api.Topology>> settledState(
      ProviderContainer container,
    ) async {
      AsyncValue<rust_api.Topology>? last;
      container.listen(
        discoveryProvider,
        (_, next) => last = next,
        fireImmediately: true,
      );
      // Drain all pending microtasks so the Notifier's build() future settles
      // (success → AsyncData, throw → AsyncError) before we read the state.
      await pumpEventQueue();
      return last!;
    }

    test('exposes AsyncValue.data on success', () async {
      final container = ProviderContainer(
        overrides: [discoveryProvider.overrideWith(_DataDiscovery.new)],
      );
      addTearDown(container.dispose);

      final state = await settledState(container);
      expect(state.hasValue, isTrue);
      expect(state.value, equals(_fakeTopology));
    });

    test('exposes DiscoveryError as AsyncValue.error', () async {
      final container = ProviderContainer(
        overrides: [discoveryProvider.overrideWith(_ErrorDiscovery.new)],
      );
      addTearDown(container.dispose);

      final state = await settledState(container);
      expect(state.hasError, isTrue);
      expect(state.error, isA<rust_api.DiscoveryError>());
    });

    test('a failed rediscover surfaces the error without throwing', () async {
      // (The live event stream surviving a failed retry is handled by
      // `events.dart`'s `wireGeneration`, which reads the Rust generation
      // directly rather than `discovery.hasValue` - not unit-testable here as it
      // calls the FRB FFI. This pins rediscover's own error handling.)
      var buildCount = 0;
      final container = ProviderContainer(
        overrides: [
          discoveryProvider.overrideWith(
            () => _SequenceDiscovery(() {
              buildCount++;
              if (buildCount == 1) return _fakeTopology; // initial success
              throw rust_api.DiscoveryError.noDevicesFound(); // retry fails
            }),
          ),
        ],
      );
      addTearDown(container.dispose);

      final initial = await settledState(container);
      expect(initial.hasValue, isTrue);

      // The user-initiated retry fails; rediscover must not throw, and the
      // error must be surfaced on the provider.
      await container.read(discoveryProvider.notifier).rediscover();
      final after = container.read(discoveryProvider);

      expect(after.hasError, isTrue, reason: 'the retry itself failed');
      expect(after.error, isA<rust_api.DiscoveryError>());
    });
  });
}
