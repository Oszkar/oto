# oto Flutter app

The UI and Riverpod state live in `lib/src/`; `lib/src/rust/` contains committed FRB bindings. `rust_builder/` compiles the Rust workspace as part of a Flutter build.

Follow the [build instructions](../README.md#build-from-source) to run oto, or use `just showcase` to explore the [design system](../docs/design-system/README.md) without speakers. Run `flutter` commands from this directory and `just` recipes from the repository root. See [Contributing](../CONTRIBUTING.md) for code generation and tests.
