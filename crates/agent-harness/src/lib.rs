#![forbid(unsafe_code)]

//! Placeholder crate for module `agent-harness` (SPEC-agent-harness.md).
//! Will implement pluggable `LlmProvider` (OpenAI-compatible HTTP + CLI harness adapters),
//! `<4s` parallel orchestration, strict JSON schema enforcement, retries, and guardrails.

pub const MODULE_ID: &str = "agent-harness";
