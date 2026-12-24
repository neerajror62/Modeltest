//! Phase 19 — Minimal chat turn bridge between Tauri host and local runtime.
//! Enforces active workspace, manual-on engine state, and `Max RAM (MB)` bounds,
//! returning strictly clean user-facing text responses with zero internal telemetry.

use crate::path_guard::PathGuard;
use crate::engine_runner::prepare_turn_context;
use crate::lang_rulebook::language_for_file;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChatEngineMode {
    Off,
    Running,
    Paused,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatTurnRequest {
    pub prompt: String,
    pub active_workspace_id: String,
    pub active_file_path: Option<String>,
    pub engine_mode: ChatEngineMode,
    pub used_ram_mb: u32,
    pub max_ram_mb: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatTurnResponse {
    pub ok: bool,
    pub reply: String,
}

/// Validates workspace, engine state, and memory bounds for a single chat request,
/// returning a clean plain-language user response without backend telemetry.
pub fn handle_chat_turn(
    guard: &PathGuard,
    workspace_root: &Path,
    req: &ChatTurnRequest,
) -> ChatTurnResponse {
    let prompt = req.prompt.trim();
    if prompt.is_empty() {
        return ChatTurnResponse {
            ok: false,
            reply: "Enter a message before sending.".to_string(),
        };
    }

    if req.engine_mode != ChatEngineMode::Running {
        return ChatTurnResponse {
            ok: false,
            reply: "The local engine is currently paused or off. Turn it on before sending a prompt.".to_string(),
        };
    }

    if req.max_ram_mb == 0 || req.used_ram_mb >= req.max_ram_mb {
        return ChatTurnResponse {
            ok: false,
            reply: "Memory limit reached. Raise Max RAM or close unused workspace tasks and try again.".to_string(),
        };
    }

    let safe_ws = req.active_workspace_id.trim();
    if safe_ws.is_empty() {
        return ChatTurnResponse {
            ok: false,
            reply: "Select an active workspace before sending a prompt.".to_string(),
        };
    }

    if let Some(ref file_path) = req.active_file_path {
        if !guard.check_path(file_path).allowed {
            return ChatTurnResponse {
                ok: false,
                reply: "The currently selected file is restricted and cannot be included.".to_string(),
            };
        }
    }

    let language = req.active_file_path.as_deref().and_then(language_for_file).unwrap_or("plain-text");
    let reply = "No local model is connected.";
    let recorded = prepare_turn_context(guard, workspace_root, safe_ws, language, prompt)
        .and_then(|(mut memory, _)| {
            memory.remember_fact(guard, workspace_root, "language", language);
            memory.record_turn(guard, workspace_root, prompt, reply);
            memory.save(guard, workspace_root, safe_ws)
        });
    ChatTurnResponse {
        ok: recorded.is_ok(),
        reply: if recorded.is_ok() { reply.into() } else { "Could not save this chat turn.".into() },
    }
}
