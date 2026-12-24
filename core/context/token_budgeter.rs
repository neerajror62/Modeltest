/// Conservative token estimator (~3.6 chars/token) tuned for low-RAM budgeting.
pub fn estimate_tokens(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    ((text.len() as f64) / 3.6).ceil().max(1.0) as usize
}

pub fn truncate_to_budget(text: &str, max_tokens: usize) -> String {
    if max_tokens == 0 || text.is_empty() {
        return String::new();
    }
    if estimate_tokens(text) <= max_tokens {
        return text.to_string();
    }
    let max_chars = ((max_tokens as f64) * 3.6).floor() as usize;
    let slice: String = text.chars().take(max_chars.saturating_sub(24)).collect();
    format!("{slice}\n... [TRUNCATED_BY_BUDGET]")
}
