<p align="center">
  <img src="docs/design-system/brand/oto-mark-512.png" alt="oto logo" width="80" height="80" />
</p>

<h1 align="center">oto</h1>

<p align="center">
  <a href="LICENSE">
    <img src="https://img.shields.io/badge/License-MIT-yellow.svg" alt="License: MIT" />
  </a>
  <a href="https://github.com/Oszkar/oto/actions/workflows/ci.yml">
    <img src="https://img.shields.io/github/actions/workflow/status/Oszkar/oto/ci.yml?branch=main&label=CI" alt="CI" />
  </a>
  <a href="https://github.com/Oszkar/oto/releases/latest">
    <img src="https://img.shields.io/github/v/release/Oszkar/oto?label=release" alt="Release" />
  </a>
</p>

oto is a local Sonos controller for Windows and Android. It finds rooms on your home network and lets you control playback, volume, and speaker groups without signing in to a Sonos account or using the Sonos cloud API.

<p align="center">
  <a href="docs/screenshots/desktop.png"><img src="docs/screenshots/desktop.png" width="48%" alt="Desktop Home with room controls and Now Playing side by side" /></a>
  <a href="docs/screenshots/home.png"><img src="docs/screenshots/home.png" width="13.86%" alt="Phone Home with grouped and individual rooms" /></a>
  <a href="docs/screenshots/playing.png"><img src="docs/screenshots/playing.png" width="13.86%" alt="Now Playing in dark mode on a phone" /></a>
  <a href="docs/screenshots/group.png"><img src="docs/screenshots/group.png" width="13.86%" alt="Choosing rooms in the group editor on a phone" /></a>
</p>

## What you can do

- Play, pause, and skip to the previous or next track.
- See what's playing and follow track progress when the source provides it.
- Group rooms for synchronized playback or remove a room from a group.
- Adjust volume and mute individual rooms or entire groups.
- See playback, volume, and grouping changes made from other controllers.
- Choose a light, dark, or system theme on phone, tablet, and desktop.

oto doesn't browse music services, edit queues, or support seeking, shuffle, repeat, or EQ. To choose new music, start playback in another app, then control it from oto.

## Compatibility

oto supports **Windows (x64)** and **Android 15 or later (ARM64 or x86-64)**. It controls a single Sonos household on your local network.

[Hardware tests for v0.5](docs/evidence/v0.5-release/README.md) covered a Sonos Beam and a Sonos One. Other models may work, but coverage is limited.

## Try oto

oto is pre-1.0. This README describes `main`. See the [changelog](CHANGELOG.md) for what's in each release. Signed distribution packages are [planned](docs/ROADMAP.md).

- **Windows** - [Build from source](#build-from-source) on a Windows PC.
- **Android** - Build from source or download the `oto-debug-apk` artifact from a successful [build on main](https://github.com/Oszkar/oto/actions/workflows/build.yml?query=branch%3Amain). The workflow keeps each download for 14 days. Extract the archive and open `app-debug.apk` on your device.
- **Without speakers** - Follow the [build instructions](#build-from-source) through `just bootstrap`, then run `just showcase` to explore the screens with sample rooms and playback data.

Connect your phone or computer to the same local network as your speakers. oto scans automatically when it opens. Select a room or group on Home to control playback.

## Privacy and connectivity

oto discovers and controls speakers directly on your local network. It requires no account and sends no usage analytics. Album artwork can come from the internet when a speaker supplies an external image URL.

oto saves your theme, accent color, and Home layout on your device. On Windows, it also remembers the window size and position.

## Troubleshooting

**No rooms found?** Check that your network allows devices to communicate with each other. Guest Wi-Fi can block discovery. After reconnecting, select **Scan network** on Home.

**Rooms appear but updates are slow?** Speakers need to connect back to oto. On Android, try turning off mobile data and restarting oto. On some phones, the app can advertise the mobile address instead of the Wi-Fi address.

**Home says "Live updates stopped"?** On `main`, oto keeps the last known rooms visible if the update stream fails or closes. Select **Scan network** to reconnect. A quiet stream alone won't trigger this warning.

If you manage a firewall, limit any exceptions to oto on your private network.

| Purpose | Traffic |
| --- | --- |
| Discovery (SSDP) | oto sends UDP to `239.255.255.250:1900` on each eligible IPv4 interface and receives replies on the sending socket. |
| Speaker control (SOAP) | oto connects to TCP port `1400` on the speakers. |
| Live updates (GENA) | Speakers connect to oto's listener on a TCP port in the range `3400-3500`. |

See the [Sonos notes](docs/sonos-notes.md) for discovery limits, event delivery, and polling fallback.

## Build from source

Install [Flutter](https://docs.flutter.dev/get-started/install) at the version in [`.fvmrc`](.fvmrc), [rustup](https://rustup.rs/), and [just](https://github.com/casey/just). Make sure `flutter`, `dart`, `cargo`, and `just` are on your PATH. The repository [pins the Rust toolchain and targets](rust-toolchain.toml). On Windows, `just` also requires PowerShell 7 or later.

- **Windows desktop** - Install Visual Studio 2022 with the **Desktop development with C++** workload.
- **Android** - Install Java 21 and the Android SDK. Gradle selects the NDK version specified by Flutter. See [Android cross-builds](CONTRIBUTING.md#android-cross-builds).

From the repository root, with a Windows desktop or Android device available, run the following commands. If Flutter prompts for a device, select your target.

```sh
just bootstrap
just dev
```

For a debug build without launching the app, run `just build-win` or `just build-apk`. The Android APK is written to `app/build/app/outputs/flutter-apk/app-debug.apk`.

## Contributing

The Flutter UI uses Riverpod for state management and talks to Rust through generated `flutter_rust_bridge` bindings. Rust handles discovery, speaker control, and live updates.

Generated files are committed. Install the extra tools for regeneration, checks, and tests from the repository root.

```sh
cargo install flutter_rust_bridge_codegen --version 2.13.0 --locked
cargo install cargo-nextest cargo-deny --locked
```

| Command | When to run it |
| --- | --- |
| `just gen` | After changing [the Rust bridge API](native/src/api.rs) or an `@riverpod` provider. Commit the regenerated files. |
| `just check` | Check generated files, Rust formatting, Clippy, Flutter analysis, and dependency policy. |
| `just test` | Run Rust and Flutter tests without speakers. |
| `just test-integration` | Exercise the full Dart/Rust bridge on Windows with simulated speakers. |

See [Contributing](CONTRIBUTING.md) for hooks, CI, and pull requests. The [Makefile](Makefile) mirrors the [just recipes](justfile).

### Where to start in the code

- [Flutter app](app/lib/) - Screens, Riverpod state, and generated Dart bindings.
- [Rust bridge](native/src/) - Commands, events, and conversion between Rust and Dart types.
- [Rust crates](native/crates/) - Domain types in `core`, Sonos integration in `wire`, test fixtures in `mock`, and runtime state in `app`.
- [Cargokit](app/rust_builder/) - Builds the Rust library for Flutter. See [local patches](LOCAL_PATCHES.md) before upgrading.

The [architecture guide](docs/ARCHITECTURE.md) explains how commands and events flow through the app. The [design system](docs/design-system/README.md) covers UI components and the showcase.

## About

oto is a side project built primarily with AI coding agents. The name means "sound" in Japanese and is a palindrome, like Sonos.

Licensed under the [MIT License](LICENSE). oto is not affiliated with Sonos.
