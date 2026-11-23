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

/// Extracts a JSON object from model output, tolerating markdown ```json fences or brief prose
/// around a single top-level JSON object, and rejects non-object payloads.
pub fn extract_json_value(raw: &str) -> Result<serde_json::Value, HarnessError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(HarnessError::InvalidJson("empty model response".to_owned()));
    }

    if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) {
        return ensure_json_object(val);
    }

    if let Some(fenced) = extract_fenced_block(trimmed) {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(fenced) {
            return ensure_json_object(val);
        }
    }

    if let Some(slice) = extract_balanced_braces(trimmed) {
        let val = serde_json::from_str::<serde_json::Value>(slice)
            .map_err(|err| HarnessError::InvalidJson(err.to_string()))?;
        return ensure_json_object(val);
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

fn extract_fenced_block(input: &str) -> Option<&str> {
    let start_fence = input.find("```")?;
    let after_fence = &input[start_fence + 3..];
    let newline_idx = after_fence.find('\n')?;
    let body = &after_fence[newline_idx + 1..];
    let end_fence = body.find("```")?;
    Some(body[..end_fence].trim())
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
