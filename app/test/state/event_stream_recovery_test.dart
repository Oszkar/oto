import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:oto/src/rust/api.dart' as api;
import 'package:oto/src/state/discovery.dart';
import 'package:oto/src/state/events.dart';
import 'package:oto/src/state/household.dart';

const _topology = api.Topology(
  speakers: [
    api.DiscoveredSpeaker(id: 'room', roomName: 'Room', ip: '10.0.0.1'),
  ],
  groups: [
    api.DiscoveredGroup(id: 'group', coordinator: 'room', members: ['room']),
  ],
);

class _Discovery extends Discovery {
  bool fail = false;
  @override
  Future<api.Topology> build() async {
    if (fail) throw Exception('scan failed');
    return _topology;
  }
}

void main() {
  late BigInt generation;
  late int calls;
  late StreamController<api.ChangeEventDto> source;

  setUp(() {
    generation = BigInt.one;
    calls = 0;
    source = StreamController<api.ChangeEventDto>();
  });

  ProviderContainer container({bool throws = false}) {
    final result = ProviderContainer(
      overrides: [
        discoveryProvider.overrideWith(_Discovery.new),
        wireGenerationReaderProvider.overrideWith(
          (ref) =>
              () => generation,
        ),
        changeEventStreamFactoryProvider.overrideWith(
          (ref) => () {
            calls++;
            if (throws) throw Exception('factory failed');
            return source.stream;
          },
        ),
      ],
    );
    result.listen(changeEventsProvider, (_, _) {});
    addTearDown(() {
      result.dispose();
      unawaited(source.close());
    });
    return result;
  }

  for (final throws in [false, true]) {
    testWidgets(
      'eligible ${throws ? 'factory' : 'stream'} error never retries',
      (t) async {
        final c = container(throws: throws);
        await t.pump(const Duration(milliseconds: 1));
        final error = Exception('stream failed');
        if (!throws) source.addError(error);
        await t.pump(const Duration(milliseconds: 1));
        expect(c.read(eventHealthProvider).status, EventStreamStatus.stopped);
        expect(c.read(changeEventsProvider).hasError, isTrue);
        for (var i = 0; i < 12; i++) {
          await t.pump(const Duration(seconds: 7));
        }
        expect(calls, 1);
        expect(c.read(changeEventsProvider).isLoading, isFalse);
      },
    );
  }

  testWidgets('error preserves data; a later DTO reconciles optimistic state', (
    t,
  ) async {
    final c = container();
    c.listen(householdProvider, (_, _) {});
    await t.pump(const Duration(milliseconds: 1));
    const event = api.ChangeEventDto.volume(speakerId: 'room', volume: 23);
    source.add(event);
    await t.pump(const Duration(milliseconds: 1));
    expect(c.read(householdProvider).rooms['room']!.volume, 23);
    final error = Exception('failed');
    source.addError(error);
    await t.pump(const Duration(milliseconds: 1));
    expect(c.read(eventHealthProvider).error, same(error));
    expect(c.read(householdProvider).rooms['room']!.volume, 23);
    expect(c.read(householdProvider).rooms['room']!.online, isTrue);
    c.read(householdProvider.notifier).setOptimisticVolume('room', 40);
    source.add(event);
    await t.pump(const Duration(milliseconds: 1));
    expect(c.read(householdProvider).rooms['room']!.volume, 23);
    expect(c.read(eventHealthProvider).status, EventStreamStatus.live);
    expect(calls, 1);
  });

  for (final withData in [false, true]) {
    testWidgets(
      'unexpected completion ${withData ? 'after' : 'before'} data stops',
      (t) async {
        final c = container();
        await t.pump(const Duration(milliseconds: 1));
        if (withData) {
          source.add(
            const api.ChangeEventDto.volume(speakerId: 'room', volume: 1),
          );
          await t.pump(const Duration(milliseconds: 1));
        }
        unawaited(source.close());
        await t.pump(const Duration(milliseconds: 1));
        expect(c.read(eventHealthProvider).status, EventStreamStatus.stopped);
        expect(calls, 1);
      },
    );
  }

  testWidgets(
    'done retains original error, new generation waits for delivery',
    (t) async {
      final c = container();
      await t.pump(const Duration(milliseconds: 1));
      final error = Exception('original error');
      source.addError(error);
      unawaited(source.close());
      await t.pump(const Duration(milliseconds: 1));
      expect(c.read(eventHealthProvider).error, same(error));
      source = StreamController<api.ChangeEventDto>();
      generation += BigInt.one;
      c.read(wireInstallSignalProvider.notifier).bump();
      await t.pump(const Duration(milliseconds: 1));
      expect(calls, 2);
      expect(c.read(eventHealthProvider).status, EventStreamStatus.connecting);
      expect(c.read(eventHealthProvider).awaitingRecovery, isTrue);
      await t.pump(const Duration(hours: 1));
      expect(calls, 2);
      expect(c.read(eventHealthProvider).status, EventStreamStatus.connecting);
      source.add(const api.ChangeEventDto.volume(speakerId: 'room', volume: 2));
      await t.pump(const Duration(milliseconds: 1));
      expect(c.read(eventHealthProvider).status, EventStreamStatus.live);
      expect(c.read(eventHealthProvider).awaitingRecovery, isFalse);
    },
  );

  testWidgets(
    'Rust generation advances before old error/done and Dart signal',
    (t) async {
      final c = container();
      await t.pump(const Duration(milliseconds: 1));
      source.add(const api.ChangeEventDto.volume(speakerId: 'room', volume: 1));
      await t.pump(const Duration(milliseconds: 1));
      generation += BigInt.one;
      source.addError(Exception('old'));
      unawaited(source.close());
      await t.pump(const Duration(milliseconds: 1));
      expect(c.read(eventHealthProvider).status, EventStreamStatus.live);
      source = StreamController<api.ChangeEventDto>();
      c.read(wireInstallSignalProvider.notifier).bump();
      await t.pump(const Duration(milliseconds: 1));
      expect(c.read(eventHealthProvider).status, EventStreamStatus.connecting);
      expect(c.read(eventHealthProvider).awaitingRecovery, isFalse);
      expect(calls, 2);
    },
  );

  testWidgets('no wire is inactive; disposal ignores queued failure', (
    t,
  ) async {
    generation = BigInt.zero;
    final c = container();
    await t.pump(const Duration(milliseconds: 1));
    expect(calls, 0);
    expect(c.read(eventHealthProvider).status, EventStreamStatus.inactive);
    generation = BigInt.one;
    c.read(wireInstallSignalProvider.notifier).bump();
    await t.pump(const Duration(milliseconds: 1));
    source.addError(Exception('queued'));
    c.dispose();
    await t.pump(const Duration(milliseconds: 1));
    expect(t.takeException(), isNull);
  });

  for (final stopped in [false, true]) {
    testWidgets('failed scan preserves stream stopped=$stopped', (t) async {
      final c = container();
      c.listen(householdProvider, (_, _) {});
      await t.pump(const Duration(milliseconds: 1));
      source.add(
        const api.ChangeEventDto.volume(speakerId: 'room', volume: 18),
      );
      await t.pump(const Duration(milliseconds: 1));
      if (stopped) {
        source.addError(Exception('delivery failed'));
        await t.pump(const Duration(milliseconds: 1));
      }
      final discovery = c.read(discoveryProvider.notifier) as _Discovery;
      discovery.fail = true;
      await discovery.rediscover();
      await t.pump(const Duration(milliseconds: 1));
      expect(c.read(discoveryProvider).hasError, isTrue);
      expect(c.read(householdProvider).rooms['room']!.volume, 18);
      expect(
        c.read(eventHealthProvider).status,
        stopped ? EventStreamStatus.stopped : EventStreamStatus.live,
      );
      expect(calls, 1);
    });
  }

  testWidgets('deferred error is ignored when Rust replaces its generation', (
    t,
  ) async {
    source = StreamController<api.ChangeEventDto>(sync: true);
    final c = container();
    await t.pump(const Duration(milliseconds: 1));
    source.add(const api.ChangeEventDto.volume(speakerId: 'room', volume: 18));
    await t.pump(const Duration(milliseconds: 1));
    // The callback runs now; its deferred health update runs after the bump.
    source.addError(Exception('old generation'));
    generation += BigInt.one;
    await t.pump(const Duration(milliseconds: 1));
    expect(c.read(eventHealthProvider).status, EventStreamStatus.live);
  });
}
