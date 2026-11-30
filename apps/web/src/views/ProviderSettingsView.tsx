import {
  AlertCircle,
  CheckCircle2,
  KeyRound,
  Loader2,
  LogIn,
  Plug,
  RefreshCw,
  Terminal,
  XCircle,
} from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { SelectDropdown } from "../components/SelectDropdown.js";
import {
  VergilApiError,
  type AgentKind,
  type CliAuthStatus,
  type CliHarnessStatus,
  type LayaMode,
  type ProviderKind,
  type ProviderSettingsResponse,
  type TestLayaResponse,
  type TestProviderResponse,
  type VergilClient,
} from "@vergil/contracts";

interface Props {
  client: VergilClient;
}

const CLI_PROVIDERS: ReadonlyArray<{ value: ProviderKind; label: string }> = [
  { value: "CLI_ANTIGRAVITY", label: "Antigravity CLI" },
  { value: "CLI_CODEX", label: "Codex CLI" },
  { value: "CLI_CLAUDE", label: "Claude CLI" },
];

const ALL_PROVIDERS: ReadonlyArray<{ value: ProviderKind; label: string }> = [
  { value: "OPENAI_COMPATIBLE", label: "OpenAI-Compatible API" },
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

export function ProviderSettingsView({ client }: Props) {
  const [settings, setSettings] = useState<ProviderSettingsResponse | null>(null);
  const [loading, setLoading] = useState(true);
  const [refreshing, setRefreshing] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);

  const [defaultProvider, setDefaultProvider] = useState<ProviderKind>("OPENAI_COMPATIBLE");
  const [showOpenAiForm, setShowOpenAiForm] = useState(false);
  const [baseUrl, setBaseUrl] = useState("");
  const [apiKey, setApiKey] = useState("");
  const [model, setModel] = useState("");
  const [visionModel, setVisionModel] = useState("");
  const [overrides, setOverrides] = useState<Partial<Record<AgentKind, ProviderKind>>>({});

  const [layaEnabled, setLayaEnabled] = useState(false);
  const [layaMode, setLayaMode] = useState<LayaMode>("LOCAL_EMBEDDED");
  const [layaVariant, setLayaVariant] = useState("multilingual");
  const [layaBaseUrl, setLayaBaseUrl] = useState("");
  const [layaApiKey, setLayaApiKey] = useState("");
  const [layaModel, setLayaModel] = useState("");
  const [layaThreshold, setLayaThreshold] = useState("0.45");

  const [connectingProvider, setConnectingProvider] = useState<ProviderKind | null>(null);
  const [waitingLoginProvider, setWaitingLoginProvider] = useState<ProviderKind | null>(null);
  const [updatingModelProvider, setUpdatingModelProvider] = useState<ProviderKind | null>(null);
  const [saving, setSaving] = useState(false);
  const [testingProvider, setTestingProvider] = useState<ProviderKind | null>(null);
  const [testingLaya, setTestingLaya] = useState(false);
  const [notice, setNotice] = useState<{ kind: "success" | "error"; text: string } | null>(null);
  const [testResult, setTestResult] = useState<TestProviderResponse | null>(null);
  const [layaTestResult, setLayaTestResult] = useState<TestLayaResponse | null>(null);

  const applySettings = useCallback((res: ProviderSettingsResponse) => {
    setSettings(res);
    setDefaultProvider(res.defaultProvider);
    setShowOpenAiForm(res.defaultProvider === "OPENAI_COMPATIBLE");
    setBaseUrl(res.openaiCompat.baseUrl);
    setModel(res.openaiCompat.model);
    setVisionModel(res.openaiCompat.visionModel ?? "");
    setOverrides(res.agentOverrides);
    setLayaEnabled(res.layaTriage.enabled);
    setLayaMode(res.layaTriage.mode);
    setLayaVariant(res.layaTriage.variant || "multilingual");
    setLayaBaseUrl(res.layaTriage.baseUrl);
    setLayaModel(res.layaTriage.model ?? "");
    setLayaThreshold(String(res.layaTriage.threshold));
  }, []);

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
    void loadSettings({ initial: true, refresh: true, signal: controller.signal });
    return () => controller.abort();
  }, [loadSettings]);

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
        setNotice({ kind: "success", text: "Đã chuyển sang OpenAI-Compatible API." });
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
      } = {
        baseUrl: baseUrl.trim(),
        model: model.trim(),
        visionModel: visionModel.trim(),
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
                  ? "OpenAI-Compatible API"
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
                    OpenAI-Compatible API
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

            {showOpenAiForm && (
              <div className="mt-3 space-y-2 border-t border-zinc-200/80 pt-3">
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

                <div className="grid items-center gap-2 sm:grid-cols-3">
                  <label htmlFor="compat-api-key" className="text-xs text-zinc-700">
                    API Key
                  </label>
                  <input
                    id="compat-api-key"
                    type="password"
                    autoComplete="off"
                    value={apiKey}
                    onChange={(e) => setApiKey(e.target.value)}
                    placeholder={settings?.openaiCompat.hasApiKey ? "Giữ nguyên khóa cũ" : "sk-..."}
                    className="rounded-md border border-zinc-300 bg-white px-3 py-1.5 text-[13px] text-zinc-900 placeholder:text-zinc-400 focus:border-zinc-900 focus:ring-2 focus:ring-zinc-900/10 focus:outline-none sm:col-span-2"
                  />
                </div>

                <div className="grid items-center gap-2 sm:grid-cols-3">
                  <label htmlFor="compat-model" className="text-xs text-zinc-700">
                    Model
                  </label>
                  <input
                    id="compat-model"
                    type="text"
                    value={model}
                    onChange={(e) => setModel(e.target.value)}
                    placeholder="gpt-4o-mini"
                    className="rounded-md border border-zinc-300 bg-white px-3 py-1.5 text-[13px] text-zinc-900 placeholder:text-zinc-400 focus:border-zinc-900 focus:ring-2 focus:ring-zinc-900/10 focus:outline-none sm:col-span-2"
                  />
                </div>

                <div className="grid items-center gap-2 sm:grid-cols-3">
                  <label htmlFor="compat-vision" className="text-xs text-zinc-700">
                    Vision Model
                  </label>
                  <input
                    id="compat-vision"
                    type="text"
                    value={visionModel}
                    onChange={(e) => setVisionModel(e.target.value)}
                    placeholder="Tùy chọn"
                    className="rounded-md border border-zinc-300 bg-white px-3 py-1.5 text-[13px] text-zinc-900 placeholder:text-zinc-400 focus:border-zinc-900 focus:ring-2 focus:ring-zinc-900/10 focus:outline-none sm:col-span-2"
                  />
                </div>
              </div>
            )}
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
                <input
                  id="laya-api-key"
                  type="password"
                  autoComplete="off"
                  value={layaApiKey}
                  onChange={(e) => setLayaApiKey(e.target.value)}
                  placeholder={settings?.layaTriage.hasApiKey ? "Giữ nguyên khóa cũ" : "Tùy chọn"}
                  className="rounded-md border border-zinc-300 bg-white px-3 py-1.5 text-[13px] text-zinc-900 placeholder:text-zinc-400 focus:border-zinc-900 focus:ring-2 focus:ring-zinc-900/10 focus:outline-none sm:col-span-2"
                />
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
