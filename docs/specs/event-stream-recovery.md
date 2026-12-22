# Event-stream failure visibility and recovery

Status: implemented on `fix/event-stream-recovery`; real-device acceptance pending. Related issue: [#148](https://github.com/Oszkar/oto/issues/148). Target: v0.7 hardening, within the existing [roadmap](../ROADMAP.md#v07---hardening--test-distribution).

The recovery defaults were accepted during triage. This specification chooses Home's existing status banner as the initial warning surface. It records the implementation contract; [ARCHITECTURE.md](../ARCHITECTURE.md) remains the source of truth for the implemented system.

## Problem and outcome

When the Rust-to-Dart change-event stream fails, its consumers ignore the error while Riverpod retries eligible failures against a single-use receiver. After the retry budget is exhausted, the failure remains invisible to users. Users can continue seeing plausible cached rooms and playback state even though live updates, topology notifications, and speaker-health observations have stopped arriving.

Preserve the cached household, display that live updates stopped, and let the user rescan through existing discovery orchestration. Restore event delivery by installing a new wire. Never retry a subscription against the same wire's single-use receiver.

## Verified current state

Inspected at commit `440fc59` on 2026-10-24, including installed `riverpod` 3.2.1 source. These are static code observations, not runtime or hardware reproductions; failure frequency is unknown.

| Component | Current behavior | Required change |
|---|---|---|
| [events.dart](../../app/lib/src/state/events.dart) | Keys ordinary rebuilds on wire generation and keeps the provider alive, but inherits default retries on eligible stream/build errors. No wire yields an empty stream. | Disable this provider's retries, observe errors and completion, and expose generation-scoped stream health without adding another raw subscription. |
| [household.dart](../../app/lib/src/state/household.dart) | Accumulates data through `whenData`, retaining household values when stream errors arrive. | Preserve that accumulation and command-observation behavior. Test retention explicitly. |
| [topology.dart](../../app/lib/src/state/topology.dart) | Also consumes the stream through `whenData`, debouncing topology events into a refresh with discovery fallback. | Preserve the existing refresh path; test its interaction with replacement and stream health. |
| [discovery.dart](../../app/lib/src/state/discovery.dart) | User rescans assign guarded results directly; initial/invalidation builds inherit automatic retries. Successful installs advance wire generation; failed attempts retain the old wire. | Reuse this orchestration and prevent overlapping user rescan submissions; assess automatic retry policy separately. |
| [home_view_state.dart](../../app/lib/src/state/home_view_state.dart) and [home_screen.dart](../../app/lib/src/ui/home/home_screen.dart) | Show discovery and reachability states, but have no event-stream status. | Present stopped/reconnecting status with cached content. |
| [api.rs](../../native/src/api.rs) | Emits a stream error when it cannot acquire the receiver; otherwise lets the consumer finish. | No Rust change required for the specified Dart lifecycle observation. |
| [consumer.rs](../../native/src/consumer.rs) | Exits on cancellation, generation replacement, or channel disconnection. | Preserve native lifecycle behavior. |

The original issue's statement that household is the only consumer is outdated: the topology controller is a second consumer. Both depend on the same Dart stream provider.

Riverpod 3.2.1's `lib/src/core/element.dart` routes both asynchronous stream errors and construction errors through `triggerRetry`; `lib/src/core/provider_container.dart::defaultRetry` allows ten retries with delays of 200, 400, 800, 1600, 3200, then five times 6400 ms. `Error` and `ProviderException` are excluded. Generated `retry: null` inherits that policy. With persistent eligible failures and no intervening lifecycle changes, retry delays total 38.2 seconds, excluding execution/scheduling time. Retries can attempt to take the same Rust receiver again and fail. They can also cancel a subscription after a nonterminal stream error. This is a source-derived expectation, not an observed runtime trace.

`Discovery` also inherits retries for its provider-managed initial build and invalidation rebuilds. Its FRB discovery exceptions are eligible. Manual `rediscover()` instead assigns the result of `AsyncValue.guard`, so it does not enter the provider build-error retry path. Automatic discovery retries and their loading/error presentation are a separate follow-up; this spec does not claim the application currently performs no automatic scans.

## Scope and architectural invariants

- One PR covering Flutter stream health, Home presentation, recovery wiring, tests, and documentation.
- Keep the FRB surface, core types, `Wire` trait, SDK versions, and dependency set unchanged.
- Establish one raw FRB subscription per installed wire generation by disabling stream-provider retries; retain Dart-side fanout. Health observation must wrap the existing subscription, never call the stream factory separately.
- Retain the keep-alive stream lifecycle, authoritative generation reader, explicit wire-install signal, and delivery of identical consecutive DTOs.
- A failed scan or an unchanged generation must not tear down or recreate the current subscription.
- Keep stream health separate from room reachability. Do not synthesize `SubscriptionError` events or change every room's `online` flag.
- Commands remain available under their existing reachability rules. Command success alone does not establish stream recovery.
- No additional polling, heartbeat, silence timeout, automatic rescan, backoff timer, or automatic subscription retry is introduced by stream recovery. Existing automatic topology/discovery paths remain a separate concern.

## State ownership and lifecycle

Own stream-health state beside `ChangeEvents` in `events.dart`, with an observable keep-alive provider for presentation. The household remains an accumulator of domain observations. Discovery remains the owner of wire replacement. Keep the dependency direction from events to discovery; discovery must not depend on stream health.

The write direction is `ChangeEvents` to the health notifier through `ref.read(...notifier)`; Home watches health. The health provider must not watch `changeEventsProvider`, which would introduce a dependency cycle. Publish health updates originating during `ChangeEvents.build()` after that build returns, including initial connecting state and synchronous factory exceptions: Riverpod prohibits modifying another provider during initialization. Deferred updates must retain observation order and revalidate subscription identity, generation, and disposal before publishing.

Represent four lifecycle states: `inactive`, `connecting`, `live`, and `stopped`. Associate every active state and callback with its captured wire generation. Retain whether an observed failure is awaiting recovery so presentation can distinguish ordinary startup from reconnection after a failure. Retain an error and stack trace for diagnostics when available; unexpected completion has its own reason.

| Trigger | Result |
|---|---|
| No installed wire | `inactive`; no FRB subscription and no failure notice. The deliberate empty stream is not a failure. |
| First wire installation | `connecting` for that generation; subscribe exactly once. |
| Event from the current subscription | `live`; clear any pending failure and forward the DTO unchanged. Any DTO proves delivery, including a speaker-health event, without proving speaker reachability. |
| Error from the current subscription, including a synchronous factory exception | `stopped`; preserve household values, retain diagnostic details, and expose failure. Do not resubscribe. |
| Current subscription completes while its generation remains installed | `stopped`, even if it emitted data earlier. Preserve an existing error reason if completion follows an error. |
| User starts a rescan | Preserve stream health and cached household; discovery supplies scanning feedback. |
| Rescan fails | Preserve the installed generation and its stream-health state. A stopped stream remains stopped. A live stream remains subscribed. |
| Any successful wire replacement | `connecting` for the new generation; subscribe exactly once. Carry the pending-failure indication until a new event proves delivery. |
| Callback from a replaced or disposed subscription | Ignore its health update. It cannot mark the current stream stopped or recovered. |

A Dart stream error need not be terminal. If the same still-current subscription emits another DTO after an error, delivery has resumed and it may return to `live` without resubscription. Completion is terminal; recovery then requires a new wire. This is defensive stream-contract behavior: today's Rust error path emits one error and returns, and the consumer loop does not emit errors. Keep ordinary forwarding after errors, with retries disabled; do not add a separate recovery mechanism for this hypothetical sequence.

Do not infer lifecycle solely from the latest `AsyncValue`: completion after a data value is not a data/error transition. Observe the raw stream's data, error, and done callbacks within the existing subscription path. Preserve error visibility for other provider consumers and normal event forwarding.

### Replacement race handling

Compare callback generation against both the active subscription identity and the authoritative Rust generation. Rust can advance its generation before Dart receives the discovery result or the wire-install signal. Completion of the old stream during that interval is expected replacement, not a new failure.

Disposal/cancellation must make queued callbacks inert. Deferred health publication must recheck subscription identity and generation when it runs. Do not report a transient stopped state during ordinary topology refresh, including a refresh that publishes equivalent topology.

Keep exactly one owner of stream lifecycle observation. Log a current-generation failure once per transition into `stopped`, including generation, reason, and error/stack trace where available. Error followed by done must not produce duplicate reports. Use existing Flutter diagnostics facilities; no logging dependency or global observer is required.

Explicitly disable retry on `ChangeEvents` with a provider-specific retry callback that always returns null. Leaving the provider's retry configuration null does not disable retries. This is required for both synchronous construction errors and asynchronous stream errors. Do not change the container-wide retry policy. Review discovery's automatic retry budget and misleading pending-retry error presentation separately; retaining that existing behavior here is a scope boundary, not an endorsement of its LAN traffic.

## Presentation and recovery action

Use the existing Home status-banner styling and preserve the room/group content and wide Now Playing pane. Add event-stream presentation cases and a partial-unreachable case to `homeViewStateProvider`. Move the partial-outage decision out of `HomeScreen`'s `HomeReady` branch into that provider, so it owns all banner precedence. The widget only renders the selected case; keep rendering decisions out of the household reducer.

| Condition | Banner and action |
|---|---|
| Stream stopped with cached household | `Live updates stopped. Showing last known state.` with `Scan network`. |
| Replacement installed after a failure, no event yet | `Reconnecting live updates. Showing last known state.` with `Scan network` when no discovery operation is pending. |
| User scan pending | Existing scanning feedback; no enabled duplicate scan action. |
| Scan failed with cache | Existing discovery-failure banner and retry action; underlying stream failure remains recorded. |
| First current-generation event after failure | Remove the stream warning. Show any independently applicable discovery or speaker-health notice. |

Normal initial connection and ordinary wire replacement without a preceding failure do not show a reconnection warning. A quiet connecting stream has no timeout. Do not claim it is live before an event arrives.

Accepted limitation: the reconnecting banner can remain indefinitely on an idle household. [Sonos seed notes](../sonos-notes.md#cold-start-and-seed-notifications) record missing/delayed initial notifications, and unchanged membership seeds are suppressed. Successful discovery proves wire installation, not event delivery. The action remains available for an explicit user scan, but neither the UI nor a timer should encourage repeated scans or claim another scan is necessary. Test a quiet stream after successful rescan without imposing a seed deadline. A different exit rule or pending-state copy/action is a product follow-up, not an implicit timeout to add during implementation.

Banner precedence is: existing discovery loading/error/empty handling, then stopped/reconnecting stream status for cached content, then existing all/partial speaker-unreachable notices. Never erase room-health state to implement this precedence. An empty household uses the existing empty presentation.

The action calls `Discovery.rediscover()`, including Android multicast-lock handling and existing user-scan semantics. Do not invalidate `changeEventsProvider`. Extend the existing banner with an action-label parameter, defaulting to `Retry`; stream recovery passes `Scan network`.

Use the container-level `discoveryRetryingProvider` as the shared user-scan guard and keep it alive for the complete operation. Acquire it synchronously before starting work. Suppress a user request if that guard is set or the provider-managed discovery is loading, including a pending automatic retry. Release only the initiating operation's guard, and guard asynchronous result publication against provider disposal or superseding builds. Ordinary invalidation in Riverpod 3.2.1 preserves the notifier instance, although its build lifecycle is disposed/restarted; do not rely on the contrary comment currently in `discovery.dart` or on notifier identity alone to establish freshness.

Apply pending-state disabling to the shared banner's default `Retry` action as well as `Scan network`. An `AsyncLoading` carrying an error can currently select the discovery-error presentation; that does not make its action safe to enable. Use the shared user-scan flag and discovery loading state to disable the action independently of which message is rendered. Correct the misleading notifier-recreation comment when implementing the guard.

A suppressed tap is not queued and does not relabel the automatic scan as user-requested. Its existing speaker-health carry-forward semantics remain in effect; the user can request a fresh scan after that operation finishes. This is an explicit accepted limitation. The guard prevents overlapping user submissions and user scans starting over an already-running provider build. It does not cancel native work or prevent an automatic invalidation that starts after a user scan began from scheduling another scan. Rust serialization remains unchanged. Full coordination/coalescing across automatic and manual discovery belongs with the separate discovery-retry follow-up; do not claim this PR eliminates all back-to-back scans.

Room reachability is also cached while the stream is stopped: command-time health events use that same stream, so failed commands may not update `online`, and previously unreachable rooms may remain disabled. Existing direct command-error feedback still applies. User rescans retain their existing optimistic health-reset behavior. Once stream delivery resumes, previously stored health flags may reappear until fresh health observations arrive; stream recovery is not proof that those flags are current.

Home is the only new warning surface in this change. On compact layouts, pushed Room and Now Playing screens can cover it; returning Home reveals the persistent status. On wide layouts, the banner remains beside the Now Playing pane. No modal, snackbar, cross-route banner, or navigation refactor is included. This is an explicit MVP limitation.

Development limitation: after Dart hot restart, Rust may retain an installed wire and its taken receiver. The new isolate can observe a stopped subscription before startup discovery replaces that wire, followed by reconnecting until an event arrives. Accept this behavior; do not extend the FRB surface to distinguish hot restart. The no-wire startup criterion applies only when Rust's generation is zero, not to every Dart isolate startup.

Expose the banner text and action through normal accessible text/button semantics, allow wrapping at narrow widths and larger text scales, and preserve the existing minimum touch target.

## Implementation sequence and affected files

1. Add stream lifecycle observation and health state, with provider tests first. This establishes the generation and disposal contract before UI consumes it.
2. Integrate Home presentation and the existing rescan action, with the user-rescan guard and widget tests.
3. Validate topology-refresh interactions, update generated provider code, and synchronize current-system documentation when implementation is complete.

| Path | Expected work |
|---|---|
| `app/lib/src/state/events.dart` | Health model/provider, lifecycle observation, generation guards, scoped retry policy, diagnostics. |
| `app/lib/src/state/discovery.dart` | Guard duplicate user rediscovery while retaining loading/error/source semantics. |
| `app/lib/src/state/home_view_state.dart` | Derive stream-warning presentation and banner precedence. |
| `app/lib/src/ui/home/home_screen.dart` | Render cached content with stream warning. |
| `app/lib/src/ui/home/home_states.dart` | Reuse status banner; support the recovery action label and pending-state behavior. |
| `app/lib/showcase/entries.dart` and `app/lib/showcase/fixtures.dart` | Add stopped/reconnecting and partial-unreachable presentation fixtures; update exhaustive state handling where affected. |
| Corresponding `*.g.dart` files | Regenerate after provider changes. |
| `app/test/state/events_test.dart` | Lifecycle, generation, completion, retry, and disposal tests. |
| `app/test/state/household_provider_test.dart` | Cached/confirmed data survives stream failure; later events still reconcile state. |
| `app/test/state/home_view_state_test.dart` | Warning precedence and recovery transitions. |
| `app/test/discovery_provider_test.dart` | Duplicate user-rescan guard and failed/successful rescan behavior. |
| `app/test/topology_controller_test.dart` | Replacement and refresh-fallback interactions. |
| `app/test/ui/home/home_screen_test.dart` | Banner copy, action, cached content, compact/wide layout, accessibility. |
| `docs/ARCHITECTURE.md` and `README.md` | Document implemented stream health, explicit recovery, and Home-only notice scope together. |

Production edits to `household.dart`, `topology.dart`, and `main.dart` are not expected. Avoid changes there unless a failing acceptance test identifies a necessary integration fix within this scope.

## Acceptance criteria

1. With authoritative Rust generation zero there is no raw subscription, error diagnostic, or stopped-stream notice. A Dart hot restart with retained native state is not this case.
2. A current-generation error before the first DTO or after accumulated DTOs produces a stopped state while preserving cached and confirmed household values. Home shows the recovery notice when cached content exists and no higher-priority discovery presentation applies.
3. Unexpected completion before or after data produces the same recoverable stopped state. Error followed by completion retains the original diagnostic and logs once.
4. Repeated stream errors, provider reads, UI rebuilds, and unchanged-generation signals never cause a second subscription or initiate discovery through stream recovery, including after advancing fake time beyond all ten default retry delays. Isolate unrelated discovery retries in these tests; topology fallback tests must distinguish their existing scans from recovery actions.
5. A later DTO from a nonterminal errored subscription restores live status and reaches the household exactly once. Identical consecutive DTOs retain their existing delivery behavior.
6. A failed user scan itself retains cached rooms, the wire generation, and stopped status. If the stream was live before the failed scan, it remains subscribed. An independently successful automatic replacement may advance generation; the test must distinguish that event from the failed user attempt.
7. A successful user scan installs a fresh generation and subscribes once. The notice changes to reconnecting until the first current-generation DTO, then clears.
8. Equivalent-topology refresh, ordinary generation replacement, and old-stream completion before Dart publishes the new generation do not create a false failure notice.
9. Late data/error/done callbacks and deferred updates from old or disposed subscriptions cannot change the current generation's health.
10. Repeated recovery-action taps or overlapping user `rediscover()` calls trigger at most one in-flight user scan, including across rebuilds. A user tap during automatic loading/retry is suppressed without queuing or changing topology source. Test invalidation during a user scan: obsolete completion does not publish through a disposed/superseded lifecycle or release a newer operation's guard. Automatic work may still run under the documented scope limitation.
11. Stream failure does not itself change speaker reachability or disable otherwise available commands. Command success alone does not clear the notice. Stored room-health notices reappear when stream health recovers and remain subject to fresh observations or the existing user-scan reset; tests must not assume they are current.
12. Discovery loading/error/empty presentation takes precedence without discarding stream-health state. Cached-content stream notices take precedence over speaker-unreachable banners.
13. Home shows the specified notice and action at compact and wide widths without hiding cached content or overflowing at increased text scale. Returning from a compact detail route reveals a still-active warning.
14. A quiet newly installed stream remains connecting indefinitely without recovery-initiated extra scans or a false live assertion. Showcase entries cover stopped and reconnecting states. Synchronous factory failure publishes health without a provider-initialization assertion or dependency cycle.
15. During a pending automatic discovery retry, the existing error presentation may remain, but its shared `Retry` action is disabled. No suppressed user action changes the running automatic operation's topology source.

## Validation plan

Implementation verification (repeated on v0.6.5): `just check`, `just test` (269 Rust and 404 Flutter tests), and `just test-integration` passed on Windows. The stopped/reconnecting notices were inspected in the runnable showcase's phone and desktop previews. Compact Home at 1.5x text and the isolated banner at 2x text pass widget layout checks. Full desktop Home at 1.5x exposed an existing overflow in `now_playing_screen.dart`'s control row, outside this change. Live Windows startup discovered two rooms, but a Windows Firewall permission prompt blocked further hardware checks; no Android device was attached. Real-device rescan, interruption, and recovery acceptance remain pending.

The installed Flutter 3.44.1 tooling resolved different transitive test-package versions than the pre-existing committed lockfile during validation. That incidental lockfile rewrite was restored; this change does not update dependency versions. The test results above describe the local SDK-resolved environment, not enforcement of the original lockfile.

Use controllable stream controllers and existing stream-factory/generation-reader seams for deterministic provider tests. Inject both synchronous factory failure and asynchronous stream failure. Use controlled discovery futures to test in-flight rescans and generation ordering. Tests must exercise the real `ChangeEvents` implementation rather than overriding away the lifecycle behavior being tested.

For this documentation-only specification, validate relative links, referenced files, and consistency with current code and recipes. Application tests are implementation gates, not a claim made by this document.

For implementation:

- Run `just gen`, `just check`, and `just test` from the repository root.
- Run `just test-integration` on Windows for the existing real FRB/mock event-delivery regression coverage. Do not extend the FRB surface merely to inject this failure.
- Run `flutter run` from `app/` and verify compact/wide presentation. Use deterministic test fixtures for failure layouts; use hardware for real discovery and subscription recovery.
- Explicitly announce LAN checks. On Windows and Android, verify active playback updates, user rescan, failed scan, external regrouping, and recovery after sleep/network interruption. Record which failures were actually observed; loss of device connectivity alone does not prove the FRB stream emitted an error or closed.
- If Rust production changes become necessary, reassess the spec's Dart-only assumption before expanding scope; the existing Rust validation gates remain mandatory.

## Out of scope and rollback

Automatic recovery attempts, changes to Discovery's default retry budget, full automatic/manual scan coalescing, SDK subscription-failure detection, idle-device reachability detection, durable LAN state, new dependencies, protocol changes, toolchain upgrades, and warnings on every route are outside this change. Discovery retry and coordination work is recorded in [roadmap open items](../ROADMAP.md#discovery-retries-and-scan-coordination). A stream that remains open but stops receiving SDK notifications is not diagnosed by this work.

Rollback is a revert of the implementation PR, including generated files and documentation. There is no migration, persisted state, or configuration change. Reverting restores the prior silent-failure behavior.

This is a temporary milestone design document. At v0.7 close, fold lasting lifecycle/recovery decisions into `ARCHITECTURE.md`, forward discovery-retry work into `ROADMAP.md`, and protocol observations into `sonos-notes.md`, then delete this spec and remove incoming links. The new `docs/specs/` directory is not a permanent parallel source of architectural truth.

## Work sizing

One medium-sized PR. Most engineering effort is in lifecycle/race tests, followed by Home state integration; the banner itself is a small reuse of existing UI. Hardware validation is a separate elapsed-time dependency. A reliable hour estimate requires the first implementation pass over Riverpod's installed lifecycle behavior; no measured estimate is available from this read-only triage.
