use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParsedToolCall {
    pub tool: String,
    pub args: Value,
}

/// Parses either fenced ```json ... ``` blocks or raw JSON tool-call envelopes.
pub fn parse_tool_call(model_output: &str) -> Result<ParsedToolCall, String> {
    let trimmed = model_output.trim();
    let body = if let Some(start) = trimmed.find("```json") {
        let rest = &trimmed[start + 7..];
        rest.split("```").next().unwrap_or(rest).trim()
    } else if let Some(start) = trimmed.find("```") {
        let rest = &trimmed[start + 3..];
        rest.split("```").next().unwrap_or(rest).trim()
    } else {
        trimmed
    };

    serde_json::from_str::<ParsedToolCall>(body)
        .map_err(|e| format!("Invalid tool-call JSON ({e}). Emit {{\"tool\":\"...\",\"args\":{{...}}}}"))
}
