use crate::error::FieldViolation;
use crate::validation::MAX_URL_LEN;
use serde::{Deserialize, Serialize};

pub const MAX_WINDOW_TITLE_LEN: usize = 512;
pub const MAX_BROWSER_NAME_LEN: usize = 128;
pub const MAX_PAGE_EXCERPT_LEN: usize = 2_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TriageSource {
    LocalGate,
    CommunityList,
    LayaSystemOne,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TriageDecision {
    SkipInternal,
    SkipOfficialWhitelist,
    SkipCommunityWhitelist,
    SkipLayaBenign,
    ScanLookalike,
    ScanCommunityBlacklist,
    ScanLayaSuspicious,
    ScanUntrustedUnknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TriageRequest {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_excerpt: Option<String>,
}

impl TriageRequest {
    pub fn validate(&self) -> Result<(), Vec<FieldViolation>> {
        let mut violations = Vec::new();
        let trimmed_url = self.url.trim();
        if trimmed_url.is_empty() {
            violations.push(FieldViolation::new(
                "url",
                "REQUIRED",
                "url must not be empty",
            ));
        } else if trimmed_url.len() > MAX_URL_LEN {
            violations.push(FieldViolation::new(
                "url",
                "MAX_LENGTH_EXCEEDED",
                format!("url must not exceed {MAX_URL_LEN} bytes"),
            ));
        }
        if let Some(title) = &self.window_title {
            if title.chars().count() > MAX_WINDOW_TITLE_LEN {
                violations.push(FieldViolation::new(
                    "windowTitle",
                    "MAX_LENGTH_EXCEEDED",
                    format!("windowTitle must not exceed {MAX_WINDOW_TITLE_LEN} characters"),
                ));
            }
        }
        if let Some(browser) = &self.browser_name {
            if browser.chars().count() > MAX_BROWSER_NAME_LEN {
                violations.push(FieldViolation::new(
                    "browserName",
                    "MAX_LENGTH_EXCEEDED",
                    format!("browserName must not exceed {MAX_BROWSER_NAME_LEN} characters"),
                ));
            }
        }
        if let Some(excerpt) = &self.page_excerpt {
            if excerpt.chars().count() > MAX_PAGE_EXCERPT_LEN {
                violations.push(FieldViolation::new(
                    "pageExcerpt",
                    "MAX_LENGTH_EXCEEDED",
                    format!("pageExcerpt must not exceed {MAX_PAGE_EXCERPT_LEN} characters"),
                ));
            }
        }

        if violations.is_empty() {
            Ok(())
        } else {
            Err(violations)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TriageResponse {
    pub should_scan: bool,
    pub decision: TriageDecision,
    pub source: TriageSource,
    pub confidence: f64,
    pub reason_vi: String,
    pub latency_ms: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestLayaResponse {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub latency_ms: u32,
    pub message: String,
}
