import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import {
  VergilApiError,
  type LearningOverviewResponse,
  type ProviderSettingsResponse,
  type VergilClient,
} from "@vergil/contracts";
import { afterEach, describe, expect, it, vi } from "vitest";
import { App } from "../App.js";
import { evaluateAiConnection, isLocalAiEndpoint } from "../lib/aiConnection.js";
import { ProviderSettingsView } from "./ProviderSettingsView.js";

afterEach(() => {
  cleanup();
  window.location.hash = "";
});

function makeSettings(
  overrides: Partial<ProviderSettingsResponse> = {},
): ProviderSettingsResponse {
  return {
    defaultProvider: "OPENAI_COMPATIBLE",
    agentOverrides: {},
    openaiCompat: {
      baseUrl: "",
      model: "",
      hasApiKey: false,
    },
    cliHarnesses: [
      {
        provider: "CLI_ANTIGRAVITY",
        binary: "agy",
        isAvailable: false,
        authStatus: "NOT_INSTALLED",
        availableModels: [],
      },
      {
        provider: "CLI_CODEX",
        binary: "codex",
        isAvailable: false,
        authStatus: "NOT_INSTALLED",
        availableModels: [],
      },
      {
        provider: "CLI_CLAUDE",
        binary: "claude",
        isAvailable: false,
        authStatus: "NOT_INSTALLED",
        availableModels: [],
      },
    ],
    layaTriage: {
      enabled: false,
      mode: "LOCAL_EMBEDDED",
      variant: "multilingual",
      modelReady: false,
      baseUrl: "",
      threshold: 0.45,
      hasApiKey: false,
    },
    ...overrides,
  };
}

function makeClient(overrides: Partial<VergilClient> = {}): VergilClient {
  const defaultSettings = makeSettings();
  const learningOverview: LearningOverviewResponse = {
    storageMode: "LOCAL_FILES_ONLY",
    learningDir: "F:/momo/learning",
    settings: {
      enabled: true,
      approvalMode: "STAGED_APPROVAL",
      nudgeIntervalScans: 10,
      maxDistillCallsPerHour: 12,
      injectEpisodicPrecedent: true,
    },
    activeSkills: 1,
    totalSkills: 1,
    pendingProposals: 0,
    blockedProposals: 0,
    totalEpisodes: 0,
    totalSkillHits: 0,
    globalMemoryChars: 0,
    globalMemoryLimit: 2400,
    userProfileChars: 0,
    userProfileLimit: 1400,
    distillCallsLastHour: 0,
  };
  return {
    runtime: "WEB_HTTP",
    getHealth: vi.fn(),
    createScan: vi.fn(),
    listScans: vi.fn(),
    submitFeedback: vi.fn(),
    listThreats: vi.fn(),
    getProviderSettings: vi.fn(async () => defaultSettings),
    updateProviderSettings: vi.fn(async () => defaultSettings),
    connectCliProvider: vi.fn(),
    startCliLogin: vi.fn(),
    testProviderConnection: vi.fn(),
    listProviderModels: vi.fn(async () => ({
      ok: true,
      protocol: "OpenAI-Compatible JSON",
      models: [
        { id: "gpt-4.1-mini", label: "GPT-4.1 mini" },
        { id: "gpt-4o-mini" },
      ],
    })),
    triageUrl: vi.fn(),
    testLayaConnection: vi.fn(),
    getLearningOverview: vi.fn(async () => learningOverview),
    updateLearningSettings: vi.fn(),
    listLearningSkills: vi.fn(),
    getLearningSkill: vi.fn(),
    updateLearningSkill: vi.fn(),
    deleteLearningSkill: vi.fn(),
    getLearningMemories: vi.fn(),
    updateLearningMemory: vi.fn(),
    listLearningProposals: vi.fn(),
    approveLearningProposal: vi.fn(),
    rejectLearningProposal: vi.fn(),
    rollbackLearningRevision: vi.fn(),
    teachVergil: vi.fn(),
    triggerLearningReview: vi.fn(),
    listLearningTimeline: vi.fn(),
    searchLearningEpisodes: vi.fn(),
    ...overrides,
  };
}

describe("evaluateAiConnection", () => {
  it("reports disconnected when API key or config missing on cloud endpoints and connected for local or CLI", () => {
    expect(evaluateAiConnection(makeSettings()).status).toBe("disconnected");

    const cloudNoKey = makeSettings({
      openaiCompat: {
        baseUrl: "https://api.openai.com/v1",
        model: "gpt-4o-mini",
        hasApiKey: false,
      },
    });
    expect(evaluateAiConnection(cloudNoKey).status).toBe("disconnected");

    const cloudWithKey = makeSettings({
      openaiCompat: {
        baseUrl: "https://generativelanguage.googleapis.com/v1beta",
        model: "gemini-2.5-flash",
        hasApiKey: true,
        apiKeyHint: "AIza...1234",
      },
    });
    expect(evaluateAiConnection(cloudWithKey).status).toBe("connected");

    const localOllama = makeSettings({
      openaiCompat: {
        baseUrl: "http://127.0.0.1:11434/v1",
        model: "qwen2.5:7b",
        hasApiKey: false,
      },
    });
    expect(isLocalAiEndpoint("http://127.0.0.1:11434/v1")).toBe(true);
    expect(evaluateAiConnection(localOllama).status).toBe("connected");

    const cliAuthed = makeSettings({
      defaultProvider: "CLI_ANTIGRAVITY",
      cliHarnesses: [
        {
          provider: "CLI_ANTIGRAVITY",
          binary: "agy",
          isAvailable: true,
          authStatus: "AUTHENTICATED",
          selectedModel: "gemini-3.8-flash-low",
          availableModels: ["gemini-3.8-flash-low"],
        },
      ],
    });
    expect(evaluateAiConnection(cliAuthed).status).toBe("connected");
  });
});

describe("ProviderSettingsView & AI connection banner", () => {
  it("hides model inputs initially, discovers models from API key, masks keys, and allows manual fallback", async () => {
    const updatedSettings = makeSettings({
      openaiCompat: {
        baseUrl: "https://generativelanguage.googleapis.com/v1beta",
        model: "gemini-2.5-flash",
        apiFormat: "GOOGLE_GEMINI",
        hasApiKey: true,
        apiKeyHint: "AIza...9999",
      },
    });
    const onSettingsChange = vi.fn();
    const updateMock = vi.fn(async () => updatedSettings);
    const listModelsMock = vi.fn(async () => ({
      ok: true,
      protocol: "Google Gemini Native",
      models: [
        { id: "gemini-2.5-flash", label: "Gemini 2.5 Flash" },
        { id: "gemini-2.5-pro", label: "Gemini 2.5 Pro" },
      ],
    }));
    const client = makeClient({
      updateProviderSettings: updateMock,
      listProviderModels: listModelsMock,
    });

    render(<ProviderSettingsView client={client} onSettingsChange={onSettingsChange} />);

    const apiKeyInput = (await screen.findByLabelText("API Key")) as HTMLInputElement;
    expect(apiKeyInput.type).toBe("password");
    // Initially no model fields shown until API key discovers models or manual entry clicked
    expect(screen.queryByLabelText("Model")).toBeNull();
    expect(screen.getByTestId("models-discovery-prompt")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Hiện API key" }));
    expect(apiKeyInput.type).toBe("text");
    fireEvent.click(screen.getByRole("button", { name: "Ẩn API key" }));
    expect(apiKeyInput.type).toBe("password");

    // Click Google Gemini preset -> fills Base URL without hardcoding any model
    fireEvent.click(screen.getByRole("button", { name: "Google Gemini" }));
    expect((screen.getByLabelText("Base URL") as HTMLInputElement).value).toBe(
      "https://generativelanguage.googleapis.com/v1beta",
    );
    expect(screen.getByTestId("detected-protocol-badge").textContent).toContain(
      "Google Gemini Native",
    );
    expect(screen.queryByLabelText("Model")).toBeNull();

    // Enter API key and click "Tải danh sách model"
    fireEvent.change(apiKeyInput, { target: { value: "AIzaSyTestKey9999" } });
    fireEvent.click(screen.getByRole("button", { name: "Tải danh sách model" }));

    await waitFor(() => {
      expect(listModelsMock).toHaveBeenCalledWith(
        {
          baseUrl: "https://generativelanguage.googleapis.com/v1beta",
          apiKey: "AIzaSyTestKey9999",
          apiFormat: "GOOGLE_GEMINI",
        },
        expect.anything(),
      );
    });

    const modelSelect = (await screen.findByLabelText("Model")) as HTMLSelectElement;
    expect(modelSelect.tagName).toBe("SELECT");
    expect(modelSelect.value).toBe("");
    fireEvent.change(modelSelect, { target: { value: "gemini-2.5-flash" } });

    fireEvent.submit(modelSelect.closest("form")!);

    await waitFor(() => {
      expect(updateMock).toHaveBeenCalledTimes(1);
    });
    expect(onSettingsChange).toHaveBeenCalledWith(updatedSettings);
    const savedApiKeyInput = screen.getByLabelText("API Key") as HTMLInputElement;
    expect(savedApiKeyInput.type).toBe("password");
    expect(savedApiKeyInput.value).toBe("");

    // Switch to manual entry and verify text input appears
    fireEvent.click(screen.getByRole("button", { name: "Nhập thủ công" }));
    expect((screen.getByLabelText("Model") as HTMLInputElement).tagName).toBe("INPUT");

    // Switch Laya to HTTP API and verify its API key input is masked and toggleable
    fireEvent.click(screen.getByRole("button", { name: "HTTP API" }));
    const layaKeyInput = screen.getByLabelText("API Key", {
      selector: "#laya-api-key",
    }) as HTMLInputElement;
    expect(layaKeyInput.type).toBe("password");
    fireEvent.click(screen.getByRole("button", { name: "Hiện Laya API key" }));
    expect(layaKeyInput.type).toBe("text");
  });

  it("clears stale Bedrock models when switching to another provider preset and shows custom format selector", async () => {
    const staleBedrockSettings = makeSettings({
      openaiCompat: {
        baseUrl: "https://bedrock-runtime.ap-southeast-1.amazonaws.com",
        model: "apac.amazon.nova-lite-v1:0",
        visionModel: "apac.amazon.nova-pro-v1:0",
        hasApiKey: false,
      },
    });
    const client = makeClient({
      getProviderSettings: vi.fn(async () => staleBedrockSettings),
    });

    render(<ProviderSettingsView client={client} />);
    const modelBefore = (await screen.findByLabelText("Model")) as HTMLInputElement;
    expect(modelBefore.value).toBe("apac.amazon.nova-lite-v1:0");

    // Switching to OpenAI wipes old Nova models and waits for live discovery / key
    fireEvent.click(screen.getByRole("button", { name: "OpenAI" }));
    expect((screen.getByLabelText("Base URL") as HTMLInputElement).value).toBe(
      "https://api.openai.com/v1",
    );
    expect(screen.queryByLabelText("Model")).toBeNull();
    expect(screen.getByTestId("models-discovery-prompt")).toBeTruthy();

    // Switching to Tùy chỉnh exposes protocol selector & manual fallback
    fireEvent.click(screen.getByRole("button", { name: "Tùy chỉnh" }));
    expect(screen.getByLabelText("Chuẩn giao thức")).toBeTruthy();
  });

  it("shows AI disconnection banner in main app shell and navigates to Kết nối AI", async () => {
    const client = makeClient();
    render(<App injectedClient={client} />);

    const banner = await screen.findByTestId("ai-disconnected-banner");
    expect(banner.textContent).toContain("Chưa kết nối tới AI");

    fireEvent.click(screen.getByRole("button", { name: "Kết nối AI ngay" }));
    await waitFor(() => {
      const heading = screen.getByRole("heading", { name: "Kết nối AI" });
      expect(heading).toBeTruthy();
    });
    expect(screen.queryByTestId("ai-disconnected-banner")).toBeNull();
  });

  it("keeps AI connected across tab switches and ignores transient 429 RATE_LIMITED", async () => {
    const connectedSettings = makeSettings({
      openaiCompat: {
        baseUrl: "http://127.0.0.1:11434/v1",
        model: "qwen2.5:7b",
        hasApiKey: false,
      },
    });
    const getProviderSettingsMock = vi.fn(async () => connectedSettings);
    const connectedClient = makeClient({
      getProviderSettings: getProviderSettingsMock,
    });

    render(<App injectedClient={connectedClient} />);
    await waitFor(() => {
      expect(getProviderSettingsMock).toHaveBeenCalledTimes(1);
    });
    expect(screen.queryByTestId("ai-disconnected-banner")).toBeNull();

    // Switching tabs once connected must not spam getProviderSettings.
    fireEvent.click(screen.getByRole("button", { name: "Kiểm tra" }));
    fireEvent.click(screen.getByRole("button", { name: "Lịch sử" }));
    fireEvent.click(screen.getByRole("button", { name: "Giám sát" }));
    expect(getProviderSettingsMock).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId("ai-disconnected-banner")).toBeNull();

    cleanup();

    // Transient 429 RATE_LIMITED must not trigger "Không kết nối được dịch vụ nền Vergil".
    const rateLimitedClient = makeClient({
      getProviderSettings: vi.fn(async () => {
        throw new VergilApiError({
          status: 429,
          code: "RATE_LIMITED",
          message: "too many requests",
        });
      }),
    });
    render(<App injectedClient={rateLimitedClient} />);
    await waitFor(() => {
      expect(rateLimitedClient.getProviderSettings).toHaveBeenCalledTimes(1);
    });
    expect(screen.queryByTestId("ai-disconnected-banner")).toBeNull();
  });
});
