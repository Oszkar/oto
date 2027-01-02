# Releasing

`oto` is pre-1.0 and follows [Semantic Versioning][semver]. While on `0.y.z` the public surface and behavior may change between any releases.

## Source of truth

`app/pubspec.yaml` `version:` is canonical - the Flutter app is the only shippable artifact. Format: `MAJOR.MINOR.PATCH+BUILD`, where `+BUILD` is the Android `versionCode` and is incremented on every release.

`native/Cargo.toml` `[workspace.package] version` is kept equal to the `MAJOR.MINOR.PATCH` by hand. The `native/crates/*` are `publish = false`, so this is cosmetic - there is intentionally no sync tooling and no separate `VERSION` file (a third place would only drift).

## Cutting a release

0. Review the [milestone acceptance criteria](docs/ROADMAP.md) and identify the checks required for the release.
1. Choose the version per SemVer. Pre-1.0: breaking changes bump MINOR.
2. Update `app/pubspec.yaml` including `+BUILD`. Set `native/Cargo.toml`’s workspace version and `AppInfo.version` in `app/lib/src/app_info.dart` to the same base version. Run `cargo check --workspace` from `native/` and include the workspace version changes in `native/Cargo.lock`. The [settings test](app/test/ui/settings/settings_screen_test.dart) checks `AppInfo.version` against the pubspec.
3. In `CHANGELOG.md`, rename `## [Unreleased]` to `## [X.Y.Z] - YYYY-MM-DD` and add a fresh empty `## [Unreleased]` above it. Update the compare-link footer too: repoint `[Unreleased]` at `compare/vX.Y.Z...HEAD` and add a `[X.Y.Z]: compare/<prev>...vX.Y.Z` line.
4. Update `docs/ROADMAP.md`'s milestone status when the release completes a listed milestone. Keep release-by-release detail in the changelog.
5. Commit as `chore: release vX.Y.Z`. Run `just check`, `just test`, and the Windows bridge tests on the versioned candidate. For v0.7, also validate both platform builds and complete the [real-speaker checks](CONTRIBUTING.md#testing-with-speakers) and manual scenarios in the roadmap. Merge through normal PR review.
   - Run the bridge tests with `just test-integration` on Windows or dispatch the [integration workflow](.github/workflows/integration-gate.yml) for the candidate branch. These tests use `MockWire`.
6. Tag the merge commit on `main`: `git tag -a vX.Y.Z -m "vX.Y.Z" && git push origin vX.Y.Z`.
7. Create the GitHub Release for that tag; use the CHANGELOG section as the release notes.

## Planned test distribution

The steps below describe the v0.8.0 plan. Today the [build workflow](.github/workflows/build.yml) uploads a debug APK for 14 days. Even the local Android release build currently uses [debug signing](app/android/app/build.gradle.kts). See the [roadmap](docs/ROADMAP.md#v08---test-distribution) for the acceptance criteria.

### Packages and signing

- **Android:** release-mode APK for the supported 64-bit ABIs, signed with a dedicated, stable test-distribution key. Use a separate application ID from future Play distribution so different signing identities do not conflict. Document the exact ID when implemented; test and future Play installs have separate local preferences. Existing debug installs are not promised an in-place migration.
- **Windows:** unsigned x64 portable release ZIP containing the executable, Flutter data, native libraries, and required redistributable runtime files. Verify extraction and launch on a clean Windows machine; document any prerequisites and the possible unrecognized-app warning. No installer is required for v0.8.0.
- **Metadata:** versioned asset filenames, SHA-256 checksums, source commit, workflow-run provenance, and concise install/upgrade instructions. Attach these to the GitHub Release; temporary Actions artifacts alone do not meet the persistence requirement.

The project owner approved creating the dedicated Android test key and storing it and its credentials in GitHub Actions secrets, with an independently secured backup. The key and credentials must never enter the repository, artifacts, or logs. Confirm backup custody before relying on the key for update continuity. Production/Play signing remains a separate future decision.

### Candidate workflow

1. Merge the versioned candidate through normal PR review, then create its annotated release tag on `main`.
2. Run the release workflow against that tag. Verify the tag matches the canonical app version, the Rust workspace version, and `AppInfo.version`; record the Android build number. Restrict signing secrets to trusted release execution, never PR builds.
3. Require successful validation for the candidate commit, including Windows FRB integration. Build the Android and Windows release packages from that same tag and attach them with checksums/provenance to a draft GitHub Release. Keep the mock-based debug integration gate: release builds deliberately disable its injection seam.
4. Install and validate those exact packages on Windows and Android, including real Sonos hardware acceptance. If a fix changes the candidate, produce and validate a new candidate with explicit provenance; do not substitute untested assets.
5. Publish the draft after acceptance, using the changelog section as release notes. Publication must not rebuild the packages. Keep published tags and assets immutable; ship corrections under a new version.

GitHub Release downloads are the v0.8.0 distribution channel. Google Play publishing is desired later, but is outside this milestone and does not require an approved Play account now. Production Android signing, Windows code signing, and Windows installers remain deferred.

[semver]: https://semver.org/spec/v2.0.0.html
