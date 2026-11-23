import { AlertCircle, CheckCircle2, Plug, RefreshCw, XCircle } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import {
  VergilApiError,
  type AgentKind,
  type ProviderKind,
  type ProviderSettingsResponse,
  type TestProviderResponse,
  type VergilClient,
} from "@vergil/contracts";

interface Props {
  client: VergilClient;
  onUpdated: () => void;
}

const PROVIDERS: ReadonlyArray<{ value: ProviderKind; label: string; hint: string }> = [
  {
    value: "OPENAI_COMPATIBLE",
    label: "OpenAI-Compatible API",
    hint: "OpenAI, Gemini OpenAI-compat, OpenRouter, Ollama / LM Studio (< 4s)",
  },
  {
    value: "CLI_CLAUDE",
    label: "Claude Code CLI",
    hint: "Kết nối trực tiếp tiến trình CLI `claude` trên máy",
  },
  {
    value: "CLI_CODEX",
    label: "Codex CLI",
    hint: "Kết nối trực tiếp tiến trình CLI `codex` trên máy",
  },
  {
    value: "CLI_ANTIGRAVITY",
    label: "Antigravity CLI",
    hint: "Kết nối trực tiếp tiến trình CLI `antigravity` trên máy",
  },
];

const AGENT_ROWS: ReadonlyArray<{ kind: AgentKind; label: string }> = [
  { kind: "DOMAIN", label: "Domain Agent" },
  { kind: "CONTENT_CHAT", label: "Content Agent (Web / PDF)" },
  { kind: "FORM_VISUAL", label: "Form / Visual Agent" },
  { kind: "EXPLAINER", label: "Explainer Agent" },
];

export function ProviderSettingsView({ client, onUpdated }: Props) {
  const [settings, setSettings] = useState<ProviderSettingsResponse | null>(null);
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [defaultProvider, setDefaultProvider] = useState<ProviderKind>("OPENAI_COMPATIBLE");
  const [baseUrl, setBaseUrl] = useState("");
  const [apiKey, setApiKey] = useState("");
  const [model, setModel] = useState("");
  const [visionModel, setVisionModel] = useState("");
  const [overrides, setOverrides] = useState<Partial<Record<AgentKind, ProviderKind>>>({});
  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);
  const [notice, setNotice] = useState<{ kind: "success" | "error"; text: string } | null>(null);
  const [testResult, setTestResult] = useState<TestProviderResponse | null>(null);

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
      } catch (err: unknown) {
        if (signal?.aborted) return;
        if (err instanceof VergilApiError) {
          setLoadError(`${err.code}: ${err.message}`);
        } else {
          setLoadError(err instanceof Error ? err.message : "Không thể tải cấu hình kết nối AI.");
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

      const updated = await client.updateProviderSettings({
        defaultProvider,
        agentOverrides: overrides,
        openaiCompat,
      });
      setSettings(updated);
      setApiKey("");
      setNotice({ kind: "success", text: "Đã cập nhật cấu hình kết nối AI." });
      onUpdated();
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
    <form onSubmit={handleSave} className="space-y-7">
      <section className="space-y-3">
        <div>
          <h2 className="text-[14px] font-semibold text-zinc-900">Provider mặc định</h2>
          <p className="text-xs text-zinc-500">
            Chọn nguồn AI chính dùng cho toàn bộ pipeline phân tích.
          </p>
        </div>

        <div className="divide-y divide-zinc-200 overflow-hidden rounded-lg border border-zinc-200 bg-white">
          {PROVIDERS.map((item) => {
            const cliInfo = settings?.cliHarnesses.find((c) => c.provider === item.value);
            const checked = defaultProvider === item.value;
            return (
              <label
                key={item.value}
                className={`flex cursor-pointer items-center justify-between gap-4 px-4 py-3 transition-colors ${
                  checked ? "bg-zinc-50" : "hover:bg-zinc-50/60"
                }`}
              >
                <div className="flex items-start gap-3">
                  <input
                    type="radio"
                    name="default-provider"
                    value={item.value}
                    checked={checked}
                    onChange={() => setDefaultProvider(item.value)}
                    className="mt-0.5 h-4 w-4 accent-zinc-900"
                  />
                  <div>
                    <p className="text-[13px] font-medium text-zinc-900">{item.label}</p>
                    <p className="text-xs text-zinc-500">{item.hint}</p>
                  </div>
                </div>
                {cliInfo && (
                  <span
                    className={`shrink-0 rounded-full border px-2 py-0.5 font-mono text-[11px] ${
                      cliInfo.isAvailable
                        ? "border-emerald-200 bg-emerald-50 text-emerald-700"
                        : "border-zinc-200 bg-zinc-50 text-zinc-500"
                    }`}
                  >
                    {cliInfo.isAvailable ? `${cliInfo.binary}: sẵn sàng` : "chưa cài"}
                  </span>
                )}
              </label>
            );
          })}
        </div>
      </section>

      <section className="space-y-3">
        <div className="flex items-center justify-between">
          <div>
            <h2 className="text-[14px] font-semibold text-zinc-900">OpenAI-Compatible API</h2>
            <p className="text-xs text-zinc-500">
              API key chỉ lưu trong bộ nhớ máy chủ, không bao giờ hiển thị lại khóa gốc.
            </p>
          </div>
          {settings?.openaiCompat.hasApiKey && (
            <span className="rounded-md border border-zinc-200 bg-zinc-50 px-2 py-0.5 font-mono text-xs text-zinc-700">
              Key: {settings.openaiCompat.apiKeyHint ?? "đã lưu"}
            </span>
          )}
        </div>

        <div className="divide-y divide-zinc-200 rounded-lg border border-zinc-200 bg-white">
          <div className="grid items-center gap-2 px-4 py-3 sm:grid-cols-3">
            <label htmlFor="compat-base-url" className="text-[13px] font-medium text-zinc-700">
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

          <div className="grid items-center gap-2 px-4 py-3 sm:grid-cols-3">
            <label htmlFor="compat-api-key" className="text-[13px] font-medium text-zinc-700">
              API Key
            </label>
            <input
              id="compat-api-key"
              type="password"
              autoComplete="off"
              value={apiKey}
              onChange={(e) => setApiKey(e.target.value)}
              placeholder={settings?.openaiCompat.hasApiKey ? "Để trống để giữ nguyên khóa cũ" : "sk-..."}
              className="rounded-md border border-zinc-300 bg-white px-3 py-1.5 text-[13px] text-zinc-900 placeholder:text-zinc-400 focus:border-zinc-900 focus:ring-2 focus:ring-zinc-900/10 focus:outline-none sm:col-span-2"
            />
          </div>

          <div className="grid items-center gap-2 px-4 py-3 sm:grid-cols-3">
            <label htmlFor="compat-model" className="text-[13px] font-medium text-zinc-700">
              Text Model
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

          <div className="grid items-center gap-2 px-4 py-3 sm:grid-cols-3">
            <label htmlFor="compat-vision" className="text-[13px] font-medium text-zinc-700">
              Vision Model
            </label>
            <input
              id="compat-vision"
              type="text"
              value={visionModel}
              onChange={(e) => setVisionModel(e.target.value)}
              placeholder="Tùy chọn (mặc định dùng Text Model)"
              className="rounded-md border border-zinc-300 bg-white px-3 py-1.5 text-[13px] text-zinc-900 placeholder:text-zinc-400 focus:border-zinc-900 focus:ring-2 focus:ring-zinc-900/10 focus:outline-none sm:col-span-2"
            />
          </div>
        </div>
      </section>

      <details className="rounded-lg border border-zinc-200 bg-white px-4 py-3">
        <summary className="cursor-pointer text-[13px] font-medium text-zinc-800">
          Ghi đè Provider theo từng Agent
        </summary>
        <div className="mt-3 divide-y divide-zinc-100">
          {AGENT_ROWS.map(({ kind, label }) => (
            <div key={kind} className="grid items-center gap-2 py-2.5 sm:grid-cols-3">
              <label htmlFor={`override-${kind}`} className="text-xs font-medium text-zinc-600">
                {label}
              </label>
              <select
                id={`override-${kind}`}
                value={overrides[kind] ?? ""}
                onChange={(e) => handleOverrideChange(kind, e.target.value)}
                className="rounded-md border border-zinc-300 bg-white px-2.5 py-1.5 text-xs text-zinc-900 sm:col-span-2"
              >
                <option value="">Kế thừa mặc định</option>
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

      <div className="flex flex-wrap items-center gap-3 border-t border-zinc-200 pt-5">
        <button
          type="submit"
          disabled={saving}
          className="rounded-md bg-zinc-900 px-4 py-2 text-xs font-medium text-white hover:bg-zinc-800 disabled:opacity-50"
        >
          {saving ? "Đang lưu..." : "Lưu thay đổi"}
        </button>
        <button
          type="button"
          onClick={handleTest}
          disabled={testing}
          className="inline-flex items-center gap-1.5 rounded-md border border-zinc-300 bg-white px-3.5 py-2 text-xs font-medium text-zinc-800 hover:bg-zinc-50 disabled:opacity-50"
        >
          <Plug className="h-3.5 w-3.5 text-zinc-500" aria-hidden="true" />
          <span>{testing ? "Đang kiểm tra..." : "Kiểm tra kết nối"}</span>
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
              {testResult.ok ? "Kết nối thành công" : "Kết nối thất bại"} · {testResult.provider} ·{" "}
              {testResult.latencyMs} ms
            </p>
            <p className="mt-0.5 font-mono text-[11px] opacity-90">{testResult.message}</p>
          </div>
        </div>
      )}
    </form>
  );
}
