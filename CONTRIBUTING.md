# Contributing to CopyWiz

Thanks for helping improve CopyWiz, the Wiz suite's command-line file copier and C library.

## Reporting bugs and ideas

- Search [existing issues](https://github.com/BatchRouter/CopyWiz/issues) first.
- Use the **Bug report** or **Feature request** form, and include your OS, architecture and version (cwz --version).
- Report security problems privately, as described in [SECURITY.md](SECURITY.md).

## Making changes

1. Fork the repository and start a branch from `dev`, the integration branch. `main` holds stable releases.
2. Keep each pull request to one change, and describe what it changes and how you tested it.
3. Run the project's checks before opening the pull request. For the Rust projects these are `cargo fmt --all -- --check`, `cargo clippy --locked --workspace --all-targets -- -D warnings` and `cargo test --locked --workspace --all-targets`.
4. Open the pull request against `dev`. CI must pass, and a maintainer reviews it.

Contributions are licensed under the repository's license. The [shared Wiz guidelines](https://github.com/BatchRouter/CoreWiz/tree/dev/AI/instructions) describe design, development and release conventions across the suite.

By taking part, you agree to follow the [code of conduct](CODE_OF_CONDUCT.md).

## Checking large-file progress

Run `cargo test --locked -p copywiz-core large_file_reports_bytes_during_copy` for the first positive byte report and `cargo test --locked -p copywiz-core --test roundtrip a_big_file_reports_totals` for the paused and completed totals. A polling thread can miss every intermediate value on a fast copy. The first test records the step inside the meter in test builds only. Windows chooses the callback size for its own copy operation.
