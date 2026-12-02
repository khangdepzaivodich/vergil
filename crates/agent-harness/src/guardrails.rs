use crate::error::HarnessError;
use serde::de::DeserializeOwned;
use shared_contract::{redact_sensitive_text, AgentFinding};

pub const MAX_PROMPT_CHARS: usize = 12_000;

/// Scrubs PII/secrets, caps length safely at UTF-8 boundaries, neutralizes closing delimiter
/// injection attempts, and wraps untrusted external content in explicit XML delimiters.
#[must_use]
pub fn wrap_untrusted(label: &str, raw: &str) -> String {
    let scrubbed = redact_sensitive_text(raw);
    let truncated = truncate_chars(&scrubbed, MAX_PROMPT_CHARS);
    let neutralized = neutralize_closing_tags(&truncated);
    let safe_label: String = label
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    let tag_label = if safe_label.is_empty() {
        "input"
    } else {
        &safe_label
    };
    format!("<untrusted_data source=\"{tag_label}\">\n{neutralized}\n</untrusted_data>")
}

/// Extracts a JSON object from model output, tolerating `<think>` reasoning tags, markdown
/// ```json fences, or brief prose around a single top-level JSON object, and rejects non-object
/// payloads.
pub fn extract_json_value(raw: &str) -> Result<serde_json::Value, HarnessError> {
    let cleaned = strip_reasoning_blocks(raw);
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return Err(HarnessError::InvalidJson("empty model response".to_owned()));
    }

    if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) {
        return ensure_json_object(val);
    }

    if let Some(val) = extract_from_fenced_blocks(trimmed) {
        return Ok(val);
    }

    if let Some(val) = extract_from_balanced_candidates(trimmed) {
        return Ok(val);
    }

    Err(HarnessError::InvalidJson(
        "no valid JSON object found in model output".to_owned(),
    ))
}

/// Parses raw LLM output into a strongly typed struct after JSON extraction.
pub fn parse_typed_json<T: DeserializeOwned>(raw: &str) -> Result<T, HarnessError> {
    let value = extract_json_value(raw)?;
    serde_json::from_value(value).map_err(|err| HarnessError::SchemaViolation(err.to_string()))
}

/// Validates domain bounds on an `AgentFinding` produced by untrusted LLM output.
pub fn validate_agent_finding_bounds(finding: &AgentFinding) -> Result<(), HarnessError> {
    if finding.score > 100 {
        return Err(HarnessError::SchemaViolation(format!(
            "agent score {} out of range 0..=100",
            finding.score
        )));
    }
    if finding.confidence.is_nan() || !(0.0..=1.0).contains(&finding.confidence) {
        return Err(HarnessError::SchemaViolation(format!(
            "agent confidence {} out of range 0.0..=1.0",
            finding.confidence
        )));
    }
    if finding.summary_vi.trim().is_empty() {
        return Err(HarnessError::SchemaViolation(
            "agent summaryVi must not be empty".to_owned(),
        ));
    }
    Ok(())
}

fn ensure_json_object(val: serde_json::Value) -> Result<serde_json::Value, HarnessError> {
    if val.is_object() {
        Ok(val)
    } else {
        Err(HarnessError::SchemaViolation(
            "top-level JSON payload must be an object".to_owned(),
        ))
    }
}

fn strip_reasoning_blocks(input: &str) -> String {
    let mut current = input.to_owned();
    for (open_tag, close_tag) in [("<thinking>", "</thinking>"), ("<think>", "</think>")] {
        current = strip_tag_pair(&current, open_tag, close_tag);
    }
    current
}

fn strip_tag_pair(input: &str, open_tag: &str, close_tag: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0;

    while let Some(rel_start) = lower[cursor..].find(open_tag) {
        let abs_start = cursor + rel_start;
        let body_start = abs_start + open_tag.len();
        if let Some(rel_end) = lower[body_start..].find(close_tag) {
            out.push_str(&input[cursor..abs_start]);
            cursor = body_start + rel_end + close_tag.len();
        } else {
            break;
        }
    }
    out.push_str(&input[cursor..]);
    out
}

fn extract_from_fenced_blocks(input: &str) -> Option<serde_json::Value> {
    let mut cursor = 0;
    while let Some(rel_start) = input[cursor..].find("```") {
        let fence_start = cursor + rel_start + 3;
        let after_fence = &input[fence_start..];
        let Some(newline_idx) = after_fence.find('\n') else {
            break;
        };
        let body = &after_fence[newline_idx + 1..];
        let Some(end_fence) = body.find("```") else {
            break;
        };
        let candidate = body[..end_fence].trim();
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(candidate) {
            if val.is_object() {
                return Some(val);
            }
        }
        cursor = fence_start + newline_idx + 1 + end_fence + 3;
    }
    None
}

fn extract_from_balanced_candidates(input: &str) -> Option<serde_json::Value> {
    let mut search_from = 0;
    while let Some(rel_open) = input[search_from..].find('{') {
        let start = search_from + rel_open;
        if let Some(slice) = extract_balanced_braces(&input[start..]) {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(slice) {
                if val.is_object() {
                    return Some(val);
                }
            }
        }
        search_from = start + 1;
    }
    None
}

fn extract_balanced_braces(input: &str) -> Option<&str> {
    let start = input.find('{')?;
    let mut depth: usize = 0;
    let mut in_string = false;
    let mut escape = false;

    for (offset, ch) in input[start..].char_indices() {
        if escape {
            escape = false;
            continue;
        }
        if in_string {
            if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(&input[start..=start + offset]);
                }
            }
            _ => {}
        }
    }
    None
}

fn neutralize_closing_tags(input: &str) -> String {
    let mut result = String::with_capacity(input.len());
    let lower = input.to_ascii_lowercase();
    let needle = "</untrusted_data";
    let mut cursor = 0;

    while let Some(pos) = lower[cursor..].find(needle) {
        let abs = cursor + pos;
        result.push_str(&input[cursor..abs]);
        result.push_str("&lt;/untrusted_data");
        cursor = abs + needle.len();
    }
    result.push_str(&input[cursor..]);
    result
}

fn truncate_chars(value: &str, max_chars: usize) -> String {
    let mut chars = value.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{collected}...")
    } else {
        collected
    }
}

#[cfg(test)]
mod tests {
    use super::extract_json_value;

    #[test]
    fn extract_json_strips_reasoning_tags_and_handles_multiple_blocks() -> Result<(), String> {
        let with_think = "<think>analyze URL and {not json} inside reasoning</think>\n{\"score\": 88, \"summaryVi\": \"Nguy hiểm\"}";
        let val = extract_json_value(with_think).map_err(|e| e.to_string())?;
        assert_eq!(val["score"], 88);

        let with_thinking_upper =
            "<THINKING>check</THINKING>\n```text\nnotes\n```\n```json\n{\"ok\": true}\n```";
        let val2 = extract_json_value(with_thinking_upper).map_err(|e| e.to_string())?;
        assert_eq!(val2["ok"], true);

        let with_leading_braces = "Placeholder {id} before payload: {\"ok\": true, \"score\": 10}";
        let val3 = extract_json_value(with_leading_braces).map_err(|e| e.to_string())?;
        assert_eq!(val3["score"], 10);
        Ok(())
    }
}
