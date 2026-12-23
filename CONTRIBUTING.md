---
type: guide
description: Build the native CLI, test with isolated histories and prepare a release.
---

# Contributing to PromptVault

Install rustup, a C compiler, Make and uv. The repository pins Rust, rustfmt and Clippy.
Install fzf 0.63 or newer for the full interactive test suite. Install bat to test Markdown styling.

```sh
make setup-dev-env
cargo run --locked -- --help
make check
make visual
```

`make setup-dev-env` installs cargo-deny, Commitizen and pre-commit, then installs Git hooks.
`make format` formats Rust and the two Python support scripts.
`make check` runs format checks, Clippy, Ruff, Rust tests and dependency policy checks.

## Verify a change

Use synthetic histories only. The [testing rules](.agents/rules/testing.md) explain how to isolate agent paths.

- Run `cargo test --locked --test contract` for CLI behavior, SQLite rows and generated Markdown.
- Check differences against the Python fixtures before updating expected output.
- Run `make visual` after changes to search or the terminal interface. It drives fzf in a pseudo-terminal using pexpect and pyte.
- For optional HTML coverage, install `cargo-llvm-cov` with `cargo install cargo-llvm-cov --locked`. Then run `make test-html-cov-report`.

Keep desktop integrations optional. Use Conventional Commits and describe the behavior change and checks in your pull request.

## Package and release

`uv build` produces a source archive and a platform wheel through maturin.
Each wheel must contain `pv`, `pv-sync`, `promptvault` and `promptvault-sync`.
Keep the aliases beside the main executable. Rebuild after Rust edits, including editable installs.

The package version comes from Cargo. Commitizen uses its Cargo provider and updates `VERSION`.
Check `Cargo.toml`, `Cargo.lock`, `VERSION` and the [changelog](CHANGELOG.md) together.
Verify the release build and installation before tagging the tested commit on `main`.

Tags use the version without a `v` prefix. A tag push triggers the [PyPI workflow](.github/workflows/publish.yml).
It builds platform wheels and a source archive. Check the published files and the GitHub release separately.
