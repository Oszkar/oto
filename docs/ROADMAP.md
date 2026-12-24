# Roadmap

Milestone status and forward scope. [Architecture](ARCHITECTURE.md) describes the current system; [Sonos notes](sonos-notes.md) preserves protocol constraints; [Changelog](../CHANGELOG.md) owns release history. The status below describes releases, not every change already on `main`.

## Current status

| Version | Status | What |
|---|---|---|
| v0.1.0 | released | Foundation + LAN identity-only discovery |
| v0.2.0 | released | Playback control + one-shot state read (group-of-one) |
| v0.3.0 | released | Real ZoneGroupTopology grouping - multi-room, coordinator election, bonded satellites folded |
| v0.4.0 | released | Live **property** events (GENA) - Rust → Dart event stream for volume / mute / transport / track |
| v0.5.0 | released | **Hardening before UI** - topology events, SubscriptionError surfacing, Android `MulticastLock`, model repopulate (group form/break → v0.5.1) |
| v0.5.1 | released | **Group operations** - form/break, group volume/mute (commands + read/event), fast topology refresh after a regroup (no SSDP re-discovery) |
| v0.6.0 | released | **UI: foundation + Home + Now Playing** - theming, source-model state architecture, adaptive shell, persistence |
| v0.6.1 | released | **UI: room management** - group editor + room detail |
| v0.6.2 | released | **UI: settings + states** - settings plus a Home presentation state model |
| v0.6.3 | released | **UI: responsive** - tablet master-detail, desktop three-pane |
| v0.6.4 | released | **UI: mute + honest failure** - mute controls, command-failure surfacing, recovery from unreachable state |
| v0.6.5 | released | Bounded discovery, command and UI fixes, and Sonos SDK 0.11.2 |
| v0.7.0 | planned | **Reliability** - live-update recovery, Sonos SDK upgrade, slow Android updates, limited discovery retries |
| v0.8.0 | planned | **Test distribution** - signed Android APK and Windows ZIP as persistent downloads |
| v1.0   | future | Stable - externally tested, packaged |

## v0.7 - Reliability

Make the existing features dependable, keeping the current core types, `Wire` trait, and FRB surface:

1. **Recover from stopped live updates.** On `main`, not yet released. When the event stream fails, Home keeps cached rooms, says that live updates stopped, and offers a network scan. See [Live events](ARCHITECTURE.md#live-events).
2. **[Upgrade the Sonos SDK](https://github.com/Oszkar/oto/issues/195).** Move to 0.15.3, with event setup and teardown on its new subscription API and its structured errors in place of text matching. oto keeps its own SSDP discovery, which still has safeguards the SDK lacks. Fresh SSDP replies now clear the [unreachable-host memo](sonos-notes.md#error-mapping---apierror--wireerror) before topology requests.
3. **[Investigate slow Android updates](https://github.com/Oszkar/oto/issues/172).** Compare startup and update timings before and after the SDK upgrade. Close the issue only if the measurements support it.
4. **Limit automatic discovery retries.** See [Discovery retries and scan coordination](#discovery-retries-and-scan-coordination).
5. **Finish targeted cleanup.** Keep the debug FRB mock-injection seam required by the Windows integration gate and correct its stale removal TODO. Reassess the XML advisory exceptions: matching a reply to its sender does not authenticate a LAN peer. Defer exact multi-monitor bounds unless real use establishes a need for the additional dependency.

### v0.7 acceptance

- `just check`, `just test`, Windows FRB integration, and both platform builds pass for the release commit.
- On real speakers, Windows and Android cover discovery, active playback, rapid volume and mute commands, external regrouping, network loss and recovery, resume after sleep, and subscription renewal. With SDK 0.15.2, Windows passed external regrouping, resume after sleep, subscription renewal and a 40-second network drop on 2026-12-23. The other checks still need a run on the release build.
- Discovery is checked on a non-default LAN interface.

## v0.8 - Test distribution

Make release builds that testers can download and keep:

1. **Provide persistent test downloads.** Attach a signed release-mode Android APK and an unsigned Windows x64 portable ZIP to a draft GitHub Release, with checksums, build provenance, and installation instructions. Packaging, signing, and the candidate workflow are specified in [Releasing](../RELEASING.md#planned-test-distribution).
2. **Build Windows in CI.** The release workflow needs a Windows build, which should also settle [the open request for a Windows build job](https://github.com/Oszkar/oto/issues/125).
3. **Dogfood the final candidate.** Use the packaged builds on Windows and Android, including desktop resizing, and fix reproducible issues in existing functionality.

### v0.8 acceptance

- All v0.7 checks pass again for the final tagged candidate. Record the tested commit and workflow runs.
- Install and smoke-test the exact APK and complete Windows ZIP intended for publication. Confirm Android upgrade continuity between builds signed with the test key, and Windows launch on a clean machine without development tooling.
- Publish the already-tested draft assets without rebuilding.

### Outside this milestone

Google Play publishing, production Android signing, Windows installers and code signing, and new playback features. Google Play is a future distribution preference; an approved Play account is not a prerequisite for test downloads.

The coordinated [Flutter/Riverpod/FRB toolchain upgrade](https://github.com/Oszkar/oto/issues/168) is separate work, planned between v0.7 and v0.8.

## v1.0 - Stable

Externally tested and packaged for signed Android and Windows distribution. After v1.0, the intended scope is maintenance: bug fixes and security updates, without new milestone-scale features.

## Project-bound open items

### Discovery retries and scan coordination

When automatic discovery fails, Riverpod 3.2.1 retries it up to ten times by default, and each attempt can perform a full SSDP scan. User scans do not use that retry path, and event-stream recovery does not change it. Set an explicit retry budget suited to a home network, distinguish pending retries from final failures in Home, and coordinate automatic rebuilds with user scans so they do not become back-to-back scans. These findings come from reading the source, not from measured traffic.

### Speaker health

Command failures reveal network unreachability, not power state. The UI uses "Unreachable" and offers rescanning. A speaker that goes silent while idle may remain apparently healthy until a command fails.

Revisit only if real use shows that command-time health is insufficient. Possible post-1.0 fixes are SDK subscription-failure reporting, a tracing adapter (brittle if tied to log strings), or a bounded heartbeat/last-NOTIFY check (additional traffic and false-positive risk). None can infer power state from silence alone.

### Live-update delivery

On Android with mobile data enabled, the SDK can advertise a callback address the speakers cannot reach, leaving oto on delayed polling. The fix belongs upstream: select the callback address from the interface on the speaker's subnet. SDK 0.15.3 starts polling sooner while the [callback address issue](https://github.com/tatimblin/sonos-sdk/issues/239) remains open. A narrow handoff race also remains: a stream requested for one wire can take the receiver of a wire installed moments later, whose own subscription then fails and shows the stopped notice until another scan. Fixing it requires the bridge subscription to name the generation it may consume. Also investigate irregular event delivery and the temporary false playing state after an external regroup. Radio ads can show a long raw URL as the track title. Protocol observations are in [Sonos notes](sonos-notes.md#sdk-polling-and-renewal).

### Upstream SSDP safeguards

SDK 0.15.3 has explicit multicast egress and a receive deadline. It does not validate the response status and `ST`, match `LOCATION` to the responder, or cap candidates and topology requests, as oto does. Offering those checks upstream and validating a non-default LAN interface remain useful follow-ups. Replace oto's implementation only after equivalent behavior and hardware validation; see [SSDP discovery](sonos-notes.md#ssdp-discovery).

### IPv6 SSDP coverage

Discovery currently enumerates IPv4 interfaces only. Revisit IPv6 when a real IPv6-only or broken-IPv4 setup needs it, or when upstream discovery work requires a dual-stack design.
