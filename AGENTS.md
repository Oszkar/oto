# AGENTS.md - Operational Contract

Repo: `Oszkar/oto` | Branch: `main` Agents: Claude Code, Copilot (PR review), Codex, and any other coding agent.

## 0. Prime Rule: Clarify Before Acting

If requirements are ambiguous, incomplete, or conflicting:

1. Stop.
2. Ask targeted questions.
3. Propose 1–3 concrete interpretations.
4. Wait for confirmation, **OR** proceed with the assumption stated explicitly - depending on impact.

**Calibration:**

- High-impact / hard-to-reverse (`oto-core` types, the `Wire` trait, the FRB command/event surface, the `sonos-api` pin, the own-SSDP / discovery logic, milestone boundaries) → **wait**.
- Low-impact / reversible (clippy fix, unit test, doc reword, non-breaking refactor inside one module) → **state the assumption and proceed**.
- When in doubt, wait.

## 1. System Context

oto = a fast, local-first Sonos controller for Windows and Android, without the bloat of the official app. Flutter UI over a Rust core, bridged with `flutter_rust_bridge` (FRB) v2; discovery / SOAP via the `sonos-api` crate (from the [`tatimblin/sonos-sdk`](https://github.com/tatimblin/sonos-sdk) family) plus oto's own multi-NIC SSDP; v0.4 live events use the same SDK family's reactive state/event layer.

This is a **side project**. Optimize for usefulness, low maintenance, tight scope. Don't over-engineer for scale or a team.

Out of scope: cloud, Sonos accounts, the Sonos cloud API, multi-household.

Authoritative docs: `docs/ARCHITECTURE.md` (system design - today's structure), `docs/ROADMAP.md` (milestone status + forward plan + project-bound open items), `docs/sonos-notes.md` (Sonos protocol / SDK durable reference), `README.md` (project entry point), `RELEASING.md` (versioning).

## 2. Engineering Principles

Apply at all times:

- **YAGNI** - no speculative abstractions; don't add a crate/layer/feature because it "might be useful."
- **KISS** - simplest viable implementation.
- **DRY** - domain logic lives once (`oto-core`); the `sonos-api` adapter lives once (`oto-wire`).
- **PoLP** - least privilege; one crate owns each external surface (§4).
- **Local-first** - core logic has no network/async/third-party deps; nothing reaches the LAN except the wire layer.
- **MVP bias** - solo dev; ship the milestone, record tech debt as `// TODO(vX.Y):`, don't gold-plate.

Correctness > Cleverness · Simplicity > Flexibility · Precision > Agreeability

### 2.1 Conventions

| Concern             | Convention                                                                                                                                                                                                                                                                                                                                                                                                               |
| ------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Rust edition / MSRV | 2024 / 1.99.1 (workspace `Cargo.toml`); CI pins toolchain `1.99.1`                                                                                                                                                                                                                                                                                                                                                         |
| Workspace           | one Cargo workspace at `native/`; root `oto_native` cdylib + `crates/{core,wire,mock,app}`; shared deps via `[workspace.dependencies]`                                                                                                                                                                                                                                                                                   |
| `oto-core`          | pure: no networking/async/third-party deps; typed newtypes; manual `Error` enum (no `thiserror`); `#![deny(unsafe_code)]`                                                                                                                                                                                                                                                                                                |
| `sonos-api`         | pinned **`=0.15.3`** (exact), aligned with the reactive SDK crates and resolved from crates.io. Direct UPnP SOAP (ZoneGroupTopology / AVTransport / RenderingControl); no `SonosSystem`. SDK 0.8 retired the native-TLS fork (see `LOCAL_PATCHES.md` #2). Don't bump without re-checking SOAP, event delivery, and the hardware acceptance gate. Keep oto's bounded, validated SSDP until upstream validates responses and caps candidates the same way. |
| FRB surface         | `native/src/api.rs` is the bridge surface (delegates inward, exposes commands and streams events); Rust command functions return `Result`, FRB runs blocking commands off the UI isolate and exposes them to Dart as `Future`s, and events use a `Stream` (v0.4; SDK reactive event path per ARCHITECTURE / sonos-notes). Extending the surface needs an ARCHITECTURE.md update first                                                                                         |
| Frontend            | Flutter + Riverpod 3 (codegen); providers in `app/lib/src/state/` via `@riverpod`, consumed from `ConsumerWidget`. `app/pubspec.yaml` `version:` is the canonical project version                                                                                                                                                                                                                                        |
| Generated source    | FRB bindings (`app/lib/src/rust/`, `native/src/frb_generated*`) and `*.g.dart` are committed; regenerate with `just gen` after editing `native/src/api.rs` or any `@riverpod` provider                                                                                                                                                                                                                                   |
| Lint floor          | `just check` (gen-check + fmt + clippy `-D warnings` + flutter analyze + cargo deny) and `just test` (cargo-nextest + flutter test) pass                                                                                                                                                                                                                                                                                 |
| Android             | minSdk 35, 64-bit only (cargokit locally patched - `LOCAL_PATCHES.md`), Java 21                                                                                                                                                                                                                                                                                                                                          |

## 3. Non-Negotiables

**LAN politeness.** The only thing being rate-limited is _us_ against the user's Sonos devices on a home network. `sonos-api` owns SOAP; don't add aggressive polling on top. SSDP discovery is bounded and interface-scoped (§4 / [`tatimblin/sonos-sdk#76`](https://github.com/tatimblin/sonos-sdk/issues/76)).

**Errors & logging.** `oto-core` stays deps-free: manual `Error` enum, no `thiserror`, no `unwrap()` outside tests. `oto-wire`/`oto-app` may use `anyhow` at boundaries and `tracing` for logs (never `log`; never one-line-per-event at info). Discovery / `sonos-api` SOAP failures are retryable, not fatal.

**Legal.** oto controls the user's own Sonos devices on their LAN via UPnP. Not affiliated with Sonos. Local-only - no cloud, account, or scraping. If a device is unreachable, degrade gracefully; never circumvent device controls.

## 4. Repo Map

```
oto/
├── README.md  CONTRIBUTING.md  RELEASING.md  CHANGELOG.md  LICENSE(MIT)
├── justfile / Makefile          mirrored dev recipes
├── docs/ARCHITECTURE.md         system design (today)
├── docs/ROADMAP.md              milestone status + forward plan
├── docs/sonos-notes.md          Sonos protocol / SDK durable reference
├── app/                         Flutter app (Android + Windows)
│   ├── lib/  lib/src/state/  lib/src/rust/(generated)
│   ├── rust_builder/            Cargokit shim (patched; LOCAL_PATCHES.md)
│   └── pubspec.yaml             canonical version
├── native/                      Rust workspace
│   ├── Cargo.toml               workspace root + oto_native cdylib (FRB)
│   ├── src/api.rs               FRB surface - thin, delegate inward
│   └── crates/{core,wire,mock,app}
└── .github/workflows/           ci.yml + build.yml
```

`oto-app` owns runtime state, command routing, the event-fed cache, and wire replacement. `oto-wire` owns discovery, SOAP, and SDK event subscriptions. Current lifecycle and state ownership are documented in [ARCHITECTURE.md](docs/ARCHITECTURE.md); release history belongs in [CHANGELOG.md](CHANGELOG.md).

### Architectural boundaries - agents must respect

1. **`oto-core` is pure.** Domain types only; no networking/async/deps. Other crates depend inward on it; it depends on nothing.
2. **`oto-wire` is the only crate that touches Sonos SDK / network integration crates.** Sole direct `sonos-api` integration point: runs its own multi-interface SSDP and reads topology / playback / state via direct `sonos-api` SOAP (ZoneGroupTopology / AVTransport / RenderingControl). Live events terminate in `oto-wire` via the SDK reactive state/event layer - **never** `SonosSystem` (the umbrella was dropped at v0.3). Upstream has since fixed per-interface probing ([#76](https://github.com/tatimblin/sonos-sdk/issues/76)), multicast egress, and the receive deadline; oto keeps its own for response validation and limits on candidate hosts and topology attempts.
3. **`oto-mock` is the test `Wire` impl** - deterministic fixtures, no network, `#![deny(unsafe_code)]`; integration tests run without real Sonos.
4. **`oto-app` is the sole owner of runtime state**; SDK / `sonos-api` types are translated to `oto_core` types before crossing inward.
5. **`oto_native` is glue only.** No business logic in `native/src/api.rs`; it delegates inward. Rust command functions return `Result`, Dart receives `Future`s, and events use a `Stream`.
6. **Frontend talks to the backend only via the FRB command/event surface.** Adding a command/event needs an ARCHITECTURE.md update first.

## 5. Quick Start for Agents

Every task: (1) identify the crate/layer; (2) list invariants affected (§4 boundary, §2.1 convention); (3) smallest safe diff at the root cause; (4) validate (§6); (5) ambiguous → ask early. Avoid drive-by refactors. Use the context7 or dart-mcp-server MCP to verify FRB / sonos-api / Riverpod APIs rather than guessing.

Local dev (agents that can run commands), from the repo root:

```
just gen        # regen FRB + Riverpod codegen (after api.rs / @riverpod)
just check      # gen-check + fmt + clippy -D warnings + flutter analyze + cargo deny
just test       # cargo-nextest + flutter test
just build-win  # debug Windows desktop
just build-apk  # debug Android APK
```

Network-dependent code can be validated from an agent shell on a LAN with 4 Sonos devices. State explicitly when running network-dependent experiments or checks. Hardware-gated tests live under `native/crates/wire/tests/live_*.rs` behind the `live-tests` Cargo feature (and `#[ignore]` belt-and-braces); run via `cargo nextest run -p oto-wire --features live-tests --run-ignored ignored-only`. They all drive the same physical speakers, so they are pinned to the `lan` test group (`native/.config/nextest.toml`, `max-threads = 1`) and never run concurrently; nextest's one-process-per-test model means an in-process mutex cannot do this.

### Code lookup with gbrain (optional, local)

If the `gbrain` CLI is installed and this repo is indexed, use it where it beats grep:

- What calls this, or what would a change affect: `gbrain code-callers <symbol>` / `gbrain code-callees <symbol>`
- Finding code when you don't know its name: `gbrain search "<terms>"`
- Why something was designed this way: `gbrain search "<terms>"` (the docs are indexed too)

Use grep for exact strings, regex and file globs. Use the CLI for call-graph lookups; the MCP versions can be blocked for agents. `.gbrain-source` selects this repo's index; a worktree without that file needs `--source <id>` (see `gbrain sources list`). The index can lag or reflect another branch, so confirm against the actual files before editing. If gbrain is unavailable, carry on without it.

## 6. Validation Matrix

Before claiming work is done:

| Change touches                                  | Required gates                                                                       |
| ----------------------------------------------- | ------------------------------------------------------------------------------------ |
| any `native/**/*.rs`                            | `just check` + `just test` (gen-check + cargo-deny are folded into `check`)          |
| `native/src/api.rs` or any `@riverpod` provider | `just gen` then `just check` (gen-check covers `verify_generated.dart`; CI enforces) |
| `app/lib/**`                                    | `just check` + `flutter test`; UI verified manually in `flutter run` (from `app/`)   |
| workspace `Cargo.toml`                          | `cargo check --workspace` then `just check` (deny is part of `check`)                |
| `.github/workflows/*`                           | YAML lints clean                                                                     |
| `*.md`                                          | internal links resolve; facts still match the code/justfile                          |

`clippy -D warnings` is strict; no `#[allow]` without a documented reason in a comment above it. If you cannot run a gate, state the exact command and ask for output - do not claim done.

## 7. Change Control

**Ask before:** changing `oto-core` types, the `Wire` trait, the FRB surface, the `sonos-api` pin, adding a crate dependency, cross-crate refactors, milestone-boundary changes, introducing any secret surface.

**Document:** assumptions, trade-offs, and load-bearing tech debt as `// TODO(vX.Y):` with the eventual fix in one line.

**Branch & PR:** `main` is protected. Branches `feat/... fix/... docs/... chore/...`, one PR per branch, squash-merge, conventional commit messages. `--force-with-lease` OK on feature branches; `--force` is not. Never `--no-verify` / skip signing - fix the hook. PRs go through review before merge.

**Doc sync:** if you change architecture, update `docs/ARCHITECTURE.md` (source of truth for design) and `README.md` together - drift between them is the most likely doc bug.

## 8. Communication and Misc.

- Be concise; short bullets, concrete next steps.
- Ask targeted questions early; present 1–3 options with trade-offs.
- Push back on security risk, architectural violations, over-engineering.
- Correct first, agreeable second. No busywork docs/status files unless asked.
- Persist until done or genuinely blocked; if blocked, say what you tried and what you need.
- DO NOT use the em-dash Unicode character (U+2014), use regular hyphens (-) instead including in code, PR descriptions, everywhere.
- DO NOT use the ellipsis Unicode character at the end of sentences, use three periods (...) instead.
- Avoid exposing project management jargon, task IDs, etc. into commit messages, PR titles, and publicly facing content (UI, changelog, etc.)
- Soft wrapping is highly desired in markdown.
