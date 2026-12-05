# Null Agent

A local-first desktop AI agent and persistent bot app built entirely in Rust: Leptos (WASM) for the interface, Tauri 2 for the native desktop shell, and an async Rust backend supporting Anthropic, OpenAI, Google Gemini, OpenAI-compatible endpoints, and local servers (Ollama / LM Studio / vLLM).

## Layout

- `ui/`: Leptos CSR frontend (`ui/src/components`, `ui/src/app`, `ui/styles`).
- `src-tauri/`: Native Tauri 2 desktop backend (streaming providers, prompt caching, workspace tools, MCP client, subagents, cron scheduler, system tray, and atomic persistence).
- `DESIGN.md`: Visual and token rules enforced by `ui/tests/consistency.rs`.

## Requirements

```powershell
rustup target add wasm32-unknown-unknown
cargo install trunk --locked
cargo install tauri-cli --version "^2" --locked
```

## Development

Run the full desktop app (frontend + Rust backend):

```powershell
cargo tauri dev
```

Run the UI preview alone in a browser at `http://localhost:1420`:

```powershell
trunk serve
```

## Build Installers

Build optimized release binaries and platform installers (Windows NSIS `.exe` / `.msi`, macOS `.dmg`, Linux `.AppImage` / `.deb`):

```powershell
cargo tauri build
```

Push a version tag (e.g. `git tag v0.1.0 && git push origin v0.1.0`) to trigger automated multi-platform release builds via `.github/workflows/release.yml`.

## Tests

```powershell
cargo test --workspace
cargo check --target wasm32-unknown-unknown -p null-ui
```
