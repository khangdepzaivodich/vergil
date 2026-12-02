import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import {
  ApiErrorSchema,
  ChatTriageRequestSchema,
  DesktopIpcStateSchema,
  FeedbackRequestSchema,
  FeedbackResponseSchema,
  HealthResponseSchema,
  LearningOverviewResponseSchema,
  LearningProposalViewSchema,
  LearningSkillDetailSchema,
  ProviderSettingsResponseSchema,
  SCHEMA_VERSION,
  ScanProgressEventSchema,
  ScanReportSchema,
  ScanRequestSchema,
  ThreatListPageSchema,
} from "../src/schemas.js";

const currentDir = path.dirname(fileURLToPath(import.meta.url));
const fixturesDir = path.resolve(currentDir, "../../../fixtures/contracts");

function loadFixture(name: string): unknown {
  return JSON.parse(readFileSync(path.join(fixturesDir, name), "utf-8")) as unknown;
}

describe("Golden JSON fixture parity (Rust <-> TypeScript)", () => {
  it("parses all 10 golden fixtures cleanly", () => {
    const urlReq = ScanRequestSchema.parse(loadFixture("scan_request_url.json"));
    expect(urlReq.input.type).toBe("URL");

    const chatReq = ScanRequestSchema.parse(loadFixture("scan_request_chat.json"));
    expect(chatReq.input.type).toBe("CHAT");

    const fileReq = ScanRequestSchema.parse(loadFixture("scan_request_file.json"));
    expect(fileReq.input.type).toBe("FILE");

    const report = ScanReportSchema.parse(loadFixture("scan_report.json"));
    expect(report.schemaVersion).toBe(SCHEMA_VERSION);
    expect(report.verifyQuestions).toHaveLength(2);
    expect(report.agentFindings).toHaveLength(4);

    const apiError = ApiErrorSchema.parse(loadFixture("api_error.json"));
    expect(apiError.error.code).toBe("VALIDATION_ERROR");

    const fbReq = FeedbackRequestSchema.parse(loadFixture("feedback_request.json"));
    expect(fbReq.verdict).toBe("TRUE_POSITIVE");

    const fbRes = FeedbackResponseSchema.parse(loadFixture("feedback_response.json"));
    expect(fbRes.replayed).toBe(false);

    const threats = ThreatListPageSchema.parse(loadFixture("threat_list_page.json"));
    expect(threats.data).toHaveLength(1);
    expect(threats.pagination.totalPages).toBe(1);

    const health = HealthResponseSchema.parse(loadFixture("health_response.json"));
    expect(health.dbStatus).toBe("CONNECTED");

    const ipc = DesktopIpcStateSchema.parse(loadFixture("desktop_ipc_state.json"));
    expect(ipc.status.mode).toBe("STRICT_GUARD");
    expect(ipc.monthlyStats.totalBlocked).toBe(14);

    const providers = ProviderSettingsResponseSchema.parse(
      loadFixture("provider_settings.json"),
    );
    expect(providers.defaultProvider).toBe("OPENAI_COMPATIBLE");
    expect(providers.cliHarnesses).toHaveLength(3);

    const learningOverview = LearningOverviewResponseSchema.parse(
      loadFixture("learning_overview.json"),
    );
    expect(learningOverview.settings.approvalMode).toBe("STAGED_APPROVAL");

    const learningProposal = LearningProposalViewSchema.parse(
      loadFixture("learning_proposal.json"),
    );
    expect(learningProposal.securityReport.passed).toBe(true);

    const learningSkill = LearningSkillDetailSchema.parse(
      loadFixture("learning_skill.json"),
    );
    expect(learningSkill.summary.skillId).toBe("vn-fake-authority-vneid-apk");
  });

  it("rejects disallowed URL schemes, embedded credentials, and empty chat input", () => {
    expect(
      ScanRequestSchema.safeParse({
        channel: "WEB_URL",
        input: { type: "URL", url: "javascript:alert(1)" },
      }).success,
    ).toBe(false);

    expect(
      ScanRequestSchema.safeParse({
        channel: "WEB_URL",
        input: { type: "URL", url: "https://user:pass@example.com" },
      }).success,
    ).toBe(false);

    expect(
      ScanRequestSchema.safeParse({
        channel: "CHAT_TEXT",
        input: { type: "CHAT", text: "   " },
      }).success,
    ).toBe(false);

    expect(
      ScanRequestSchema.safeParse({
        channel: "WEB_URL",
        input: { type: "URL", url: "not a valid url" },
      }).success,
    ).toBe(false);
  });
});

describe("Scan progress stream fixture parity", () => {
  it("parses every progress event variant and ends with a terminal event", () => {
    const events = (loadFixture("scan_progress_events.json") as unknown[]).map((e) =>
      ScanProgressEventSchema.parse(e),
    );
    expect(events.map((e) => e.type)).toEqual([
      "STARTED",
      "AGENT_STARTED",
      "AGENT_FINISHED",
      "AGENT_FINISHED",
      "FUSED",
      "AGENT_STARTED",
      "AGENT_FINISHED",
      "COMPLETED",
      "FAILED",
    ]);
  });

  it("rejects an unknown event type and an out-of-range score", () => {
    expect(ScanProgressEventSchema.safeParse({ type: "NOPE" }).success).toBe(false);
    expect(
      ScanProgressEventSchema.safeParse({
        type: "FUSED",
        riskScore: 101,
        riskLevel: "LOW",
      }).success,
    ).toBe(false);
  });
});
describe("Chat triage request parity", () => {
  it("parses the shared fixture and enforces the same limits as Rust", () => {
    const req = ChatTriageRequestSchema.parse(loadFixture("chat_triage_request.json"));
    expect(req.sourceApp).toBe("Zalo PC");
    expect(ChatTriageRequestSchema.safeParse({ text: "   " }).success).toBe(false);
    expect(ChatTriageRequestSchema.safeParse({ text: "a".repeat(2001) }).success).toBe(false);
  });
});