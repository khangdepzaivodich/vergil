import {
  AlertCircle,
  CheckCircle2,
  Eye,
  EyeOff,
  KeyRound,
  Loader2,
  LogIn,
  Plug,
  RefreshCw,
  Terminal,
  XCircle,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { SelectDropdown } from "../components/SelectDropdown.js";
import { isLocalAiEndpoint } from "../lib/aiConnection.js";
import {
  VergilApiError,
  type AgentKind,
  type ApiFormat,
  type CliAuthStatus,
  type CliHarnessStatus,
  type LayaMode,
  type ProviderKind,
  type ProviderModelOption,
  type ProviderSettingsResponse,
  type TestLayaResponse,
  type TestProviderResponse,
  type VergilClient,
} from "@vergil/contracts";

interface Props {
  client: VergilClient;
  onSettingsChange?: (settings: ProviderSettingsResponse) => void;
}

interface ApiProviderPreset {
  id: string;
  label: string;
  baseUrl: string;
  keyPlaceholder: string;
  apiFormat: ApiFormat;
}

const API_PROVIDER_PRESETS: ReadonlyArray<ApiProviderPreset> = [
  {
    id: "openai",
    label: "OpenAI",
    baseUrl: "https://api.openai.com/v1",
    keyPlaceholder: "sk-...",
    apiFormat: "OPENAI_CHAT",
  },
  {
    id: "gemini",
    label: "Google Gemini",
    baseUrl: "https://generativelanguage.googleapis.com/v1beta",
    keyPlaceholder: "AIza...",
    apiFormat: "GOOGLE_GEMINI",
  },
  {
    id: "anthropic",
    label: "Anthropic Claude",
    baseUrl: "https://api.anthropic.com/v1",
    keyPlaceholder: "sk-ant-...",
    apiFormat: "ANTHROPIC_MESSAGES",
  },
  {
    id: "openrouter",
    label: "OpenRouter",
    baseUrl: "https://openrouter.ai/api/v1",
    keyPlaceholder: "sk-or-...",
    apiFormat: "OPENAI_CHAT",
  },
  {
    id: "groq",
    label: "Groq",
    baseUrl: "https://api.groq.com/openai/v1",
    keyPlaceholder: "gsk_...",
    apiFormat: "OPENAI_CHAT",
  },
  {
    id: "deepseek",
    label: "DeepSeek",
    baseUrl: "https://api.deepseek.com/v1",
    keyPlaceholder: "sk-...",
    apiFormat: "OPENAI_CHAT",
  },
  {
    id: "bedrock",
    label: "Amazon Bedrock",
    baseUrl: "https://bedrock-runtime.ap-southeast-1.amazonaws.com",
    keyPlaceholder: "ABSK...",
    apiFormat: "BEDROCK_CONVERSE",
  },
  {
    id: "azure",
    label: "Azure OpenAI",
    baseUrl:
      "https://<resource>.openai.azure.com/openai/deployments/<deployment>?api-version=2024-10-21",
    keyPlaceholder: "azure-api-key",
    apiFormat: "AZURE_OPENAI",
  },
  {
    id: "ollama",
    label: "Ollama (Local)",
    baseUrl: "http://127.0.0.1:11434/v1",
    keyPlaceholder: "Không bắt buộc (local)",
    apiFormat: "OPENAI_CHAT",
  },
  {
    id: "custom",
    label: "Tùy chỉnh",
    baseUrl: "",
    keyPlaceholder: "API key...",
    apiFormat: "AUTO",
  },
];

const API_FORMAT_OPTIONS: ReadonlyArray<{ value: ApiFormat; label: string }> = [
  { value: "AUTO", label: "Tự động nhận diện (khuyên dùng)" },
  { value: "OPENAI_CHAT", label: "OpenAI-Compatible (/chat/completions · Bearer)" },
  { value: "OPENAI_RESPONSES", label: "OpenAI Responses (/responses · Bearer)" },
  { value: "ANTHROPIC_MESSAGES", label: "Anthropic Messages (/messages · x-api-key)" },
  { value: "GOOGLE_GEMINI", label: "Google Gemini Native (x-goog-api-key)" },
  { value: "AZURE_OPENAI", label: "Azure OpenAI (api-key)" },
  { value: "BEDROCK_CONVERSE", label: "Amazon Bedrock Converse" },
];

function detectProtocolLabel(rawUrl: string, apiFormat: ApiFormat = "AUTO"): string | null {
  switch (apiFormat) {
    case "OPENAI_CHAT":
      return "OpenAI-Compatible JSON";
    case "OPENAI_RESPONSES":
      return "OpenAI Responses";
    case "ANTHROPIC_MESSAGES":
      return "Anthropic Messages";
    case "GOOGLE_GEMINI":
      return "Google Gemini Native";
    case "AZURE_OPENAI":
      return "Azure OpenAI";
    case "BEDROCK_CONVERSE":
      return "Amazon Bedrock";
    case "AUTO":
      break;
  }
  const pathOnly = (rawUrl.trim().split("?")[0] ?? "").replace(/\/+$/, "");
  if (!pathOnly) return null;
  const lower = pathOnly.toLowerCase();
  const hasOpenAiCompatPath =
    lower.includes("/openai") || lower.endsWith("/chat/completions");

  if (
    (lower.includes("bedrock-runtime.") && !hasOpenAiCompatPath) ||
    lower.endsWith("/converse")
  ) {
    return "Amazon Bedrock";
  }
  if (
    (lower.includes("generativelanguage.googleapis.com") && !hasOpenAiCompatPath) ||
    lower.includes(":generatecontent")
  ) {
    return "Google Gemini Native";
  }
  if (
    (lower.includes("anthropic.com") && !hasOpenAiCompatPath) ||
    lower.endsWith("/messages")
  ) {
    return "Anthropic Messages";
  }
  if (lower.endsWith("/responses")) {
    return "OpenAI Responses";
  }
  if (
    lower.includes(".openai.azure.com") ||
    lower.includes(".cognitiveservices.azure.com")
  ) {
    return "Azure OpenAI";
  }
  return "OpenAI-Compatible JSON";
}

function isDiscoverableUrl(rawUrl: string): boolean {
  const trimmed = rawUrl.trim();
  return (
    (trimmed.startsWith("http://") || trimmed.startsWith("https://")) &&
    !trimmed.includes("<resource>") &&
    !trimmed.includes("<deployment>")
  );
}

const CLI_PROVIDERS: ReadonlyArray<{ value: ProviderKind; label: string }> = [
  { value: "CLI_ANTIGRAVITY", label: "Antigravity CLI" },
  { value: "CLI_CODEX", label: "Codex CLI" },
  { value: "CLI_CLAUDE", label: "Claude CLI" },
];

const ALL_PROVIDERS: ReadonlyArray<{ value: ProviderKind; label: string }> = [
  { value: "OPENAI_COMPATIBLE", label: "API Key (Mọi nhà cung cấp AI)" },
  ...CLI_PROVIDERS,
];

const AGENT_ROWS: ReadonlyArray<{ kind: AgentKind; label: string }> = [
  { kind: "DOMAIN", label: "Domain" },
  { kind: "CONTENT_CHAT", label: "Content & Chat" },
  { kind: "FORM_VISUAL", label: "Form / Visual" },
  { kind: "EXPLAINER", label: "Explainer" },
];

function authBadge(
  _isActive: boolean,
  status: CliAuthStatus,
): { text: string; className: string } {
  switch (status) {
    case "AUTHENTICATED":
      return {
        text: "Sẵn sàng",
        className: "border-emerald-200 bg-emerald-50 text-emerald-700 font-medium",
      };
    case "NEEDS_LOGIN":
      return {
        text: "Cần đăng nhập",
        className: "border-amber-200 bg-amber-50 text-amber-800",
      };
    case "UNAVAILABLE":
      return {
        text: "Không khả dụng",
        className: "border-rose-200 bg-rose-50 text-rose-700",
      };
    case "NOT_INSTALLED":
      return {
        text: "Chưa cài",
        className: "border-zinc-200 bg-zinc-50 text-zinc-500",
      };
  }
}

const settingsCache = new WeakMap<VergilClient, ProviderSettingsResponse>();

export function ProviderSettingsView({ client, onSettingsChange }: Props) {
  const initialCached = settingsCache.get(client) ?? null;

  const [settings, setSettings] = useState<ProviderSettingsResponse | null>(initialCached);
  const [loading, setLoading] = useState(initialCached === null);
  const [refreshing, setRefreshing] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);

  const [defaultProvider, setDefaultProvider] = useState<ProviderKind>(
    initialCached?.defaultProvider ?? "OPENAI_COMPATIBLE",
  );
  const [showOpenAiForm, setShowOpenAiForm] = useState(
    initialCached?.defaultProvider === "OPENAI_COMPATIBLE",
  );
  const [selectedPresetId, setSelectedPresetId] = useState<string>("custom");
  const [baseUrl, setBaseUrl] = useState(initialCached?.openaiCompat.baseUrl ?? "");
  const [apiFormat, setApiFormat] = useState<ApiFormat>(
    initialCached?.openaiCompat.apiFormat ?? "AUTO",
  );
  const [apiKey, setApiKey] = useState("");
  const [showApiKey, setShowApiKey] = useState(false);
  const [model, setModel] = useState(initialCached?.openaiCompat.model ?? "");
  const [visionModel, setVisionModel] = useState(initialCached?.openaiCompat.visionModel ?? "");
  const [discoveredModels, setDiscoveredModels] = useState<ProviderModelOption[]>([]);
  const [discoveringModels, setDiscoveringModels] = useState(false);
  const [modelsStatus, setModelsStatus] = useState<{ ok: boolean; text: string } | null>(null);
  const [modelSearch, setModelSearch] = useState("");
  const [manualModelMode, setManualModelMode] = useState(false);
  const [showFormatSelector, setShowFormatSelector] = useState(false);
  const lastDiscoveryKeyRef = useRef<string>("");
  const discoveryAbortRef = useRef<AbortController | null>(null);
  const [overrides, setOverrides] = useState<Partial<Record<AgentKind, ProviderKind>>>(
    initialCached?.agentOverrides ?? {},
  );

  const [layaEnabled, setLayaEnabled] = useState(initialCached?.layaTriage.enabled ?? false);
  const [layaMode, setLayaMode] = useState<LayaMode>(
    initialCached?.layaTriage.mode ?? "LOCAL_EMBEDDED",
  );
  const [layaVariant, setLayaVariant] = useState(
    initialCached?.layaTriage.variant || "multilingual",
  );
  const [layaBaseUrl, setLayaBaseUrl] = useState(initialCached?.layaTriage.baseUrl ?? "");
  const [layaApiKey, setLayaApiKey] = useState("");
  const [showLayaApiKey, setShowLayaApiKey] = useState(false);
  const [layaModel, setLayaModel] = useState(initialCached?.layaTriage.model ?? "");
  const [layaThreshold, setLayaThreshold] = useState(
    initialCached ? String(initialCached.layaTriage.threshold) : "0.45",
  );

  const [connectingProvider, setConnectingProvider] = useState<ProviderKind | null>(null);
  const [waitingLoginProvider, setWaitingLoginProvider] = useState<ProviderKind | null>(null);
  const [updatingModelProvider, setUpdatingModelProvider] = useState<ProviderKind | null>(null);
  const [saving, setSaving] = useState(false);
  const [testingProvider, setTestingProvider] = useState<ProviderKind | null>(null);
  const [testingLaya, setTestingLaya] = useState(false);
  const [notice, setNotice] = useState<{ kind: "success" | "error"; text: string } | null>(null);
  const [testResult, setTestResult] = useState<TestProviderResponse | null>(null);
  const [layaTestResult, setLayaTestResult] = useState<TestLayaResponse | null>(null);

  const applySettings = useCallback(
    (res: ProviderSettingsResponse) => {
      settingsCache.set(client, res);
      setSettings(res);
      setDefaultProvider(res.defaultProvider);
      setShowOpenAiForm(res.defaultProvider === "OPENAI_COMPATIBLE");
      setBaseUrl(res.openaiCompat.baseUrl);
      setApiFormat(res.openaiCompat.apiFormat ?? "AUTO");
      setModel(res.openaiCompat.model);
      setVisionModel(res.openaiCompat.visionModel ?? "");
      setOverrides(res.agentOverrides);
      setLayaEnabled(res.layaTriage.enabled);
      setLayaMode(res.layaTriage.mode);
      setLayaVariant(res.layaTriage.variant || "multilingual");
      setLayaBaseUrl(res.layaTriage.baseUrl);
      setLayaModel(res.layaTriage.model ?? "");
      setLayaThreshold(String(res.layaTriage.threshold));
      onSettingsChange?.(res);
    },
    [client, onSettingsChange],
  );

  const loadSettings = useCallback(
    async (options?: { refresh?: boolean; initial?: boolean; signal?: AbortSignal }) => {
      if (options?.initial) {
        setLoading(true);
      } else {
        setRefreshing(true);
      }
      setLoadError(null);
      try {
        const res = await client.getProviderSettings(
          options?.signal,
          options?.refresh ? { refresh: true } : undefined,
        );
        applySettings(res);
      } catch (err: unknown) {
        if (options?.signal?.aborted) return;
        if (err instanceof VergilApiError) {
          setLoadError(`${err.code}: ${err.message}`);
        } else {
          setLoadError(err instanceof Error ? err.message : "Không thể tải cấu hình.");
        }
      } finally {
        if (!options?.signal?.aborted) {
          setLoading(false);
          setRefreshing(false);
        }
      }
    },
    [applySettings, client],
  );

  useEffect(() => {
    const controller = new AbortController();
    void loadSettings({
      initial: !settingsCache.has(client),
      refresh: false,
      signal: controller.signal,
    });
    return () => controller.abort();
  }, [client, loadSettings]);

  const handleConnectCli = useCallback(
    async (provider: ProviderKind, selectedModel?: string) => {
      setConnectingProvider(provider);
      setNotice(null);
      setTestResult(null);
      try {
        const payload =
          selectedModel && selectedModel.trim().length > 0
            ? { provider, model: selectedModel.trim() }
            : { provider };
        const res = await client.connectCliProvider(payload);
        if (res.ok && res.settings) {
          applySettings(res.settings);
          setWaitingLoginProvider(null);
          setNotice({ kind: "success", text: res.message });
        } else {
          setNotice({ kind: "error", text: res.message });
          await loadSettings({ refresh: true });
        }
      } catch (err: unknown) {
        if (err instanceof VergilApiError) {
          setNotice({ kind: "error", text: `${err.code}: ${err.message}` });
        } else {
          setNotice({
            kind: "error",
            text: err instanceof Error ? err.message : "Không thể kết nối CLI.",
          });
        }
      } finally {
        setConnectingProvider(null);
      }
    },
    [applySettings, client, loadSettings],
  );

  // Auto-poll after launching native CLI OAuth login and auto-connect once authenticated
  useEffect(() => {
    if (waitingLoginProvider === null) return;
    let cancelled = false;
    let attempts = 0;
    const maxAttempts = 45;
    const targetProvider = waitingLoginProvider;

    const timer = window.setInterval(() => {
      attempts += 1;
      if (attempts > maxAttempts) {
        window.clearInterval(timer);
        if (!cancelled) {
          setWaitingLoginProvider(null);
          setNotice({
            kind: "error",
            text: "Hết thời gian chờ đăng nhập. Hãy bấm Quét lại sau khi đăng nhập xong.",
          });
        }
        return;
      }

      void client
        .getProviderSettings(undefined, { refresh: true })
        .then((fresh) => {
          if (cancelled) return;
          applySettings(fresh);
          const item = fresh.cliHarnesses.find((c) => c.provider === targetProvider);
          if (item?.authStatus === "AUTHENTICATED") {
            window.clearInterval(timer);
            setWaitingLoginProvider(null);
            void handleConnectCli(targetProvider, item.selectedModel);
          }
        })
        .catch(() => {
          // Transient poll failure; retry on next tick
        });
    }, 2000);

    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [applySettings, client, handleConnectCli, waitingLoginProvider]);

  async function handleStartLogin(provider: ProviderKind) {
    setConnectingProvider(provider);
    setNotice(null);
    setTestResult(null);
    try {
      const res = await client.startCliLogin({ provider });
      if (res.authStatus === "AUTHENTICATED") {
        await handleConnectCli(provider);
        return;
      }
      if (res.started) {
        setWaitingLoginProvider(provider);
        setNotice({ kind: "success", text: res.message });
      } else {
        setNotice({ kind: "error", text: res.message });
      }
    } catch (err: unknown) {
      setNotice({
        kind: "error",
        text: err instanceof Error ? err.message : "Không thể mở luồng đăng nhập.",
      });
    } finally {
      setConnectingProvider(null);
    }
  }

  async function handleCliModelChange(provider: ProviderKind, nextModel: string) {
    setUpdatingModelProvider(provider);
    setNotice(null);
    try {
      const updated = await client.updateProviderSettings({
        cliModels: { [provider]: nextModel },
      });
      applySettings(updated);
      setNotice({ kind: "success", text: `Đã đổi model sang ${nextModel}.` });
    } catch (err: unknown) {
      setNotice({
        kind: "error",
        text: err instanceof Error ? err.message : "Không thể đổi model CLI.",
      });
    } finally {
      setUpdatingModelProvider(null);
    }
  }

  const fetchProviderModels = useCallback(
    async (opts?: { baseUrl?: string; apiKey?: string; apiFormat?: ApiFormat }) => {
      const targetUrl = (opts?.baseUrl ?? baseUrl).trim();
      const targetKey = (opts?.apiKey ?? apiKey).trim();
      const targetFormat = opts?.apiFormat ?? apiFormat;
      if (!isDiscoverableUrl(targetUrl)) {
        setModelsStatus({
          ok: false,
          text: "Hãy nhập Base URL hợp lệ (https://...) trước khi tải danh sách model.",
        });
        return;
      }

      discoveryAbortRef.current?.abort();
      const controller = new AbortController();
      discoveryAbortRef.current = controller;
      setDiscoveringModels(true);
      setModelsStatus(null);
      try {
        const payload: { baseUrl: string; apiKey?: string; apiFormat?: ApiFormat } = {
          baseUrl: targetUrl,
          apiFormat: targetFormat,
        };
        if (targetKey.length > 0) {
          payload.apiKey = targetKey;
        }
        const res = await client.listProviderModels(payload, controller.signal);
        if (controller.signal.aborted) return;
        if (res.ok && res.models.length > 0) {
          setDiscoveredModels(res.models);
          setManualModelMode(false);
          setModelsStatus({
            ok: true,
            text: `Tìm thấy ${res.models.length} model khả dụng (${res.protocol}).`,
          });
        } else {
          setDiscoveredModels([]);
          setModelsStatus({
            ok: false,
            text:
              res.message ??
              "Không tìm thấy danh sách model tự động; bạn có thể nhập tên model thủ công.",
          });
        }
      } catch (err: unknown) {
        if (controller.signal.aborted) return;
        setDiscoveredModels([]);
        setModelsStatus({
          ok: false,
          text:
            err instanceof Error
              ? err.message
              : "Không thể tải danh sách model từ nhà cung cấp.",
        });
      } finally {
        if (!controller.signal.aborted) {
          setDiscoveringModels(false);
        }
      }
    },
    [apiFormat, apiKey, baseUrl, client],
  );

  useEffect(() => {
    return () => {
      discoveryAbortRef.current?.abort();
    };
  }, []);

  useEffect(() => {
    if (!showOpenAiForm || loading) return;
    const trimmedUrl = baseUrl.trim();
    const trimmedKey = apiKey.trim();
    if (!isDiscoverableUrl(trimmedUrl)) return;
    if (trimmedKey.length < 8 && !isLocalAiEndpoint(trimmedUrl)) return;

    const dedupKey = `${trimmedUrl}|${trimmedKey}|${apiFormat}`;
    if (dedupKey === lastDiscoveryKeyRef.current) return;

    const timer = window.setTimeout(() => {
      lastDiscoveryKeyRef.current = dedupKey;
      void fetchProviderModels({
        baseUrl: trimmedUrl,
        apiKey: trimmedKey,
        apiFormat,
      });
    }, 600);

    return () => window.clearTimeout(timer);
  }, [apiFormat, apiKey, baseUrl, fetchProviderModels, loading, showOpenAiForm]);

  function handleApplyPreset(preset: ApiProviderPreset) {
    discoveryAbortRef.current?.abort();
    lastDiscoveryKeyRef.current = "";
    setDefaultProvider("OPENAI_COMPATIBLE");
    setShowOpenAiForm(true);
    setSelectedPresetId(preset.id);
    setApiFormat(preset.apiFormat);
    setShowFormatSelector(preset.id === "custom");
    setNotice(null);
    setTestResult(null);
    setDiscoveredModels([]);
    setModelsStatus(null);
    setModelSearch("");
    setManualModelMode(false);

    if (preset.id === "custom") {
      setBaseUrl("");
      setModel("");
      setVisionModel("");
      return;
    }

    const savedUrl = (settings?.openaiCompat.baseUrl ?? "").trim().toLowerCase();
    setBaseUrl(preset.baseUrl);
    if (preset.baseUrl.toLowerCase() !== savedUrl) {
      setModel("");
      setVisionModel("");
    }
  }

  async function handleSelectOpenAi() {
    setDefaultProvider("OPENAI_COMPATIBLE");
    setShowOpenAiForm(true);
    setNotice(null);
    setTestResult(null);
    if (baseUrl.trim().length > 0 && model.trim().length > 0) {
      try {
        const updated = await client.updateProviderSettings({
          defaultProvider: "OPENAI_COMPATIBLE",
        });
        applySettings(updated);
        setNotice({ kind: "success", text: "Đã chuyển sang API Key (Mọi nhà cung cấp AI)." });
      } catch (err: unknown) {
        setNotice({
          kind: "error",
          text: err instanceof Error ? err.message : "Không thể chuyển provider.",
        });
      }
    }
  }

  async function handleSave(e: React.FormEvent) {
    e.preventDefault();
    setSaving(true);
    setNotice(null);
    setTestResult(null);
    setLayaTestResult(null);
    try {
      const openaiCompat: {
        baseUrl?: string;
        apiKey?: string;
        model?: string;
        visionModel?: string;
        apiFormat?: ApiFormat;
      } = {
        baseUrl: baseUrl.trim(),
        model: model.trim(),
        visionModel: visionModel.trim(),
        apiFormat,
      };
      if (apiKey.trim().length > 0) {
        openaiCompat.apiKey = apiKey.trim();
      }

      const parsedThreshold = Number.parseFloat(layaThreshold);
      const layaTriage: {
        enabled: boolean;
        mode: LayaMode;
        variant: string;
        baseUrl: string;
        model: string;
        threshold?: number;
        apiKey?: string;
      } = {
        enabled: layaEnabled,
        mode: layaMode,
        variant: layaVariant,
        baseUrl: layaBaseUrl.trim(),
        model: layaModel.trim(),
      };
      if (Number.isFinite(parsedThreshold)) {
        layaTriage.threshold = parsedThreshold;
      }
      if (layaApiKey.trim().length > 0) {
        layaTriage.apiKey = layaApiKey.trim();
      }

      const updated = await client.updateProviderSettings({
        defaultProvider,
        agentOverrides: overrides,
        openaiCompat,
        layaTriage,
      });
      applySettings(updated);
      setApiKey("");
      setLayaApiKey("");
      setShowApiKey(false);
      setShowLayaApiKey(false);
      setNotice({ kind: "success", text: "Đã lưu cấu hình." });
    } catch (err: unknown) {
      if (err instanceof VergilApiError) {
        setNotice({ kind: "error", text: `${err.code}: ${err.message}` });
      } else {
        setNotice({
          kind: "error",
          text: err instanceof Error ? err.message : "Không thể lưu cấu hình.",
        });
      }
    } finally {
      setSaving(false);
    }
  }

  async function handleTest(provider: ProviderKind) {
    setTestingProvider(provider);
    setTestResult(null);
    try {
      if (provider === "OPENAI_COMPATIBLE") {
        const hasPendingEdits =
          apiKey.trim().length > 0 ||
          baseUrl.trim() !== (settings?.openaiCompat.baseUrl ?? "") ||
          model.trim() !== (settings?.openaiCompat.model ?? "") ||
          visionModel.trim() !== (settings?.openaiCompat.visionModel ?? "") ||
          apiFormat !== (settings?.openaiCompat.apiFormat ?? "AUTO") ||
          defaultProvider !== settings?.defaultProvider;
        if (hasPendingEdits && baseUrl.trim().length > 0 && model.trim().length > 0) {
          const openaiCompat: {
            baseUrl?: string;
            apiKey?: string;
            model?: string;
            visionModel?: string;
            apiFormat?: ApiFormat;
          } = {
            baseUrl: baseUrl.trim(),
            model: model.trim(),
            visionModel: visionModel.trim(),
            apiFormat,
          };
          if (apiKey.trim().length > 0) {
            openaiCompat.apiKey = apiKey.trim();
          }
          const updated = await client.updateProviderSettings({
            defaultProvider: "OPENAI_COMPATIBLE",
            agentOverrides: overrides,
            openaiCompat,
          });
          applySettings(updated);
          setApiKey("");
          setShowApiKey(false);
        }
      }
      const res = await client.testProviderConnection({ provider });
      setTestResult(res);
    } catch (err: unknown) {
      setTestResult({
        ok: false,
        provider,
        latencyMs: 0,
        message: err instanceof Error ? err.message : "Kiểm tra kết nối thất bại",
      });
    } finally {
      setTestingProvider(null);
    }
  }

  async function handleTestLaya() {
    setTestingLaya(true);
    setLayaTestResult(null);
    try {
      const res = await client.testLayaConnection();
      setLayaTestResult(res);
      if (res.ok) {
        const refreshed = await client.getProviderSettings();
        applySettings(refreshed);
      }
    } catch (err: unknown) {
      setLayaTestResult({
        ok: false,
        latencyMs: 0,
        message: err instanceof Error ? err.message : "Không thể chạy Laya",
      });
    } finally {
      setTestingLaya(false);
    }
  }

  function handleOverrideChange(agent: AgentKind, value: string) {
    setOverrides((prev) => {
      const next = { ...prev };
      if (value === "") {
        delete next[agent];
      } else {
        next[agent] = value as ProviderKind;
      }
      return next;
    });
  }

  const filteredModels = useMemo(() => {
    const q = modelSearch.trim().toLowerCase();
    if (!q) return discoveredModels;
    return discoveredModels.filter(
      (item) =>
        item.id.toLowerCase().includes(q) ||
        (item.label?.toLowerCase().includes(q) ?? false),
    );
  }, [discoveredModels, modelSearch]);

  if (loading && settings === null) {
    return (
      <div
        role="status"
        aria-busy="true"
        className="space-y-3 rounded-lg border border-zinc-200 p-5"
      >
        {[0, 1, 2, 3].map((i) => (
          <div key={i} className="h-12 animate-pulse rounded bg-zinc-100" />
        ))}
      </div>
    );
  }

  if (loadError && settings === null) {
    return (
      <div
        role="alert"
        className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-rose-200 bg-rose-50 px-4 py-3 text-xs text-rose-900"
      >
        <div className="flex items-start gap-2.5">
          <AlertCircle className="mt-0.5 h-4 w-4 shrink-0 text-rose-600" aria-hidden="true" />
          <span>{loadError}</span>
        </div>
        <button
          type="button"
          onClick={() => void loadSettings({ refresh: true })}
          className="inline-flex items-center gap-1.5 rounded-md border border-rose-300 bg-white px-2.5 py-1 text-xs font-medium text-rose-900 hover:bg-rose-100/60"
        >
          <RefreshCw className="h-3.5 w-3.5" aria-hidden="true" />
          <span>Thử lại</span>
        </button>
      </div>
    );
  }

  const cliMap = new Map<ProviderKind, CliHarnessStatus>();
  for (const item of settings?.cliHarnesses ?? []) {
    cliMap.set(item.provider, item);
  }
  const openAiActive = defaultProvider === "OPENAI_COMPATIBLE";

  return (
    <form onSubmit={handleSave} className="space-y-6">
      <section className="space-y-2.5">
        <div className="flex items-center justify-between gap-3">
          <div>
            <h2 className="text-[13px] font-semibold text-zinc-900">Provider phân tích</h2>
            <p className="mt-0.5 text-xs text-zinc-500">
              Đang sử dụng:{" "}
              <span className="font-medium text-zinc-800">
                {defaultProvider === "OPENAI_COMPATIBLE"
                  ? "API Key (Mọi nhà cung cấp AI)"
                  : CLI_PROVIDERS.find((p) => p.value === defaultProvider)?.label ??
                    defaultProvider}
              </span>
            </p>
          </div>
          <button
            type="button"
            onClick={() => void loadSettings({ refresh: true })}
            disabled={refreshing}
            className="inline-flex items-center gap-1.5 rounded-md border border-zinc-200 bg-white px-2.5 py-1 text-xs font-medium text-zinc-700 hover:bg-zinc-50 disabled:opacity-50"
          >
            <RefreshCw
              className={`h-3.5 w-3.5 text-zinc-500 ${refreshing ? "animate-spin" : ""}`}
              aria-hidden="true"
            />
            <span>{refreshing ? "Đang quét..." : "Quét lại CLI"}</span>
          </button>
        </div>

        <div className="space-y-2">
          {CLI_PROVIDERS.map(({ value, label }) => {
            const cli = cliMap.get(value);
            const authStatus: CliAuthStatus = cli?.authStatus ?? "NOT_INSTALLED";
            const isActive = defaultProvider === value;
            const isBusy = connectingProvider === value;
            const isWaitingLogin = waitingLoginProvider === value;
            const isTesting = testingProvider === value;
            const badge = authBadge(isActive, authStatus);
            const modelOptions = (cli?.availableModels ?? []).map((m) => ({
              value: m,
              label: m,
            }));

            return (
              <div
                key={value}
                className="rounded-lg border border-zinc-200 bg-white px-4 py-3 transition-colors"
              >
                <div className="flex flex-wrap items-center justify-between gap-3">
                  <div className="min-w-0 flex-1 space-y-1">
                    <div className="flex flex-wrap items-center gap-2">
                      <Terminal className="h-4 w-4 shrink-0 text-zinc-500" aria-hidden="true" />
                      <span className="text-[13px] font-medium text-zinc-900">{label}</span>
                      {cli?.binary && (
                        <span className="rounded bg-zinc-100 px-1.5 py-0.5 font-mono text-[11px] text-zinc-600">
                          {cli.binary}
                        </span>
                      )}
                      <span
                        className={`rounded-full border px-2 py-0.5 text-[11px] ${badge.className}`}
                      >
                        {badge.text}
                      </span>
                    </div>

                    {isWaitingLogin ? (
                      <p className="flex items-center gap-1.5 text-xs text-amber-800">
                        <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden="true" />
                        <span>Đang chờ đăng nhập trên trình duyệt...</span>
                      </p>
                    ) : cli?.accountLabel ? (
                      <p className="text-xs text-zinc-500">{cli.accountLabel}</p>
                    ) : cli?.statusMessage ? (
                      <p className="text-xs text-zinc-500">{cli.statusMessage}</p>
                    ) : null}
                  </div>

                  <div className="flex shrink-0 items-center gap-2">
                    {isWaitingLogin ? (
                      <button
                        type="button"
                        onClick={() => setWaitingLoginProvider(null)}
                        className="rounded-md border border-zinc-300 bg-white px-2.5 py-1.5 text-xs font-medium text-zinc-700 hover:bg-zinc-50"
                      >
                        Hủy chờ
                      </button>
                    ) : isActive ? (
                      <button
                        type="button"
                        onClick={() => void handleTest(value)}
                        disabled={isTesting}
                        className="inline-flex items-center gap-1.5 rounded-md border border-zinc-300 bg-white px-3 py-1.5 text-xs font-medium text-zinc-800 hover:bg-zinc-50 disabled:opacity-50"
                      >
                        {isTesting ? (
                          <Loader2 className="h-3.5 w-3.5 animate-spin text-zinc-500" aria-hidden="true" />
                        ) : (
                          <Plug className="h-3.5 w-3.5 text-zinc-500" aria-hidden="true" />
                        )}
                        <span>{isTesting ? "Đang kiểm tra..." : "Kiểm tra"}</span>
                      </button>
                    ) : authStatus === "AUTHENTICATED" ? (
                      <button
                        type="button"
                        onClick={() => void handleConnectCli(value, cli?.selectedModel)}
                        disabled={isBusy}
                        className="btn-accent inline-flex items-center gap-1.5 rounded-md px-3 py-1.5 text-xs font-medium disabled:opacity-50"
                      >
                        {isBusy && <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden="true" />}
                        <span>{isBusy ? "Đang kết nối..." : "Kết nối"}</span>
                      </button>
                    ) : authStatus === "NEEDS_LOGIN" ? (
                      <button
                        type="button"
                        onClick={() => void handleStartLogin(value)}
                        disabled={isBusy}
                        className="inline-flex items-center gap-1.5 rounded-md border border-zinc-900 bg-white px-3 py-1.5 text-xs font-medium text-zinc-900 hover:bg-zinc-50 disabled:opacity-50"
                      >
                        <LogIn className="h-3.5 w-3.5" aria-hidden="true" />
                        <span>{isBusy ? "Đang mở..." : "Đăng nhập"}</span>
                      </button>
                    ) : null}
                  </div>
                </div>

                {isActive && modelOptions.length > 0 && (
                  <div className="mt-3 flex flex-wrap items-center justify-between gap-2 border-t border-zinc-200/80 pt-2.5">
                    <span className="text-xs text-zinc-600">Model CLI</span>
                    <div className="flex items-center gap-2">
                      {updatingModelProvider === value && (
                        <Loader2 className="h-3.5 w-3.5 animate-spin text-zinc-500" aria-hidden="true" />
                      )}
                      <SelectDropdown
                        value={cli?.selectedModel ?? modelOptions[0]?.value ?? ""}
                        ariaLabel={`Chọn model cho ${label}`}
                        options={modelOptions}
                        onChange={(nextModel) => void handleCliModelChange(value, nextModel)}
                      />
                    </div>
                  </div>
                )}
              </div>
            );
          })}

          <div
            className="rounded-lg border border-zinc-200 bg-white px-4 py-3 transition-colors"
          >
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="min-w-0 flex-1 space-y-1">
                <div className="flex flex-wrap items-center gap-2">
                  <KeyRound className="h-4 w-4 shrink-0 text-zinc-500" aria-hidden="true" />
                  <span className="text-[13px] font-medium text-zinc-900">
                    API Key (Mọi nhà cung cấp AI)
                  </span>
                  {settings?.openaiCompat.hasApiKey && (
                    <span className="rounded bg-zinc-100 px-1.5 py-0.5 font-mono text-[11px] text-zinc-600">
                      {settings.openaiCompat.apiKeyHint ?? "đã lưu"}
                    </span>
                  )}
                </div>
                {settings?.openaiCompat.model && (
                  <p className="text-xs text-zinc-500">
                    {settings.openaiCompat.model}
                    {settings.openaiCompat.baseUrl ? ` · ${settings.openaiCompat.baseUrl}` : ""}
                  </p>
                )}
              </div>

              <div className="flex shrink-0 items-center gap-2">
                {openAiActive ? (
                  <button
                    type="button"
                    onClick={() => void handleTest("OPENAI_COMPATIBLE")}
                    disabled={testingProvider === "OPENAI_COMPATIBLE"}
                    className="inline-flex items-center gap-1.5 rounded-md border border-zinc-300 bg-white px-3 py-1.5 text-xs font-medium text-zinc-800 hover:bg-zinc-50 disabled:opacity-50"
                  >
                    <Plug className="h-3.5 w-3.5 text-zinc-500" aria-hidden="true" />
                    <span>
                      {testingProvider === "OPENAI_COMPATIBLE" ? "Đang kiểm tra..." : "Kiểm tra"}
                    </span>
                  </button>
                ) : (
                  <button
                    type="button"
                    onClick={() => void handleSelectOpenAi()}
                    className="rounded-md border border-zinc-300 bg-white px-3 py-1.5 text-xs font-medium text-zinc-800 hover:bg-zinc-50"
                  >
                    Sử dụng API Key
                  </button>
                )}
              </div>
            </div>

            {showOpenAiForm && (() => {
              const matchedPreset =
                API_PROVIDER_PRESETS.find(
                  (p) =>
                    p.id !== "custom" &&
                    baseUrl.trim().toLowerCase().startsWith(p.baseUrl.toLowerCase()),
                ) ??
                API_PROVIDER_PRESETS.find((p) => p.id === selectedPresetId);
              const protocolBadge = detectProtocolLabel(baseUrl, apiFormat);
              const activeKeyPlaceholder = settings?.openaiCompat.hasApiKey
                ? "Giữ nguyên khóa cũ"
                : matchedPreset?.keyPlaceholder ?? "sk-...";
              const showModelFields =
                discoveredModels.length > 0 ||
                manualModelMode ||
                model.trim().length > 0 ||
                visionModel.trim().length > 0;
              const usePickerDropdown = discoveredModels.length > 0 && !manualModelMode;
              const hasSavedCustomModel =
                model.trim().length > 0 &&
                !discoveredModels.some((m) => m.id === model.trim());
              const hasSavedCustomVision =
                visionModel.trim().length > 0 &&
                !discoveredModels.some((m) => m.id === visionModel.trim());

              return (
                <div className="mt-3 space-y-2.5 border-t border-zinc-200/80 pt-3">
                  <div className="space-y-1.5">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <span className="text-[11px] font-medium text-zinc-500">
                        Chọn nhanh nhà cung cấp (hoặc nhập URL bất kỳ)
                      </span>
                      <div className="flex items-center gap-1.5">
                        {protocolBadge && (
                          <span
                            data-testid="detected-protocol-badge"
                            className="rounded-full border border-zinc-200 bg-zinc-50 px-2 py-0.5 font-mono text-[10px] text-zinc-600"
                          >
                            Giao thức: {protocolBadge}
                          </span>
                        )}
                        <button
                          type="button"
                          onClick={() => setShowFormatSelector((v) => !v)}
                          className="text-[11px] font-medium text-zinc-500 underline-offset-2 hover:text-zinc-900 hover:underline"
                        >
                          {showFormatSelector ? "Ẩn giao thức" : "Đổi giao thức"}
                        </button>
                      </div>
                    </div>
                    <div className="flex flex-wrap gap-1.5">
                      {API_PROVIDER_PRESETS.map((preset) => {
                        const isSelected = matchedPreset?.id === preset.id;
                        return (
                          <button
                            key={preset.id}
                            type="button"
                            onClick={() => handleApplyPreset(preset)}
                            className={`rounded-md border px-2 py-1 text-[11px] font-medium transition-colors ${
                              isSelected
                                ? "border-zinc-900 bg-zinc-900 text-white dark:border-zinc-100 dark:bg-zinc-100 dark:text-zinc-900"
                                : "border-zinc-200 bg-zinc-50 text-zinc-700 hover:bg-zinc-100"
                            }`}
                          >
                            {preset.label}
                          </button>
                        );
                      })}
                    </div>
                  </div>

                  <div className="grid items-center gap-2 sm:grid-cols-3">
                    <label htmlFor="compat-base-url" className="text-xs text-zinc-700">
                      Base URL
                    </label>
                    <input
                      id="compat-base-url"
                      type="url"
                      value={baseUrl}
                      onChange={(e) => setBaseUrl(e.target.value)}
                      placeholder="https://api.openai.com/v1"
                      className="rounded-md border border-zinc-300 bg-white px-3 py-1.5 text-[13px] text-zinc-900 placeholder:text-zinc-400 focus:border-zinc-900 focus:ring-2 focus:ring-zinc-900/10 focus:outline-none sm:col-span-2"
                    />
                  </div>

                  {(showFormatSelector || apiFormat !== "AUTO") && (
                    <div className="grid items-center gap-2 sm:grid-cols-3">
                      <label htmlFor="compat-api-format" className="text-xs text-zinc-700">
                        Chuẩn giao thức
                      </label>
                      <select
                        id="compat-api-format"
                        value={apiFormat}
                        onChange={(e) => setApiFormat(e.target.value as ApiFormat)}
                        className="rounded-md border border-zinc-300 bg-white px-3 py-1.5 text-[13px] text-zinc-900 focus:border-zinc-900 focus:ring-2 focus:ring-zinc-900/10 focus:outline-none sm:col-span-2"
                      >
                        {API_FORMAT_OPTIONS.map((opt) => (
                          <option key={opt.value} value={opt.value}>
                            {opt.label}
                          </option>
                        ))}
                      </select>
                    </div>
                  )}

                  <div className="grid items-center gap-2 sm:grid-cols-3">
                    <label htmlFor="compat-api-key" className="text-xs text-zinc-700">
                      API Key
                    </label>
                    <div className="relative sm:col-span-2">
                      <input
                        id="compat-api-key"
                        type={showApiKey ? "text" : "password"}
                        autoComplete="new-password"
                        spellCheck={false}
                        value={apiKey}
                        onChange={(e) => setApiKey(e.target.value)}
                        placeholder={activeKeyPlaceholder}
                        className="w-full rounded-md border border-zinc-300 bg-white py-1.5 pl-3 pr-9 text-[13px] text-zinc-900 placeholder:text-zinc-400 focus:border-zinc-900 focus:ring-2 focus:ring-zinc-900/10 focus:outline-none"
                      />
                      <button
                        type="button"
                        onClick={() => setShowApiKey((v) => !v)}
                        aria-label={showApiKey ? "Ẩn API key" : "Hiện API key"}
                        aria-pressed={showApiKey}
                        className="absolute right-2 top-1/2 -translate-y-1/2 rounded p-1 text-zinc-500 hover:bg-zinc-100 hover:text-zinc-800"
                      >
                        {showApiKey ? (
                          <EyeOff className="h-4 w-4" aria-hidden="true" />
                        ) : (
                          <Eye className="h-4 w-4" aria-hidden="true" />
                        )}
                      </button>
                    </div>
                  </div>

                  {!showModelFields ? (
                    <div
                      data-testid="models-discovery-prompt"
                      className="flex flex-wrap items-center justify-between gap-2 rounded-md border border-dashed border-zinc-200 bg-zinc-50/70 px-3 py-2.5 text-xs"
                    >
                      <div className="flex items-center gap-2 text-zinc-600">
                        {discoveringModels && (
                          <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden="true" />
                        )}
                        <span>
                          {discoveringModels
                            ? "Đang tải danh sách model khả dụng từ nhà cung cấp..."
                            : "Nhập API Key để tự động gợi ý các model mới nhất của nhà cung cấp."}
                        </span>
                      </div>
                      <div className="flex items-center gap-2">
                        <button
                          type="button"
                          onClick={() => void fetchProviderModels()}
                          disabled={discoveringModels || !isDiscoverableUrl(baseUrl)}
                          className="inline-flex items-center gap-1 rounded border border-zinc-300 bg-white px-2.5 py-1 text-[11px] font-medium text-zinc-800 hover:bg-zinc-100 disabled:opacity-50"
                        >
                          <RefreshCw
                            className={`h-3 w-3 ${discoveringModels ? "animate-spin" : ""}`}
                            aria-hidden="true"
                          />
                          <span>Tải danh sách model</span>
                        </button>
                        <button
                          type="button"
                          onClick={() => setManualModelMode(true)}
                          className="text-[11px] font-medium text-zinc-600 underline-offset-2 hover:text-zinc-900 hover:underline"
                        >
                          Nhập thủ công
                        </button>
                      </div>
                    </div>
                  ) : (
                    <>
                      <div className="flex flex-wrap items-center justify-between gap-2 pt-0.5">
                        <div className="flex items-center gap-2">
                          {discoveredModels.length > 8 && !manualModelMode && (
                            <input
                              type="search"
                              value={modelSearch}
                              onChange={(e) => setModelSearch(e.target.value)}
                              placeholder="Lọc tên model..."
                              aria-label="Lọc danh sách model"
                              className="w-44 rounded border border-zinc-200 bg-white px-2 py-1 text-[11px] text-zinc-800 placeholder:text-zinc-400 focus:border-zinc-900 focus:outline-none"
                            />
                          )}
                        </div>
                        <div className="flex items-center gap-2.5">
                          <button
                            type="button"
                            onClick={() => void fetchProviderModels()}
                            disabled={discoveringModels || !isDiscoverableUrl(baseUrl)}
                            className="inline-flex items-center gap-1 rounded border border-zinc-200 bg-zinc-50 px-2 py-0.5 text-[11px] font-medium text-zinc-700 hover:bg-zinc-100 disabled:opacity-50"
                          >
                            <RefreshCw
                              className={`h-3 w-3 ${discoveringModels ? "animate-spin" : ""}`}
                              aria-hidden="true"
                            />
                            <span>{discoveringModels ? "Đang tải..." : "Tải danh sách model"}</span>
                          </button>
                          {discoveredModels.length > 0 && (
                            <button
                              type="button"
                              onClick={() => setManualModelMode((v) => !v)}
                              className="text-[11px] font-medium text-zinc-600 underline-offset-2 hover:text-zinc-900 hover:underline"
                            >
                              {manualModelMode ? "Chọn từ danh sách" : "Nhập thủ công"}
                            </button>
                          )}
                        </div>
                      </div>

                      <div className="grid items-center gap-2 sm:grid-cols-3">
                        <label htmlFor="compat-model" className="text-xs text-zinc-700">
                          Model
                        </label>
                        {usePickerDropdown ? (
                          <select
                            id="compat-model"
                            value={model}
                            onChange={(e) => setModel(e.target.value)}
                            className="rounded-md border border-zinc-300 bg-white px-3 py-1.5 text-[13px] text-zinc-900 focus:border-zinc-900 focus:ring-2 focus:ring-zinc-900/10 focus:outline-none sm:col-span-2"
                          >
                            <option value="">-- Chọn model để sử dụng --</option>
                            {hasSavedCustomModel && (
                              <option value={model.trim()}>{model.trim()} (đã chọn)</option>
                            )}
                            {filteredModels.map((item) => (
                              <option key={item.id} value={item.id}>
                                {item.label ? `${item.label} (${item.id})` : item.id}
                              </option>
                            ))}
                          </select>
                        ) : (
                          <input
                            id="compat-model"
                            type="text"
                            value={model}
                            onChange={(e) => setModel(e.target.value)}
                            placeholder="Nhập ID model (ví dụ gpt-4o-mini)"
                            className="rounded-md border border-zinc-300 bg-white px-3 py-1.5 text-[13px] text-zinc-900 placeholder:text-zinc-400 focus:border-zinc-900 focus:ring-2 focus:ring-zinc-900/10 focus:outline-none sm:col-span-2"
                          />
                        )}
                      </div>

                      <div className="grid items-center gap-2 sm:grid-cols-3">
                        <label htmlFor="compat-vision" className="text-xs text-zinc-700">
                          Vision Model
                        </label>
                        {usePickerDropdown ? (
                          <select
                            id="compat-vision"
                            value={visionModel}
                            onChange={(e) => setVisionModel(e.target.value)}
                            className="rounded-md border border-zinc-300 bg-white px-3 py-1.5 text-[13px] text-zinc-900 focus:border-zinc-900 focus:ring-2 focus:ring-zinc-900/10 focus:outline-none sm:col-span-2"
                          >
                            <option value="">Tùy chọn (mặc định dùng Model chính)</option>
                            {hasSavedCustomVision && (
                              <option value={visionModel.trim()}>
                                {visionModel.trim()} (đã chọn)
                              </option>
                            )}
                            {filteredModels.map((item) => (
                              <option key={item.id} value={item.id}>
                                {item.label ? `${item.label} (${item.id})` : item.id}
                              </option>
                            ))}
                          </select>
                        ) : (
                          <input
                            id="compat-vision"
                            type="text"
                            value={visionModel}
                            onChange={(e) => setVisionModel(e.target.value)}
                            placeholder="Tùy chọn (mặc định dùng Model chính)"
                            className="rounded-md border border-zinc-300 bg-white px-3 py-1.5 text-[13px] text-zinc-900 placeholder:text-zinc-400 focus:border-zinc-900 focus:ring-2 focus:ring-zinc-900/10 focus:outline-none sm:col-span-2"
                          />
                        )}
                      </div>
                    </>
                  )}

                  {modelsStatus && (
                    <p
                      role="status"
                      data-testid="models-discovery-status"
                      className={`text-[11px] ${
                        modelsStatus.ok
                          ? "text-emerald-700 dark:text-emerald-400"
                          : "text-amber-800 dark:text-amber-300"
                      }`}
                    >
                      {modelsStatus.text}
                    </p>
                  )}
                </div>
              );
            })()}
          </div>
        </div>
      </section>

      {testResult && (
        <div
          role="status"
          className={`flex items-start gap-2.5 rounded-lg border px-4 py-3 text-xs ${
            testResult.ok
              ? "border-emerald-200 bg-emerald-50 text-emerald-900"
              : "border-rose-200 bg-rose-50 text-rose-900"
          }`}
        >
          {testResult.ok ? (
            <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0 text-emerald-600" aria-hidden="true" />
          ) : (
            <XCircle className="mt-0.5 h-4 w-4 shrink-0 text-rose-600" aria-hidden="true" />
          )}
          <div>
            <p className="font-medium tabular-nums">
              {testResult.ok ? "Kết nối thành công" : "Kết nối thất bại"} · {testResult.latencyMs} ms
              {testResult.model ? ` · ${testResult.model}` : ""}
            </p>
            <p className="mt-0.5 font-mono text-[11px] opacity-90">{testResult.message}</p>
          </div>
        </div>
      )}

      <section className="space-y-2.5">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-2">
            <h2 className="text-[13px] font-semibold text-zinc-900">Lớp lọc Laya System 1</h2>
            {layaMode === "LOCAL_EMBEDDED" && (
              <span
                className={`rounded-full border px-2 py-0.5 text-[11px] ${
                  settings?.layaTriage.modelReady
                    ? "border-emerald-200 bg-emerald-50 text-emerald-700"
                    : "border-zinc-200 bg-zinc-50 text-zinc-500"
                }`}
              >
                {settings?.layaTriage.modelReady ? "Đã tải trên máy" : "Tự tải lần đầu"}
              </span>
            )}
          </div>
          <label className="inline-flex cursor-pointer items-center gap-2 text-xs text-zinc-700">
            <input
              type="checkbox"
              checked={layaEnabled}
              onChange={(e) => setLayaEnabled(e.target.checked)}
              className="h-4 w-4 accent-zinc-900"
            />
            <span>Kích hoạt</span>
          </label>
        </div>

        <div className="space-y-2">
          <div className="grid items-center gap-2 rounded-lg border border-zinc-200 bg-white px-4 py-2.5 sm:grid-cols-3">
            <span className="text-[13px] text-zinc-700">Chế độ chạy</span>
            <div className="inline-flex w-fit rounded-md border border-zinc-200 bg-zinc-100/80 p-0.5 text-xs sm:col-span-2">
              <button
                type="button"
                onClick={() => setLayaMode("LOCAL_EMBEDDED")}
                className={`rounded px-2.5 py-1 font-medium transition-colors ${
                  layaMode === "LOCAL_EMBEDDED"
                    ? "bg-white text-zinc-900 shadow-2xs"
                    : "text-zinc-600 hover:text-zinc-900"
                }`}
              >
                Chạy Local (nhúng Rust)
              </button>
              <button
                type="button"
                onClick={() => setLayaMode("REMOTE_HTTP")}
                className={`rounded px-2.5 py-1 font-medium transition-colors ${
                  layaMode === "REMOTE_HTTP"
                    ? "bg-white text-zinc-900 shadow-2xs"
                    : "text-zinc-600 hover:text-zinc-900"
                }`}
              >
                HTTP API
              </button>
            </div>
          </div>

          {layaMode === "LOCAL_EMBEDDED" ? (
            <div className="grid items-center gap-2 rounded-lg border border-zinc-200 bg-white px-4 py-2.5 sm:grid-cols-3">
              <label htmlFor="laya-variant" className="text-[13px] text-zinc-700">
                Checkpoint
              </label>
              <div className="sm:col-span-2">
                <SelectDropdown
                  value={layaVariant}
                  ariaLabel="Chọn Checkpoint"
                  options={[
                    { value: "multilingual", label: "laya-multilingual (322M · Tiếng Việt)" },
                    { value: "typed-decisions", label: "laya-typed-decisions (421M · English)" },
                  ]}
                  onChange={setLayaVariant}
                />
              </div>
            </div>
          ) : (
            <>
              <div className="grid items-center gap-2 rounded-lg border border-zinc-200 bg-white px-4 py-2.5 sm:grid-cols-3">
                <label htmlFor="laya-base-url" className="text-[13px] text-zinc-700">
                  Endpoint URL
                </label>
                <input
                  id="laya-base-url"
                  type="url"
                  value={layaBaseUrl}
                  onChange={(e) => setLayaBaseUrl(e.target.value)}
                  placeholder="http://127.0.0.1:8787"
                  className="rounded-md border border-zinc-300 bg-white px-3 py-1.5 text-[13px] text-zinc-900 placeholder:text-zinc-400 focus:border-zinc-900 focus:ring-2 focus:ring-zinc-900/10 focus:outline-none sm:col-span-2"
                />
              </div>

              <div className="grid items-center gap-2 rounded-lg border border-zinc-200 bg-white px-4 py-2.5 sm:grid-cols-3">
                <label htmlFor="laya-model" className="text-[13px] text-zinc-700">
                  Model
                </label>
                <input
                  id="laya-model"
                  type="text"
                  value={layaModel}
                  onChange={(e) => setLayaModel(e.target.value)}
                  placeholder="Tùy chọn"
                  className="rounded-md border border-zinc-300 bg-white px-3 py-1.5 text-[13px] text-zinc-900 placeholder:text-zinc-400 focus:border-zinc-900 focus:ring-2 focus:ring-zinc-900/10 focus:outline-none sm:col-span-2"
                />
              </div>

              <div className="grid items-center gap-2 rounded-lg border border-zinc-200 bg-white px-4 py-2.5 sm:grid-cols-3">
                <label htmlFor="laya-api-key" className="text-[13px] text-zinc-700">
                  API Key
                </label>
                <div className="relative sm:col-span-2">
                  <input
                    id="laya-api-key"
                    type={showLayaApiKey ? "text" : "password"}
                    autoComplete="new-password"
                    spellCheck={false}
                    value={layaApiKey}
                    onChange={(e) => setLayaApiKey(e.target.value)}
                    placeholder={settings?.layaTriage.hasApiKey ? "Giữ nguyên khóa cũ" : "Tùy chọn"}
                    className="w-full rounded-md border border-zinc-300 bg-white py-1.5 pl-3 pr-9 text-[13px] text-zinc-900 placeholder:text-zinc-400 focus:border-zinc-900 focus:ring-2 focus:ring-zinc-900/10 focus:outline-none"
                  />
                  <button
                    type="button"
                    onClick={() => setShowLayaApiKey((v) => !v)}
                    aria-label={showLayaApiKey ? "Ẩn Laya API key" : "Hiện Laya API key"}
                    aria-pressed={showLayaApiKey}
                    className="absolute right-2 top-1/2 -translate-y-1/2 rounded p-1 text-zinc-500 hover:bg-zinc-100 hover:text-zinc-800"
                  >
                    {showLayaApiKey ? (
                      <EyeOff className="h-4 w-4" aria-hidden="true" />
                    ) : (
                      <Eye className="h-4 w-4" aria-hidden="true" />
                    )}
                  </button>
                </div>
              </div>
            </>
          )}

          <div className="grid items-center gap-2 rounded-lg border border-zinc-200 bg-white px-4 py-2.5 sm:grid-cols-3">
            <label htmlFor="laya-threshold" className="text-[13px] text-zinc-700">
              Ngưỡng kích hoạt (0.05–0.95)
            </label>
            <input
              id="laya-threshold"
              type="number"
              min="0.05"
              max="0.95"
              step="0.05"
              value={layaThreshold}
              onChange={(e) => setLayaThreshold(e.target.value)}
              className="rounded-md border border-zinc-300 bg-white px-3 py-1.5 text-[13px] text-zinc-900 tabular-nums focus:border-zinc-900 focus:ring-2 focus:ring-zinc-900/10 focus:outline-none sm:col-span-2"
            />
          </div>
        </div>
      </section>

      <details className="rounded-lg border border-zinc-200 bg-white px-4 py-3">
        <summary className="flex cursor-pointer items-center justify-between text-[13px] font-medium text-zinc-800">
          <span>Ghi đè theo Agent</span>
          {Object.keys(overrides).length > 0 && (
            <span className="rounded-full border border-amber-200 bg-amber-50 px-2 py-0.5 text-[11px] font-normal text-amber-800">
              {Object.keys(overrides).length} agent đang ghi đè
            </span>
          )}
        </summary>
        <div className="mt-3 space-y-2">
          {AGENT_ROWS.map(({ kind, label }) => (
            <div
              key={kind}
              className="grid items-center gap-2 rounded-lg border border-zinc-200 bg-white px-3 py-2 sm:grid-cols-3"
            >
              <label htmlFor={`override-${kind}`} className="text-xs text-zinc-600">
                {label}
              </label>
              <select
                id={`override-${kind}`}
                value={overrides[kind] ?? ""}
                onChange={(e) => handleOverrideChange(kind, e.target.value)}
                className="rounded-md border border-zinc-300 bg-white px-2.5 py-1.5 text-xs text-zinc-900 sm:col-span-2"
              >
                <option value="">Mặc định</option>
                {ALL_PROVIDERS.map((p) => (
                  <option key={p.value} value={p.value}>
                    {p.label}
                  </option>
                ))}
              </select>
            </div>
          ))}
        </div>
      </details>

      <div className="flex flex-wrap items-center gap-2.5 border-t border-zinc-200 pt-5">
        <button
          type="submit"
          disabled={saving}
          className="btn-accent rounded-md px-4 py-2 text-xs font-medium disabled:opacity-50"
        >
          {saving ? "Đang lưu..." : "Lưu thay đổi"}
        </button>
        <button
          type="button"
          onClick={handleTestLaya}
          disabled={testingLaya}
          className="inline-flex items-center gap-1.5 rounded-md border border-zinc-300 bg-white px-3.5 py-2 text-xs font-medium text-zinc-800 hover:bg-zinc-50 disabled:opacity-50"
        >
          <Plug className="h-3.5 w-3.5 text-zinc-500" aria-hidden="true" />
          <span>{testingLaya ? "Đang nạp & kiểm tra..." : "Kiểm tra Laya"}</span>
        </button>
        {notice && (
          <span
            role={notice.kind === "error" ? "alert" : "status"}
            className={`text-xs ${
              notice.kind === "error" ? "font-medium text-rose-700" : "text-emerald-700"
            }`}
          >
            {notice.text}
          </span>
        )}
      </div>

      {testingLaya && (
        <div
          role="status"
          className="rounded-lg border border-zinc-200 bg-zinc-50 px-4 py-2.5 text-xs text-zinc-700"
        >
          Đang tải và khởi tạo mô hình Laya cục bộ — lần đầu có thể mất 30–90 giây, vui lòng đợi...
        </div>
      )}

      {layaTestResult && (
        <div
          role="status"
          className={`flex items-start gap-2.5 rounded-lg border px-4 py-3 text-xs ${
            layaTestResult.ok
              ? "border-emerald-200 bg-emerald-50 text-emerald-900"
              : "border-rose-200 bg-rose-50 text-rose-900"
          }`}
        >
          {layaTestResult.ok ? (
            <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0 text-emerald-600" aria-hidden="true" />
          ) : (
            <XCircle className="mt-0.5 h-4 w-4 shrink-0 text-rose-600" aria-hidden="true" />
          )}
          <div>
            <p className="font-medium tabular-nums">
              Laya: {layaTestResult.ok ? "Thành công" : "Thất bại"} · {layaTestResult.latencyMs} ms
            </p>
            <p className="mt-0.5 font-mono text-[11px] opacity-90">{layaTestResult.message}</p>
          </div>
        </div>
      )}
    </form>
  );
}
