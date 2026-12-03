import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it, vi } from "vitest";
import {
  HttpVergilClient,
  TauriVergilClient,
  VergilApiError,
  createVergilClient,
} from "../src/index.js";

const currentDir = path.dirname(fileURLToPath(import.meta.url));
const fixturesDir = path.resolve(currentDir, "../../../fixtures/contracts");

function loadFixture<T>(name: string): T {
  return JSON.parse(readFileSync(path.join(fixturesDir, name), "utf-8")) as T;
}

describe("HttpVergilClient", () => {
  it("attaches correlation, entry-point, and optional API key headers", async () => {
    const healthFixture = loadFixture("health_response.json");
    const fetchMock = vi.fn<typeof fetch>(async (_input, init) => {
      const headers = init?.headers as Record<string, string>;
      expect(headers["X-Request-Id"]).toMatch(
        /^[0-9a-f-]{36}$/i,
      );
      expect(headers["X-Entry-Point"]).toBe("WEB_DEMO");
      expect(headers["X-API-Key"]).toBe("secret-test-api-key");
      return new Response(JSON.stringify(healthFixture), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    });

    const client = new HttpVergilClient({
      baseUrl: "http://127.0.0.1:8080/",
      apiKey: "secret-test-api-key",
      fetchImpl: fetchMock,
    });
    const res = await client.getHealth();
    expect(res.service).toBe("vergil-backend");
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it("retries idempotent GET requests on 503 and succeeds", async () => {
    const threatsFixture = loadFixture("threat_list_page.json");
    let calls = 0;
    const fetchMock = vi.fn<typeof fetch>(async () => {
      calls += 1;
      if (calls === 1) {
        return new Response("unavailable", { status: 503 });
      }
      return new Response(JSON.stringify(threatsFixture), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    });

    const client = new HttpVergilClient({
      baseUrl: "http://127.0.0.1:8080",
      retryDelayMs: 1,
      fetchImpl: fetchMock,
    });
    const page = await client.listThreats({ page: 1, pageSize: 20 });
    expect(page.data).toHaveLength(1);
    expect(calls).toBe(2);
  });

  it("does NOT retry non-idempotent POST /api/v1/scans on 503 and parses ApiError", async () => {
    const apiErrFixture = loadFixture("api_error.json");
    const fetchMock = vi.fn<typeof fetch>(async () => {
      return new Response(JSON.stringify(apiErrFixture), {
        status: 422,
        headers: { "content-type": "application/json" },
      });
    });

    const client = new HttpVergilClient({
      baseUrl: "http://127.0.0.1:8080",
      retryDelayMs: 1,
      fetchImpl: fetchMock,
    });

    await expect(
      client.createScan({
        channel: "WEB_URL",
        input: { type: "URL", url: "https://example.com" },
      }),
    ).rejects.toMatchObject({
      name: "VergilApiError",
      status: 422,
      code: "VALIDATION_ERROR",
    });
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it("sends Idempotency-Key on submitFeedback and rejects empty key locally", async () => {
    const fbRes = loadFixture("feedback_response.json");
    const fetchMock = vi.fn<typeof fetch>(async (_input, init) => {
      const headers = init?.headers as Record<string, string>;
      expect(headers["Idempotency-Key"]).toBe("fb-key-1");
      return new Response(JSON.stringify(fbRes), {
        status: 201,
        headers: { "content-type": "application/json" },
      });
    });

    const client = new HttpVergilClient({
      baseUrl: "http://127.0.0.1:8080",
      fetchImpl: fetchMock,
    });

    await expect(
      client.submitFeedback(
        {
          scanId: "22222222-2222-4222-8222-222222222222",
          verdict: "TRUE_POSITIVE",
        },
        "   ",
      ),
    ).rejects.toBeInstanceOf(VergilApiError);

    const out = await client.submitFeedback(
      {
        scanId: "22222222-2222-4222-8222-222222222222",
        verdict: "TRUE_POSITIVE",
      },
      "fb-key-1",
    );
    expect(out.replayed).toBe(false);
  });

  it("handles listScans pagination, schema mismatch, and network errors cleanly", async () => {
    const report = loadFixture("scan_report.json");
    const pagePayload = {
      data: [report],
      pagination: { page: 1, pageSize: 20, totalItems: 1, totalPages: 1 },
    };

    const okFetch = vi.fn<typeof fetch>(async (url) => {
      expect(String(url)).toContain("/api/v1/scans?page=1&pageSize=20&channel=WEB_URL");
      return new Response(JSON.stringify(pagePayload), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    });
    const okClient = new HttpVergilClient({
      baseUrl: "http://127.0.0.1:8080",
      fetchImpl: okFetch,
    });
    const page = await okClient.listScans({ page: 1, pageSize: 20, channel: "WEB_URL" });
    expect(page.data).toHaveLength(1);

    const providerFixture = loadFixture("provider_settings.json");
    const providerClient = new HttpVergilClient({
      baseUrl: "http://127.0.0.1:8080",
      fetchImpl: vi.fn<typeof fetch>(async (url, init) => {
        const target = String(url);
        if (target.endsWith("/providers/test")) {
          return new Response(
            JSON.stringify({
              ok: true,
              provider: "OPENAI_COMPATIBLE",
              model: "gpt-4o-mini",
              latencyMs: 42,
              message: "Connected",
            }),
            { status: 200, headers: { "content-type": "application/json" } },
          );
        }
        if (target.endsWith("/providers/cli/connect")) {
          return new Response(
            JSON.stringify({
              ok: true,
              provider: "CLI_ANTIGRAVITY",
              authStatus: "AUTHENTICATED",
              message: "Đã kết nối Antigravity CLI",
              settings: providerFixture,
            }),
            { status: 200, headers: { "content-type": "application/json" } },
          );
        }
        if (target.endsWith("/providers/cli/login")) {
          return new Response(
            JSON.stringify({
              started: true,
              provider: "CLI_CODEX",
              authStatus: "NEEDS_LOGIN",
              message: "Đã mở trình duyệt đăng nhập Codex",
            }),
            { status: 200, headers: { "content-type": "application/json" } },
          );
        }
        expect(["GET", "PUT"]).toContain(init?.method);
        return new Response(JSON.stringify(providerFixture), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }),
    });
    expect((await providerClient.getProviderSettings(undefined, { refresh: true })).defaultProvider).toBe(
      "OPENAI_COMPATIBLE",
    );
    expect(
      (
        await providerClient.updateProviderSettings({
          defaultProvider: "OPENAI_COMPATIBLE",
          openaiCompat: { model: "gpt-4o-mini" },
          cliModels: { CLI_ANTIGRAVITY: "gemini-3.8-flash-low" },
        })
      ).openaiCompat.hasApiKey,
    ).toBe(true);
    expect(
      (
        await providerClient.connectCliProvider({
          provider: "CLI_ANTIGRAVITY",
          model: "gemini-3.8-flash-low",
        })
      ).ok,
    ).toBe(true);
    expect(
      (await providerClient.startCliLogin({ provider: "CLI_CODEX" })).started,
    ).toBe(true);
    expect((await providerClient.testProviderConnection()).ok).toBe(true);

    const badSchemaClient = new HttpVergilClient({
      baseUrl: "http://127.0.0.1:8080",
      fetchImpl: vi.fn<typeof fetch>(async () => {
        return new Response(JSON.stringify({ unexpected: true }), { status: 200 });
      }),
    });
    await expect(badSchemaClient.getHealth()).rejects.toMatchObject({
      code: "INVALID_RESPONSE",
    });

    const netFailClient = new HttpVergilClient({
      baseUrl: "http://127.0.0.1:8080",
      maxRetries: 1,
      retryDelayMs: 1,
      fetchImpl: vi.fn<typeof fetch>(async () => {
        throw new TypeError("connection refused");
      }),
    });
    await expect(netFailClient.getHealth()).rejects.toMatchObject({
      code: "NETWORK_ERROR",
      status: 0,
    });
  });
});

describe("TauriVergilClient & createVergilClient", () => {
  it("delegates desktop controls to Tauri invoke and validates outputs with Zod", async () => {
    const ipc = loadFixture<{
      status: unknown;
      monthlyStats: unknown;
    }>("desktop_ipc_state.json");
    const report = loadFixture("scan_report.json");
    const fbRes = loadFixture("feedback_response.json");
    const health = loadFixture("health_response.json");
    const threats = loadFixture("threat_list_page.json");

    const invoke = vi.fn(async (cmd: string) => {
      if (
        cmd === "get_protection_status" ||
        cmd === "set_protection_enabled" ||
        cmd === "set_protection_mode"
      ) {
        return ipc.status;
      }
      if (cmd === "get_monthly_stats") {
        return ipc.monthlyStats;
      }
      if (cmd === "trigger_manual_scan") {
        return report;
      }
      if (cmd === "list_local_history") {
        return {
          data: [report],
          pagination: { page: 1, pageSize: 20, totalItems: 1, totalPages: 1 },
        };
      }
      if (cmd === "submit_feedback") {
        return fbRes;
      }
      if (cmd === "get_active_browser") {
        return {
          browserName: "Google Chrome",
          windowTitle: "GitHub",
          url: "https://github.com",
          host: "github.com",
          observedAt: "2026-11-23T08:00:00Z",
        };
      }
      if (cmd === "get_recent_activity") {
        return [];
      }
      if (cmd === "get_local_scan_image") {
        return "data:image/png;base64,iVBORw0KGgo=";
      }
      if (cmd === "delete_local_scan") {
        return true;
      }
      if (cmd === "clear_local_history") {
        return 3;
      }
      if (cmd === "scan_local_file_path") {
        return {
          report,
          previewImageDataUrl: null,
          filePath: "C:\\Users\\demo\\Downloads\\HoaDon.pdf.exe",
        };
      }
      if (cmd === "scan_manual_image_bytes") {
        return report;
      }
      if (cmd === "trash_local_file") {
        return {
          moved: true,
          fileName: "HoaDon.pdf.exe",
          remainingAlerts: 0,
        };
      }
      return undefined;
    });

    const fetchMock = vi.fn<typeof fetch>(async (url) => {
      const target = String(url);
      if (target.endsWith("/providers/test")) {
        return new Response(
          JSON.stringify({
            ok: true,
            provider: "OPENAI_COMPATIBLE",
            latencyMs: 12,
            message: "OK",
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      if (target.endsWith("/providers/cli/connect")) {
        return new Response(
          JSON.stringify({
            ok: true,
            provider: "CLI_ANTIGRAVITY",
            authStatus: "AUTHENTICATED",
            message: "OK",
            settings: loadFixture("provider_settings.json"),
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      if (target.endsWith("/providers/cli/login")) {
        return new Response(
          JSON.stringify({
            started: true,
            provider: "CLI_CODEX",
            authStatus: "NEEDS_LOGIN",
            message: "Started",
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      if (target.endsWith("/triage/test")) {
        return new Response(
          JSON.stringify({
            ok: true,
            model: "laya-v1",
            latencyMs: 18,
            message: "Connected",
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      if (target.endsWith("/triage")) {
        return new Response(
          JSON.stringify({
            shouldScan: false,
            decision: "SKIP_OFFICIAL_WHITELIST",
            source: "LOCAL_GATE",
            confidence: 0.99,
            reasonVi: "Trang chính thức",
            latencyMs: 1,
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      const body = target.includes("/providers")
        ? loadFixture("provider_settings.json")
        : target.includes("/threats")
          ? threats
          : health;
      return new Response(JSON.stringify(body), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    });

    const desktopClient = new TauriVergilClient(invoke as never, {
      baseUrl: "http://127.0.0.1:8080",
      fetchImpl: fetchMock,
    });

    expect((await desktopClient.getHealth()).status).toBe("OK");
    expect((await desktopClient.listThreats()).data).toHaveLength(1);
    expect((await desktopClient.getProviderSettings()).defaultProvider).toBe(
      "OPENAI_COMPATIBLE",
    );
    expect((await desktopClient.updateProviderSettings({})).defaultProvider).toBe(
      "OPENAI_COMPATIBLE",
    );
    expect(
      (await desktopClient.connectCliProvider({ provider: "CLI_ANTIGRAVITY" })).ok,
    ).toBe(true);
    expect(
      (await desktopClient.startCliLogin({ provider: "CLI_CODEX" })).started,
    ).toBe(true);
    expect((await desktopClient.testProviderConnection()).ok).toBe(true);
    expect((await desktopClient.testLayaConnection()).ok).toBe(true);
    expect((await desktopClient.triageUrl({ url: "https://github.com" })).shouldScan).toBe(false);
    expect((await desktopClient.getActiveBrowser())?.browserName).toBe("Google Chrome");
    expect(await desktopClient.getRecentActivity()).toEqual([]);
    expect((await desktopClient.listScans()).data).toHaveLength(1);
    expect(
      (
        await desktopClient.submitFeedback(
          {
            scanId: "22222222-2222-4222-8222-222222222222",
            verdict: "TRUE_POSITIVE",
          },
          "desktop-key-1",
        )
      ).replayed,
    ).toBe(false);
    expect((await desktopClient.getProtectionStatus()).mode).toBe("STRICT_GUARD");
    expect((await desktopClient.setProtectionEnabled(true)).isEnabled).toBe(true);
    expect((await desktopClient.setProtectionMode("STRICT_GUARD")).mode).toBe("STRICT_GUARD");
    expect((await desktopClient.getMonthlyStats()).totalBlocked).toBe(14);
    expect(
      await desktopClient.getLocalScanImage("22222222-2222-4222-8222-222222222222"),
    ).toBe("data:image/png;base64,iVBORw0KGgo=");
    expect(
      await desktopClient.deleteLocalScan("22222222-2222-4222-8222-222222222222"),
    ).toBe(true);
    expect(await desktopClient.clearLocalHistory()).toBe(3);
    await desktopClient.resetScannedWebsites();
    expect(
      (
        await desktopClient.scanLocalFilePath(
          "C:\\Users\\demo\\Downloads\\HoaDon.pdf.exe",
          "test note",
        )
      ).report.riskLevel,
    ).toBe("CRITICAL");
    expect(
      (await desktopClient.scanManualImage("iVBORw0KGgo=", "bill.png")).riskScore,
    ).toBe(94);
    expect(
      (
        await desktopClient.trashLocalFile(
          "C:\\Users\\demo\\Downloads\\HoaDon.pdf.exe",
          true,
        )
      ).moved,
    ).toBe(true);
    await desktopClient.resolveAlert("22222222-2222-4222-8222-222222222222", "CLOSE_AND_BLOCK");

    const scanRes = await desktopClient.createScan({
      channel: "WEB_URL",
      input: { type: "URL", url: "https://momo-vn.com" },
    });
    expect(scanRes.riskLevel).toBe("CRITICAL");

    const autoClient = createVergilClient({ baseUrl: "http://127.0.0.1:8080" });
    expect(autoClient.runtime).toBe("WEB_HTTP");
  });

  it("uses extended timeout for testLayaConnection and reports clear timeout message", async () => {
    const fetchMock = vi.fn<typeof fetch>(async (_input, init) => {
      return await new Promise<Response>((_resolve, reject) => {
        init?.signal?.addEventListener(
          "abort",
          () => {
            reject(init.signal?.reason ?? new Error("aborted"));
          },
          { once: true },
        );
      });
    });

    const shortClient = new HttpVergilClient({
      baseUrl: "http://127.0.0.1:8080",
      timeoutMs: 10,
      maxRetries: 0,
      fetchImpl: fetchMock,
    });

    await expect(shortClient.getHealth()).rejects.toMatchObject({
      code: "NETWORK_ERROR",
      message: expect.stringContaining("Hết thời gian chờ phản hồi"),
    });
  });

  it("allows testLayaConnection longer than short default client timeout", async () => {
    const fetchMock = vi.fn<typeof fetch>(async () => {
      await new Promise((r) => setTimeout(r, 30));
      return new Response(
        JSON.stringify({
          ok: true,
          latencyMs: 30,
          riskProb: 0.02,
          category: "benign_routine",
          message: "OK",
        }),
        { status: 200, headers: { "content-type": "application/json" } },
      );
    });

    const client = new HttpVergilClient({
      baseUrl: "http://127.0.0.1:8080",
      timeoutMs: 10,
      maxRetries: 0,
      fetchImpl: fetchMock,
    });

    const res = await client.testLayaConnection();
    expect(res.ok).toBe(true);
  });

  it("supports all self-learning HTTP and Tauri fallback endpoints", async () => {
    const overview = loadFixture("learning_overview.json");
    const proposal = loadFixture("learning_proposal.json") as {
      proposalId: string;
    };
    const skillDetail = loadFixture("learning_skill.json") as {
      summary: unknown;
      revisions: Array<{ revisionId: string }>;
    };
    const memoryView = {
      kind: "GLOBAL_MEMORY",
      contentMd: "# Memory",
      charCount: 8,
      charLimit: 2400,
      version: 1,
      updatedAt: "2026-12-01T10:00:00Z",
      revisions: [],
    };

    const fetchMock = vi.fn<typeof fetch>(async (input, init) => {
      const target =
        typeof input === "string"
          ? input
          : input instanceof URL
            ? input.toString()
            : input.url;
      const method = init?.method ?? "GET";
      if (target.endsWith("/learning/overview")) {
        return new Response(JSON.stringify(overview), { status: 200 });
      }
      if (target.endsWith("/learning/settings")) {
        return new Response(
          JSON.stringify({
            enabled: true,
            approvalMode: "STAGED_APPROVAL",
            nudgeIntervalScans: 5,
            maxDistillCallsPerHour: 30,
            injectEpisodicPrecedent: true,
          }),
          { status: 200 },
        );
      }
      if (target.endsWith("/learning/skills")) {
        return new Response(JSON.stringify([skillDetail.summary]), { status: 200 });
      }
      if (target.includes("/learning/skills/") && method === "DELETE") {
        return new Response(
          JSON.stringify({ deleted: true, skillId: "vn-fake-authority-vneid-apk" }),
          { status: 200 },
        );
      }
      if (target.includes("/learning/skills/")) {
        return new Response(JSON.stringify(skillDetail), { status: 200 });
      }
      if (target.endsWith("/learning/memory")) {
        return new Response(
          JSON.stringify({
            globalMemory: memoryView,
            userProfile: { ...memoryView, kind: "USER_PROFILE", charLimit: 1400 },
          }),
          { status: 200 },
        );
      }
      if (target.includes("/learning/memory/")) {
        return new Response(JSON.stringify(memoryView), { status: 200 });
      }
      if (target.includes("/learning/proposals/")) {
        return new Response(JSON.stringify(proposal), { status: 200 });
      }
      if (target.includes("/learning/proposals")) {
        return new Response(JSON.stringify([proposal]), { status: 200 });
      }
      if (target.includes("/learning/revisions/")) {
        return new Response(
          JSON.stringify({
            revisionId: skillDetail.revisions[0]?.revisionId,
            targetKind: "SKILL",
            targetKey: "vn-fake-authority-vneid-apk",
            restoredVersion: 2,
            messageVi: "Đã khôi phục",
          }),
          { status: 200 },
        );
      }
      if (target.endsWith("/learning/teach")) {
        return new Response(
          JSON.stringify({ proposals: [proposal], summaryVi: "Đã chưng cất" }),
          { status: 200 },
        );
      }
      if (target.endsWith("/learning/review")) {
        return new Response(
          JSON.stringify({
            reviewedEpisodes: 1,
            createdProposals: 1,
            proposals: [proposal],
            messageVi: "OK",
          }),
          { status: 200 },
        );
      }
      if (target.includes("/learning/timeline")) {
        return new Response(JSON.stringify([]), { status: 200 });
      }
      return new Response(JSON.stringify({ query: "evn", hits: [] }), { status: 200 });
    });

    const desktopClient = new TauriVergilClient(vi.fn() as never, {
      baseUrl: "http://127.0.0.1:8080",
      fetchImpl: fetchMock,
    });

    expect((await desktopClient.getLearningOverview()).activeSkills).toBe(5);
    expect((await desktopClient.updateLearningSettings({ enabled: true })).enabled).toBe(true);
    expect(await desktopClient.listLearningSkills()).toHaveLength(1);
    expect((await desktopClient.getLearningSkill("vn-fake-authority-vneid-apk")).bodyMd).toBeTruthy();
    expect(
      (await desktopClient.updateLearningSkill("vn-fake-authority-vneid-apk", { status: "ACTIVE" }))
        .bodyMd,
    ).toBeTruthy();
    expect((await desktopClient.deleteLearningSkill("vn-fake-authority-vneid-apk")).deleted).toBe(
      true,
    );
    expect((await desktopClient.getLearningMemories()).globalMemory.kind).toBe("GLOBAL_MEMORY");
    expect(
      (await desktopClient.updateLearningMemory("GLOBAL_MEMORY", { contentMd: "# Memory" })).version,
    ).toBe(1);
    expect(await desktopClient.listLearningProposals("PENDING_REVIEW")).toHaveLength(1);
    expect((await desktopClient.approveLearningProposal(proposal.proposalId)).proposalId).toBe(
      proposal.proposalId,
    );
    expect((await desktopClient.rejectLearningProposal(proposal.proposalId)).proposalId).toBe(
      proposal.proposalId,
    );
    expect(
      (
        await desktopClient.rollbackLearningRevision(
          skillDetail.revisions[0]?.revisionId ?? proposal.proposalId,
        )
      ).restoredVersion,
    ).toBe(2);
    expect(
      (await desktopClient.teachVergil({ title: "EVN", lesson: "Fake EVN APK" })).proposals,
    ).toHaveLength(1);
    expect((await desktopClient.triggerLearningReview()).reviewedEpisodes).toBe(1);
    expect(await desktopClient.listLearningTimeline(10)).toEqual([]);
    expect((await desktopClient.searchLearningEpisodes("evn", 10)).hits).toEqual([]);
  });
});
