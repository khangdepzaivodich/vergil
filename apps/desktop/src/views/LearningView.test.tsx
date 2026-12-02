import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type {
  LearningMemoriesResponse,
  LearningOverviewResponse,
  LearningProposalView,
  LearningSkillSummary,
  LearningTimelineEvent,
  VergilClient,
} from "@vergil/contracts";
import { afterEach, describe, expect, it, vi } from "vitest";
import { LearningView } from "./LearningView.js";

afterEach(() => {
  cleanup();
});

function makeOverview(
  overrides: Partial<LearningOverviewResponse> = {},
): LearningOverviewResponse {
  return {
    storageMode: "LOCAL_FILES_ONLY",
    learningDir: "C:\\Users\\demo\\AppData\\Local\\vergil\\learning",
    settings: {
      enabled: true,
      approvalMode: "STAGED_APPROVAL",
      nudgeIntervalScans: 5,
      maxDistillCallsPerHour: 30,
      injectEpisodicPrecedent: true,
    },
    activeSkills: 5,
    totalSkills: 5,
    pendingProposals: 1,
    blockedProposals: 1,
    totalEpisodes: 8,
    totalSkillHits: 12,
    globalMemoryChars: 350,
    globalMemoryLimit: 2400,
    userProfileChars: 120,
    userProfileLimit: 1400,
    distillCallsLastHour: 1,
    ...overrides,
  };
}

function makeProposal(
  overrides: Partial<LearningProposalView> = {},
): LearningProposalView {
  return {
    proposalId: "7c9e6679-7425-40de-944b-e07fc1f90ae7",
    triggerSource: "MANUAL_TEACH",
    kind: "CREATE_SKILL",
    status: "PENDING_REVIEW",
    impactLevel: "LOW",
    scope: "GLOBAL",
    targetKey: "vn-fake-evn-zalo",
    titleVi: "Thêm kỹ năng giả danh Điện lực EVN",
    rationaleVi: "Báo cắt điện trong 2 giờ qua Zalo.",
    diffPreview: "--- /dev/null\n+++ skills/vn-fake-evn-zalo/SKILL.md\n+Kiểm tra link EVN giả.",
    securityReport: {
      passed: true,
      riskGrade: "LOW",
      findings: [],
    },
    createdAt: "2026-12-01T10:30:00Z",
    ...overrides,
  };
}

function makeMemories(): LearningMemoriesResponse {
  return {
    globalMemory: {
      kind: "GLOBAL_MEMORY",
      contentMd: "# Bộ nhớ Vergil\n- Cảnh giác link .apk.",
      charCount: 38,
      charLimit: 2400,
      version: 1,
      updatedAt: "2026-12-01T10:00:00Z",
      revisions: [],
    },
    userProfile: {
      kind: "USER_PROFILE",
      contentMd: "# Hồ sơ cá nhân",
      charCount: 15,
      charLimit: 1400,
      version: 1,
      updatedAt: "2026-12-01T10:00:00Z",
      revisions: [],
    },
  };
}

function makeSkills(): LearningSkillSummary[] {
  return [
    {
      skillId: "vn-fake-authority-vneid-apk",
      name: "Giả danh Công an / VNeID dụ cài APK",
      description: "Phát hiện kịch bản giả danh công an yêu cầu cài APK.",
      targetAgents: ["CONTENT_CHAT", "EXPLAINER"],
      channels: ["CHAT_TEXT"],
      triggerKeywords: ["vneid", "apk"],
      triggerSignals: ["IMPERSONATION_AUTHORITY"],
      domainPatterns: [],
      scope: "GLOBAL",
      origin: "SEED",
      status: "ACTIVE",
      version: 1,
      confidence: 0.94,
      hitCount: 5,
      updatedAt: "2026-12-01T10:00:00Z",
    },
  ];
}

function makeTimeline(): LearningTimelineEvent[] {
  return [
    {
      eventId: "11111111-1111-4111-8111-111111111111",
      eventType: "SEED_INITIALIZED",
      titleVi: "Khởi tạo 5 kỹ năng hạt giống",
      detailVi: "Nạp thành công bộ kỹ năng tiếng Việt.",
      createdAt: "2026-12-01T10:00:00Z",
    },
  ];
}

function makeClient(overrides: Partial<VergilClient> = {}): VergilClient {
  return {
    runtime: "WEB_HTTP",
    getHealth: vi.fn(),
    createScan: vi.fn(),
    listScans: vi.fn(),
    submitFeedback: vi.fn(),
    listThreats: vi.fn(),
    getProviderSettings: vi.fn(),
    updateProviderSettings: vi.fn(),
    connectCliProvider: vi.fn(),
    startCliLogin: vi.fn(),
    testProviderConnection: vi.fn(),
    listProviderModels: vi.fn(),
    triageUrl: vi.fn(),
    testLayaConnection: vi.fn(),
    getLearningOverview: vi.fn(async () => makeOverview()),
    updateLearningSettings: vi.fn(async () => makeOverview().settings),
    listLearningSkills: vi.fn(async () => makeSkills()),
    getLearningSkill: vi.fn(),
    updateLearningSkill: vi.fn(),
    deleteLearningSkill: vi.fn(),
    getLearningMemories: vi.fn(async () => makeMemories()),
    updateLearningMemory: vi.fn(),
    listLearningProposals: vi.fn(async () => [
      makeProposal(),
      makeProposal({
        proposalId: "99999999-9999-4999-8999-999999999999",
        status: "BLOCKED_SECURITY",
        targetKey: "poisoned-skill",
        titleVi: "Đề xuất bị đầu độc prompt injection",
        securityReport: {
          passed: false,
          riskGrade: "HIGH",
          findings: [
            {
              code: "PROMPT_INJECTION_DETECTED",
              severity: "HIGH",
              messageVi: "Phát hiện mẫu chèn lệnh AI.",
            },
          ],
        },
      }),
    ]),
    approveLearningProposal: vi.fn(async (id) =>
      makeProposal({ proposalId: id, status: "APPROVED" }),
    ),
    rejectLearningProposal: vi.fn(async (id) =>
      makeProposal({ proposalId: id, status: "REJECTED" }),
    ),
    rollbackLearningRevision: vi.fn(),
    teachVergil: vi.fn(async () => ({
      proposals: [makeProposal()],
      summaryVi: "Đã chưng cất 1 đề xuất mới.",
    })),
    triggerLearningReview: vi.fn(async () => ({
      reviewedEpisodes: 2,
      createdProposals: 0,
      proposals: [],
      messageVi: "Đã rà soát 2 lượt quét gần đây.",
    })),
    listLearningTimeline: vi.fn(async () => makeTimeline()),
    searchLearningEpisodes: vi.fn(async () => ({ query: "evn", hits: [] })),
    ...overrides,
  };
}

describe("LearningView", () => {
  it("renders KPI strip, pending diff, security-blocked warning, and approves proposal", async () => {
    const client = makeClient();
    const onPendingCountChange = vi.fn();

    render(
      <LearningView
        client={client}
        onPendingCountChange={onPendingCountChange}
      />,
    );

    await waitFor(() =>
      expect(screen.getByText("Thêm kỹ năng giả danh Điện lực EVN")).toBeTruthy(),
    );
    expect(screen.getByText("5/5")).toBeTruthy();
    expect(screen.getByText("Đề xuất bị đầu độc prompt injection")).toBeTruthy();
    expect(screen.getByText("[PROMPT_INJECTION_DETECTED]")).toBeTruthy();
    expect(screen.queryByText(/SecurityGuard: An toàn/i)).toBeNull();
    expect(screen.queryByText(/SecurityGuard: Bị chặn/i)).toBeNull();
    expect(screen.getAllByText("Bị chặn bảo mật")).toHaveLength(1);
    expect(onPendingCountChange).toHaveBeenCalledWith(1);

    fireEvent.click(screen.getByRole("button", { name: "Duyệt & Áp dụng" }));
    await waitFor(() =>
      expect(client.approveLearningProposal).toHaveBeenCalledWith(
        "7c9e6679-7425-40de-944b-e07fc1f90ae7",
      ),
    );
  });

  it("opens Teach Vergil modal, submits lesson, and switches sub-tabs", async () => {
    const client = makeClient();
    render(<LearningView client={client} />);

    await waitFor(() =>
      expect(screen.getByRole("button", { name: "Dạy Vergil" })).toBeTruthy(),
    );

    fireEvent.click(screen.getByRole("button", { name: "Dạy Vergil" }));
    expect(screen.getByRole("dialog")).toBeTruthy();

    fireEvent.change(screen.getByLabelText("Tiêu đề bài học"), {
      target: { value: "Giả danh EVN" },
    });
    fireEvent.change(
      screen.getByLabelText("Quy trình nhận diện / Kinh nghiệm cần ghi nhớ"),
      { target: { value: "Báo cắt điện trong 2 giờ và gửi file .apk." } },
    );
    fireEvent.click(
      screen.getByRole("button", { name: /Chưng cất & Tạo đề xuất/i }),
    );

    await waitFor(() =>
      expect(client.teachVergil).toHaveBeenCalledWith(
        expect.objectContaining({
          title: "Giả danh EVN",
          lesson: "Báo cắt điện trong 2 giờ và gửi file .apk.",
        }),
      ),
    );

    fireEvent.click(screen.getByRole("button", { name: /Kỹ năng \(1\)/i }));
    expect(screen.getByText("Giả danh Công an / VNeID dụ cài APK")).toBeTruthy();

    fireEvent.click(
      screen.getByRole("button", { name: /Bộ nhớ \(MEMORY \/ USER\)/i }),
    );
    expect(screen.getByLabelText("Bộ nhớ Chống lừa đảo (MEMORY.md)")).toBeTruthy();

    fireEvent.click(
      screen.getByRole("button", { name: /Hành trình & Tiền lệ/i }),
    );
    expect(screen.getByText("Khởi tạo 5 kỹ năng hạt giống")).toBeTruthy();
  });
});
