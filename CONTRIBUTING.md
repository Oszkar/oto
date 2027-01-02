# Contributing to oto

Start with the [build instructions](README.md#build-from-source) and [contributor tools](README.md#contributing). Run `just` recipes from the repository root.

## Development workflow

The repo uses `just` (preferred) or `make`. Common loop:

```bash
just gen        # regenerate FRB + Riverpod source after editing native/src/api.rs
                # or any @riverpod-annotated Dart
just check      # gen-check + cargo fmt + clippy + flutter analyze + cargo deny
just test       # cargo nextest + flutter test
```

On Ubuntu, install `libgtk-3-dev`, `libx11-dev`, and `libxi-dev` before running Flutter tests. The window manager compiles its native Linux library on the test host.

The repository tracks generated bindings in `app/lib/src/rust/` and `native/src/frb_generated*`, along with Dart `*.g.dart` files. Run `just gen` after changing the bridge API or a Riverpod provider. Commit the generated changes with their inputs.

To enable local checks, install Lefthook and run `just install-hooks`. The [hook configuration](lefthook.yml) checks generated files and Rust formatting for relevant changes, validates commit messages, and runs Clippy and Rust tests before a push.

### Testing without speakers

`just test` runs Rust and Flutter tests without contacting speakers. Use `just showcase` for interactive UI work. On Windows, `just test-integration` loads the real Rust bridge with simulated speakers. The [integration workflow](.github/workflows/integration-gate.yml) runs on demand and on PRs that change the workflow itself.

### Testing with speakers

The opt-in tests can change playback, grouping, and volume on real speakers. One test sets group volume to 40. Run them only when interruptions are acceptable. From `native/`, use the following command so the [LAN test group](native/.config/nextest.toml) runs one test at a time.

```sh
cargo nextest run -p oto-wire --features live-tests --run-ignored ignored-only
```

CI compiles these tests with Clippy. Hardware acceptance is a separate [release step](RELEASING.md#cutting-a-release).

## Android cross-builds

`just build-apk` builds natively on Windows, Linux, or macOS - no WSL required.

The resolved SDK graph has no OpenSSL/native-TLS build requirement. The retired workaround is recorded in [Local patches](LOCAL_PATCHES.md#2-retired-sonos-sdk-tls-fork); Perl and WSL are not prerequisites.

Use Java 21, Android SDK platform 36, and build-tools 36. Gradle selects the NDK via `flutter.ndkVersion`. The [build workflow](.github/workflows/build.yml) checks that the APK packages only `arm64-v8a` and `x86_64`, with `liboto_native.so` present for both. CI also uses `cargo-ndk` for a separate Rust-only cross-build.

## Version pin policy

Toolchain and tooling versions are pinned in multiple files. Dependabot covers most of them; a few require coordinated manual updates.

### Pinned in workflows (Dependabot updates these)

- `dtolnay/rust-toolchain@<version>` - deliberately ignored by Dependabot;
  update every workflow reference together with the manual pins below.
- `subosito/flutter-action@vN` - major action version, automatic.
- All other `uses:` action refs.

### Manual bump required (Dependabot doesn't see these)

When updating Rust, change every workflow reference and these pins **in the same PR**:

- `rust-toolchain.toml` - `channel = "X.Y.Z"`
- `native/Cargo.toml` - `rust-version = "X.Y.Z"` under `[workspace.package]`

The current toolchain and minimum supported Rust version are 1.99.1, including
the patch release's linker fix. The pinned Sonos SDK family requires at least 1.98.
Cargokit resolves the same repository pin for Flutter builds; its local patches
and regression check are documented in [Local patches](LOCAL_PATCHES.md#4-cargokit-rust-toolchain-selection).

For Flutter, no Dependabot coverage exists. `.fvmrc` at the repo root is the canonical Flutter version - the CI workflows read it (the `Read Flutter version` steps in the workflows), so bumping `.fvmrc` (`{"flutter": "X.Y.Z"}`) propagates automatically.

Other inline pins to grep for when a coordinated bump is needed:

- `cargo install flutter_rust_bridge_codegen --version X.Y.Z` in the README and the `ci.yml` and `build.yml` workflows.
- `flutter_rust_bridge = "=X.Y.Z"` in `native/Cargo.toml` and `flutter_rust_bridge: X.Y.Z` in `app/pubspec.yaml`

The FRB codegen version and FRB crate version **must** stay aligned, or generated source will drift.

### Cargo/pub dependencies

[Dependabot](.github/dependabot.yml) checks the Rust workspace, Flutter app, and GitHub Actions weekly. It checks `app/rust_builder/` monthly. The Sonos crates and Dart generators have dedicated groups. Upgrade FRB on both sides of the bridge together with its CLI. Keep `quick-xml` aligned with the Sonos SDK.

The [auto-merge workflow](.github/workflows/dependabot-auto-merge.yml) allows patches and minor updates to direct development dependencies after required checks pass. It excludes updates involving `sonos-*`, `quick-xml`, `ureq`, or `flutter_rust_bridge`. For grouped PRs the highest version bump applies to the whole group.

## Branch protection

`main` is protected by the `main-protect` ruleset (**Settings → Rules → Rulesets**, not the older Settings → Branches protection - `gh api .../branches/main/protection` reports "not protected"). Four checks are required: `Generated source freshness`, `Rust (lint + test)`, `Rust (supply-chain)`, and `Flutter (analyze + test)`. Check the live ruleset when changing merge policy; workflow definitions alone do not establish which checks are required.

`Android cross-compile (oto_native)` runs on every PR but is **not** in the required set, so it does not block a merge on its own.

The `build` workflow's `Debug APK` job also runs on PRs that touch Android-relevant paths (see its `pull_request` trigger), but is **not** a required check - it is informational for now. Promote it to required once it has a track record of staying green.

## Commit messages

Conventional Commits, lowercase scope when relevant. Enforced locally by the lefthook `commit-msg` hook and in CI on PR titles (`.github/workflows/pr-title.yml`); allowed types: feat, fix, chore, docs, style, refactor, perf, test, build, ci, revert.

```
chore(app): polish scaffolding, target Android 15+ (64-bit only)
feat(wire): add SSDP discovery loop
fix(android): release multicast lock after discovery fails
```

Keep the subject under ~72 chars and let the body explain _why_.

## Pull requests

- Run `just check` and `just test` locally before opening.
- Generated source must be regenerated and committed if any input changed.
- CI runs five jobs in parallel (`generated`, `rust`, `deny`, `android-rust`, `flutter`). Four of them block the merge - `android-rust` is informational (see [Branch protection](#branch-protection)). PRs touching Android-relevant paths additionally build the debug APK (~8 min, also not required).
