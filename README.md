# Null Agent

An agent desktop app in Rust: Leptos for the interface, Tauri for the window.

## Layout

- `ui/`: the interface. Components in `ui/src/components`, styles in `ui/styles`.
- `src-tauri/`: the desktop shell.
- `DESIGN.md`: the design rules every component follows.

## Requirements

```powershell
rustup target add wasm32-unknown-unknown
```

```powershell
cargo install trunk --locked
```

```powershell
cargo install tauri-cli --version "^2" --locked
```

## Run

Desktop app:

```powershell
cargo tauri dev
```

Interface only, in a browser at http://localhost:1420:

```powershell
trunk serve
```

## Check

```powershell
cargo test -p null-ui
```
