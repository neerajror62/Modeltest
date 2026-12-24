use serde_json::Value;

const KNOWN_TOOLS: &[&str] = &[
    "list_files",
    "search_text",
    "read_lines",
    "math_eval",
    "request_compiler",
    "unmount_compiler",
    "patch_range",
    "lookup_dag",
];

/// Validates tool name and required arguments, returning compact correction hints on failure.
pub fn validate_tool_call(tool: &str, args: &Value) -> Result<(), String> {
    if !KNOWN_TOOLS.contains(&tool) {
        return Err(format!("Unknown tool '{tool}'. Allowed: {}", KNOWN_TOOLS.join(", ")));
    }
    let obj = args
        .as_object()
        .ok_or_else(|| format!("Tool '{tool}' expects an object 'args' payload."))?;

    let required: &[&str] = match tool {
        "list_files" => &["dir"],
        "search_text" => &["query", "dir"],
        "read_lines" => &["file", "start_line", "end_line"],
        "math_eval" => &["expression"],
        "request_compiler" => &["lang", "mount_dir", "rulebook_ref"],
        "unmount_compiler" => &["lease_id"],
        "patch_range" => &["file", "start_row", "end_row", "replacement"],
        "lookup_dag" => &["platform", "lang"],
        _ => &[],
    };

    for field in required {
        if !obj.contains_key(*field) {
            return Err(format!("Missing required argument '{field}' for tool '{tool}'."));
        }
    }
    Ok(())
}
