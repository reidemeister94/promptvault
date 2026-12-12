# Contributing to promptvault

Thanks for your interest in contributing. Here is how to get started.

## Setup

```bash
git clone https://github.com/reidemeister94/promptvault.git
cd promptvault
uv tool install --editable .   # global "pv" pointing to your local source
make setup-dev-env             # installs dev deps + pre-commit hooks
```

> `uv tool install --editable .` creates an isolated virtualenv and symlinks `pv` / `pv-sync` to `~/.local/bin/`, so local edits take effect immediately. `pipx install --editable .` works the same way.

## Development Workflow

1. Create a branch: `git checkout -b my-feature`
2. Make your changes and add tests
3. Run the test suite: `pytest tests/ -v`
4. Check linting and formatting: `ruff check . && ruff format --check .`
5. Commit with a Conventional Commit message and open a pull request

## Guidelines

- **Zero runtime dependencies.** `promptvault` uses only the Python 3.10+ standard library. Do not add runtime dependencies.
- **Synthetic test data only.** Every feature and bug fix needs tests. Never read or write real `~/.claude/`, `~/.codex/`, or `~/.gemini/` directories during tests.
- **Keep it simple.** Read [AGENTS.md](AGENTS.md) and `.agents/rules/` before proposing structural changes.
- **Visual checks for UI edits.** Changes to fzf keybindings, layout, palette, or preview formatting must pass the visual E2E assertions in `.agents/rules/testing.md`.

## Running Tests

```bash
pytest tests/ -v               # full suite
pytest tests/test_sync.py -v   # single module
```

## Code Style

We use [Ruff](https://docs.astral.sh/ruff/) with a 100-character line limit. Pre-commit hooks enforce linting, formatting, and commit message style automatically.

## Finding Something to Work On

- Browse [open issues](https://github.com/reidemeister94/promptvault/issues) for bugs and feature requests.
- Open an issue first to discuss larger design changes before writing code.
