use crate::error::HarnessError;
use crate::learning::LearnedPromptContext;
use async_trait::async_trait;
use shared_contract::{
    AgentFinding, AgentKind, RecommendedAction, RiskLevel, ScanRequest, VerifyQuestion,
};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct AgentContext<'a> {
    pub request: &'a ScanRequest,
    pub sanitized_preview: &'a str,
    pub deadline_remaining: Duration,
    pub learning_context: Option<&'a LearnedPromptContext>,
}

#[async_trait]
pub trait ScamAgent: Send + Sync {
    fn kind(&self) -> AgentKind;
    async fn analyze(&self, ctx: &AgentContext<'_>) -> Result<AgentFinding, HarnessError>;
}

#[derive(Debug, Clone)]
pub struct ExplainerInput<'a> {
    pub request: &'a ScanRequest,
    pub sanitized_preview: &'a str,
    pub risk_level: RiskLevel,
    pub risk_score: u8,
    pub recommended_action: RecommendedAction,
    pub findings: &'a [AgentFinding],
    pub deadline_remaining: Duration,
    pub learning_context: Option<&'a LearnedPromptContext>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExplainerOutput {
    pub headline_vi: String,
    pub explanation_vi: String,
    pub reasons_vi: Vec<String>,
    pub verify_questions: Vec<VerifyQuestion>,
    pub latency_ms: u32,
}

#[async_trait]
pub trait ExplainerAgent: Send + Sync {
    async fn explain(&self, input: &ExplainerInput<'_>) -> Result<ExplainerOutput, HarnessError>;
}
