.PHONY: commitizen install-dev test-html-cov-report check clean install install-pipx install-release setup-dev-env test visual lint format package sync tree changelog fetch-tags bump bump-version-major bump-version-minor bump-version-patch push-tag

check: lint test
	cargo deny --locked check

test:
	cargo test --locked

visual:
	cargo build --locked
	sh tests/visual.sh

lint:
	cargo fmt --all --check
	rustfmt --edition 2024 --check src/alias.rs
	cargo clippy --locked --all-targets -- -D warnings
	uvx ruff check tests/visual_test.py promptvault/hook.py
	uvx ruff format --check tests/visual_test.py promptvault/hook.py

format:
	cargo fmt --all
	rustfmt --edition 2024 src/alias.rs
	uvx ruff format tests/visual_test.py promptvault/hook.py

clean:
	cargo clean --locked

commitizen:
	uv tool install commitizen

install-dev:
	cargo install cargo-deny --locked
	uv tool install pre-commit

test-html-cov-report:
	cargo llvm-cov --locked --html

setup-dev-env: install-dev commitizen
	pre-commit install --hook-type pre-commit --hook-type commit-msg

install:
	cargo install --locked --path .

install-pipx:
	pipx install .

install-release:
	uv tool install promptvault-py

package:
	uv build

tree:
	tree src

sync:
	cargo run --locked --release -- sync

fetch-tags:
	git fetch --tags

changelog:
	uvx --from commitizen cz changelog --unreleased-version v$(shell cat VERSION)

bump: fetch-tags
	uvx --from commitizen cz bump

bump-version-major bump-version-minor bump-version-patch: fetch-tags
	uvx --from commitizen cz bump --increment $(shell echo $(@:bump-version-%=%) | tr a-z A-Z)

push-tag: fetch-tags
	git push --follow-tags origin main
	@TAG=$$(cat VERSION); \
	PREV=$$(git tag --sort=-v:refname | sed -n "/$${TAG}/{ n; p; q; }"); \
	if [ -n "$$PREV" ]; then \
		NOTES=$$(git log --pretty=format:'- %s' $$PREV..$$TAG | grep -v '^- bump:'); \
	else \
		NOTES=$$(git log --pretty=format:'- %s' $$TAG | grep -v '^- bump:'); \
	fi; \
	gh release create $$TAG --title "v$$TAG" --notes "$$NOTES" --latest
