import { AlertCircle, CheckCircle2, Plug, RefreshCw, XCircle } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { SelectDropdown } from "../components/SelectDropdown.js";
import {
  VergilApiError,
  type AgentKind,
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

const PROVIDERS: ReadonlyArray<{ value: ProviderKind; label: string }> = [
  { value: "OPENAI_COMPATIBLE", label: "OpenAI-Compatible API" },
  { value: "CLI_CLAUDE", label: "Claude CLI" },
  { value: "CLI_CODEX", label: "Codex CLI" },
  { value: "CLI_ANTIGRAVITY", label: "Antigravity CLI" },
];

const AGENT_ROWS: ReadonlyArray<{ kind: AgentKind; label: string }> = [
  { kind: "DOMAIN", label: "Domain" },
  { kind: "CONTENT_CHAT", label: "Content & Chat" },
  { kind: "FORM_VISUAL", label: "Form / Visual" },
  { kind: "EXPLAINER", label: "Explainer" },
];

export function ProviderSettingsView({ client }: Props) {
  const [settings, setSettings] = useState<ProviderSettingsResponse | null>(null);
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [defaultProvider, setDefaultProvider] = useState<ProviderKind>("OPENAI_COMPATIBLE");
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

  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);
  const [testingLaya, setTestingLaya] = useState(false);
  const [notice, setNotice] = useState<{ kind: "success" | "error"; text: string } | null>(null);
  const [testResult, setTestResult] = useState<TestProviderResponse | null>(null);
  const [layaTestResult, setLayaTestResult] = useState<TestLayaResponse | null>(null);

  const loadSettings = useCallback(
    async (signal?: AbortSignal) => {
      setLoading(true);
      setLoadError(null);
      try {
        const res = await client.getProviderSettings(signal);
        setSettings(res);
        setDefaultProvider(res.defaultProvider);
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
      } catch (err: unknown) {
        if (signal?.aborted) return;
        if (err instanceof VergilApiError) {
          setLoadError(`${err.code}: ${err.message}`);
        } else {
          setLoadError(err instanceof Error ? err.message : "Không thể tải cấu hình.");
        }
      } finally {
        if (!signal?.aborted) setLoading(false);
      }
    },
    [client],
  );

  useEffect(() => {
    const controller = new AbortController();
    void loadSettings(controller.signal);
    return () => controller.abort();
  }, [loadSettings]);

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
      setSettings(updated);
      setApiKey("");
      setLayaApiKey("");
      setNotice({ kind: "success", text: "Đã lưu." });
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

  async function handleTest() {
    setTesting(true);
    setTestResult(null);
    try {
      const res = await client.testProviderConnection({ provider: defaultProvider });
      setTestResult(res);
    } catch (err: unknown) {
      setTestResult({
        ok: false,
        provider: defaultProvider,
        latencyMs: 0,
        message: err instanceof Error ? err.message : "Kiểm tra kết nối thất bại",
      });
    } finally {
      setTesting(false);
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
        setSettings(refreshed);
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
          <div key={i} className="h-10 animate-pulse rounded bg-zinc-100" />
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
          onClick={() => void loadSettings()}
          className="inline-flex items-center gap-1.5 rounded-md border border-rose-300 bg-white px-2.5 py-1 text-xs font-medium text-rose-900 hover:bg-rose-100/60"
        >
          <RefreshCw className="h-3.5 w-3.5" aria-hidden="true" />
          <span>Thử lại</span>
        </button>
      </div>
    );
  }

  return (
    <form onSubmit={handleSave} className="space-y-6">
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
                {settings?.layaTriage.modelReady ? "đã tải trên máy" : "tự tải lần đầu"}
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

      <section className="space-y-2.5">
        <h2 className="text-[13px] font-semibold text-zinc-900">Provider phân tích</h2>
        <div className="space-y-2">
          {PROVIDERS.map((item) => {
            const cliInfo = settings?.cliHarnesses.find((c) => c.provider === item.value);
            const checked = defaultProvider === item.value;
            return (
              <label
                key={item.value}
                className={`flex cursor-pointer items-center justify-between gap-4 rounded-lg border border-zinc-200 px-4 py-3 ${
                  checked ? "bg-zinc-50" : "bg-white"
                }`}
              >
                <div className="flex items-center gap-3">
                  <input
                    type="radio"
                    name="default-provider"
                    value={item.value}
                    checked={checked}
                    onChange={() => setDefaultProvider(item.value)}
                    className="h-4 w-4 accent-zinc-900"
                  />
                  <span className="text-[13px] font-medium text-zinc-900">{item.label}</span>
                </div>
                {cliInfo && (
                  <span
                    className={`shrink-0 rounded-full border px-2 py-0.5 font-mono text-[11px] ${
                      cliInfo.isAvailable
                        ? "border-emerald-200 bg-emerald-50 text-emerald-700"
                        : "border-zinc-200 bg-zinc-50 text-zinc-500"
                    }`}
                  >
                    {cliInfo.isAvailable ? "sẵn sàng" : "chưa cài"}
                  </span>
                )}
              </label>
            );
          })}
        </div>
      </section>

      <section className="space-y-2.5">
        <div className="flex items-center justify-between">
          <h2 className="text-[13px] font-semibold text-zinc-900">OpenAI-Compatible</h2>
          {settings?.openaiCompat.hasApiKey && (
            <span className="rounded-md border border-zinc-200 bg-zinc-50 px-2 py-0.5 font-mono text-xs text-zinc-600">
              {settings.openaiCompat.apiKeyHint ?? "đã lưu"}
            </span>
          )}
        </div>

        <div className="space-y-2">
          <div className="grid items-center gap-2 rounded-lg border border-zinc-200 bg-white px-4 py-2.5 sm:grid-cols-3">
            <label htmlFor="compat-base-url" className="text-[13px] text-zinc-700">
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

          <div className="grid items-center gap-2 rounded-lg border border-zinc-200 bg-white px-4 py-2.5 sm:grid-cols-3">
            <label htmlFor="compat-api-key" className="text-[13px] text-zinc-700">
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

          <div className="grid items-center gap-2 rounded-lg border border-zinc-200 bg-white px-4 py-2.5 sm:grid-cols-3">
            <label htmlFor="compat-model" className="text-[13px] text-zinc-700">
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

          <div className="grid items-center gap-2 rounded-lg border border-zinc-200 bg-white px-4 py-2.5 sm:grid-cols-3">
            <label htmlFor="compat-vision" className="text-[13px] text-zinc-700">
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
      </section>

      <details className="rounded-lg border border-zinc-200 bg-white px-4 py-3">
        <summary className="cursor-pointer text-[13px] font-medium text-zinc-800">
          Ghi đè theo Agent
        </summary>
        <div className="mt-3 space-y-2">
          {AGENT_ROWS.map(({ kind, label }) => (
            <div key={kind} className="grid items-center gap-2 rounded-lg border border-zinc-200 bg-white px-3 py-2 sm:grid-cols-3">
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
                {PROVIDERS.map((p) => (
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
          {saving ? "Đang lưu..." : "Lưu"}
        </button>
        <button
          type="button"
          onClick={handleTest}
          disabled={testing}
          className="inline-flex items-center gap-1.5 rounded-md border border-zinc-300 bg-white px-3.5 py-2 text-xs font-medium text-zinc-800 hover:bg-zinc-50 disabled:opacity-50"
        >
          <Plug className="h-3.5 w-3.5 text-zinc-500" aria-hidden="true" />
          <span>{testing ? "Đang kiểm tra..." : "Kiểm tra AI"}</span>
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
              {testResult.ok ? "Thành công" : "Thất bại"} · {testResult.latencyMs} ms
            </p>
            <p className="mt-0.5 font-mono text-[11px] opacity-90">{testResult.message}</p>
          </div>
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
