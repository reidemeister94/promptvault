# Contributing to PromptVault

Install rustup, a C compiler, cargo-deny and uv. The repository pins Rust, rustfmt and Clippy.
Install fzf and bat for the interactive checks.

```sh
make setup-dev-env
make check
make visual
uv build
```

Use `cargo run --locked -- --help` to check the command line.
Use `cargo test --locked --test contract` for the CLI tests.
Run `make format` before committing a change.
Optional HTML coverage uses `cargo install cargo-llvm-cov --locked` and `make test-html-cov-report`.

The released executable bundles SQLite with FTS5. Keep optional desktop and terminal programs optional.
The original Python hook path only forwards to the native command.
The PTY test harness uses pexpect and pyte through uv.

Tests must isolate HOME, USERPROFILE and all agent paths. Only synthetic history belongs in the repository.
The fixtures in `tests/fixtures` record the original CLI output, prompt rows and Markdown.
Investigate differences before updating any expected output. Keep the four binary names in each wheel.

Use Conventional Commits. Describe behavior changes and the checks you ran in your pull request.
