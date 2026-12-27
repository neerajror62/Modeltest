# WinEngine Workbench (`winengine-core`)

Local-first, low-RAM modular AI coding engine with English / Hinglish / Hindi intent routing, structured **5-stage thinking & self-critique**, closed-loop **verified self-learning**, and cross-platform **TypeScript + Tauri** UI integration.

## Architecture

```mermaid
flowchart LR
    UI["Web / Tauri UI (React + TS)"] --> Bridge["app_ui_windows/host/bridge.ts"]
    Bridge -->|"Tauri IPC"| Host["src-tauri/src/bridge.rs"]
    Bridge -->|"Web fallback"| Stub["host/webHostStub.ts"]
    Host --> Router["intent_router + hindi_locale"]
    Router --> Think["thinking_engine (5-stage critique)"]
    Think --> Core["action_executor + self_improvement"]
    Core --> Verify["verify_pipeline + ast_tools + PathGuard"]
    Verify --> Memory["verified_log + auto_learning_engine"]
    Memory --> Think
```

## Key Subsystems

- **Thinking Engine (`core/model_core/thinking_engine.rs`)**: 5-stage reasoning (`Understand → Gather Evidence → Plan → Self-Critique → Learn & Reflect`) with negation/safety checks and confidence scoring, persisted to `local_paths/rom_cache/latest_thinking.json`.
- **Automatic Self-Learning (`core/model_core/auto_learning_engine.rs`)**: Multi-turn `SessionContext`, verified diff → repair-rule mining, internal codebase self-search, and gated external GitHub research (`config/learn_keywords.toml`).
- **Safe Verification (`core/verify/pipeline.rs`, `core/terminal/command_allowlist.rs`)**: Data-driven `config/languages.toml` with `{file}` placeholder substitution, interpreter safety restrictions, and opt-in execution (`config/safety.toml`).
- **Unified Security (`core/security/path_guard.rs`, `core/security/redactor.rs`)**: Cached canonical path boundary enforcement and `OnceLock`-compiled secret/PII redaction shared across logs and verified dataset logging.
- **Cross-Platform Bridge**: Every command in `app_ui_windows/host/bridge.ts` routes through `invokeDesktop` (Tauri IPC in desktop mode, automatic `webHostStub.ts` fallback in browser).

## Quickstart

### Rust Core Checks & Benchmarks
```bash
cargo check --manifest-path core/Cargo.toml
cargo test --manifest-path core/Cargo.toml
cargo run --manifest-path core/Cargo.toml --example eval
cargo run --manifest-path core/Cargo.toml --example dataset_stats
```

### Web / Frontend Preview
```bash
npm install
npm run lint
npm run build
npm run dev
```

### Desktop App (Tauri)
```bash
cargo check --manifest-path app_ui_windows/src-tauri/Cargo.toml
```

## Configuration
- `config/languages.toml`: Language extensions, check/test commands (`{file}` supported).
- `config/safety.toml`: Set `record_verified = true` to opt in to post-batch verification & dataset logging.
- `config/learn_keywords.toml`: Keywords for gated GitHub research (runs only when "Internet for Training" is ON).
