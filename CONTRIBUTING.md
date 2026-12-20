# Contributing to Sky

Thank you for your interest in Sky. The repository is private for now and will open up with the release chapter of the [roadmap](docs/ROADMAP.md). These rules apply to everyone, human or AI agent, from the start. AI coding agents should also read [AGENTS.md](AGENTS.md).

By participating you agree to follow the [Code of Conduct](CODE_OF_CONDUCT.md). Report security problems as described in [SECURITY.md](SECURITY.md), not in public issues.

## Ground rules

- **English** for code, comments, commit messages, issues and documentation.
- **No copied code.** Write original code. Do not paste code, text or assets from other projects. Dependencies must have licences compatible with MIT.
- **No fake features.** A feature is marked *Done* only after it has been run and verified. Planned things are labelled *Planned*.
- **Privacy by default.** No telemetry, no accounts, no automatic fallback from a local to a cloud model, no data leaving the machine without explicit user consent.
- **Rust owns the network.** The WebView has no network access. See [ADR 0003](docs/adr/0003-backend-owns-network.md).
- **Tests with behaviour.** New behaviour comes with tests; providers get HTTP-level mock tests.

## Getting set up

Prerequisites, platform dependencies and run instructions are in the [README](README.md#getting-started).

```sh
cd apps/desktop
npm ci
npm run build          # the Tauri shell embeds apps/desktop/dist
cd ../..
cargo test --workspace
cd apps/desktop && npm test
```

## Before you open a pull request

Run the checks listed in [docs/TESTING.md](docs/TESTING.md):

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd apps/desktop && npm run typecheck && npm run lint && npm test && npm run build
```

Then:

1. Keep the change focused; do not reformat unrelated code.
2. Update the documentation affected by the change (README, ARCHITECTURE, ROADMAP, PROVIDERS, PRIVACY, TESTING, PERFORMANCE, CHANGELOG, DEVELOPMENT_STATUS as applicable).
3. Add an entry under **Unreleased** in [CHANGELOG.md](CHANGELOG.md).
4. State in the pull request what you tested and on which operating system, and what you could not test.
5. Hard-to-reverse design decisions get an ADR in `docs/adr/`.

## Commit messages

Short imperative summary (about 72 characters), blank line, then the reason for the change if it is not obvious.

## Reporting bugs

Include: operating system and version, session type on Linux (X11 or Wayland), Sky version, Ollama version, the model used, steps to reproduce, and what you expected. Do not paste prompts or screen content you consider private.

## Adding a provider

See [docs/PROVIDERS.md](docs/PROVIDERS.md).

## Licence

By contributing you agree that your contribution is licensed under the [MIT licence](LICENSE).
