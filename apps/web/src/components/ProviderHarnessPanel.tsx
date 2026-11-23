import { useEffect, useState } from "react";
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
  onUpdated?: () => void;
}

const PROVIDER_OPTIONS: ReadonlyArray<{ value: ProviderKind; label: string }> = [
  { value: "OPENAI_COMPATIBLE", label: "OpenAI-Compatible API (khuyên dùng < 4s)" },
  { value: "CLI_CLAUDE", label: "Claude Code CLI Harness" },
  { value: "CLI_CODEX", label: "Codex CLI Harness" },
  { value: "CLI_ANTIGRAVITY", label: "Antigravity CLI Harness" },
];

const AGENT_LABELS: ReadonlyArray<{ kind: AgentKind; label: string }> = [
  { kind: "DOMAIN", label: "Domain Agent" },
  { kind: "CONTENT_CHAT", label: "Content Agent (Web / PDF)" },
  { kind: "FORM_VISUAL", label: "Form / Visual Agent" },
  { kind: "EXPLAINER", label: "Explainer Agent" },
];

export function ProviderHarnessPanel({ client, onUpdated }: Props) {
  const [settings, setSettings] = useState<ProviderSettingsResponse | null>(null);
  const [defaultProvider, setDefaultProvider] = useState<ProviderKind>("OPENAI_COMPATIBLE");
  const [baseUrl, setBaseUrl] = useState("");
  const [apiKey, setApiKey] = useState("");
  const [model, setModel] = useState("");
  const [visionModel, setVisionModel] = useState("");
  const [overrides, setOverrides] = useState<Partial<Record<AgentKind, ProviderKind>>>({});
  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);
  const [statusMessage, setStatusMessage] = useState<string | null>(null);
  const [testResult, setTestResult] = useState<TestProviderResponse | null>(null);

  useEffect(() => {
    const controller = new AbortController();
    client
      .getProviderSettings(controller.signal)
      .then((res) => {
        setSettings(res);
        setDefaultProvider(res.defaultProvider);
        setBaseUrl(res.openaiCompat.baseUrl);
        setModel(res.openaiCompat.model);
        setVisionModel(res.openaiCompat.visionModel ?? "");
        setOverrides(res.agentOverrides);
      })
      .catch(() => {
        // Handled by parent health indicator when backend is offline
      });
    return () => controller.abort();
  }, [client]);

  async function handleSave(e: React.FormEvent) {
    e.preventDefault();
    setSaving(true);
    setStatusMessage(null);
    setTestResult(null);

    try {
      const openaiPatch: {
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
        openaiPatch.apiKey = apiKey.trim();
      }

      const updated = await client.updateProviderSettings({
        defaultProvider,
        agentOverrides: overrides,
        openaiCompat: openaiPatch,
      });
      setSettings(updated);
      setApiKey("");
      setStatusMessage("Đã lưu cấu hình AI & Agent Harness (áp dụng ngay không cần khởi động lại).");
      onUpdated?.();
    } catch (err: unknown) {
      if (err instanceof VergilApiError) {
        setStatusMessage(`Lỗi lưu cấu hình (${err.code}): ${err.message}`);
      } else {
        setStatusMessage("Không thể lưu cấu hình lên backend.");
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
        message: err instanceof Error ? err.message : "Test connection failed",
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

  return (
    <section
      aria-label="Cấu hình AI Provider và Agent Harness"
      className="rounded-xl border border-slate-800 bg-slate-900/70 p-5 space-y-4"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h2 className="text-base font-semibold text-white">
            Kết nối AI Provider & External Agent Harnesses
          </h2>
          <p className="text-xs text-slate-400">
            Cắm OpenAI-compatible API key (OpenAI, Gemini OpenAI-compat, OpenRouter, Ollama) hoặc nối trực tiếp Claude / Codex / Antigravity CLI.
          </p>
        </div>
        {settings?.openaiCompat.hasApiKey && (
          <span className="rounded-full border border-emerald-700 bg-emerald-950/70 px-2.5 py-0.5 font-mono text-xs text-emerald-300">
            API Key: {settings.openaiCompat.apiKeyHint ?? "đã lưu"}
          </span>
        )}
      </div>

      {settings && (
        <div className="flex flex-wrap gap-2">
          {settings.cliHarnesses.map((cli) => (
            <span
              key={cli.provider}
              className={`rounded-md border px-2.5 py-1 font-mono text-xs ${
                cli.isAvailable
                  ? "border-emerald-700 bg-emerald-950/60 text-emerald-200"
                  : "border-slate-700 bg-slate-950/60 text-slate-400"
              }`}
            >
              {cli.binary}: {cli.isAvailable ? "Sẵn sàng" : "Chưa có trên PATH"}
            </span>
          ))}
        </div>
      )}

      <form onSubmit={handleSave} className="space-y-4">
        <div className="grid gap-3 sm:grid-cols-2">
          <label className="space-y-1 text-xs text-slate-300 sm:col-span-2">
            <span>Provider mặc định</span>
            <select
              value={defaultProvider}
              onChange={(e) => setDefaultProvider(e.target.value as ProviderKind)}
              className="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 text-sm text-white focus:border-sky-500 focus:outline-none"
            >
              {PROVIDER_OPTIONS.map((opt) => (
                <option key={opt.value} value={opt.value}>
                  {opt.label}
                </option>
              ))}
            </select>
          </label>

          <label className="space-y-1 text-xs text-slate-300">
            <span>OpenAI-Compatible Base URL</span>
            <input
              type="url"
              placeholder="https://api.openai.com/v1"
              value={baseUrl}
              onChange={(e) => setBaseUrl(e.target.value)}
              className="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 text-sm text-white placeholder:text-slate-500 focus:border-sky-500 focus:outline-none"
            />
          </label>

          <label className="space-y-1 text-xs text-slate-300">
            <span>API Key (để trống nếu giữ nguyên khóa cũ)</span>
            <input
              type="password"
              autoComplete="off"
              placeholder={settings?.openaiCompat.hasApiKey ? "•••••••• (đã lưu)" : "sk-..."}
              value={apiKey}
              onChange={(e) => setApiKey(e.target.value)}
              className="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 text-sm text-white placeholder:text-slate-500 focus:border-sky-500 focus:outline-none"
            />
          </label>

          <label className="space-y-1 text-xs text-slate-300">
            <span>Text Model</span>
            <input
              type="text"
              placeholder="gpt-4o-mini / gemini-2.5-flash"
              value={model}
              onChange={(e) => setModel(e.target.value)}
              className="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 text-sm text-white placeholder:text-slate-500 focus:border-sky-500 focus:outline-none"
            />
          </label>

          <label className="space-y-1 text-xs text-slate-300">
            <span>Vision Model (tùy chọn, dùng cho Form/Visual Agent)</span>
            <input
              type="text"
              placeholder="Mặc định dùng Text Model"
              value={visionModel}
              onChange={(e) => setVisionModel(e.target.value)}
              className="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 text-sm text-white placeholder:text-slate-500 focus:border-sky-500 focus:outline-none"
            />
          </label>
        </div>

        <details className="rounded-lg border border-slate-800 bg-slate-950/50 p-3">
          <summary className="cursor-pointer text-xs font-medium text-slate-300">
            Ghi đè Provider riêng cho từng Agent (nâng cao)
          </summary>
          <div className="mt-3 grid gap-2 sm:grid-cols-2">
            {AGENT_LABELS.map(({ kind, label }) => (
              <label key={kind} className="space-y-1 text-xs text-slate-400">
                <span>{label}</span>
                <select
                  value={overrides[kind] ?? ""}
                  onChange={(e) => handleOverrideChange(kind, e.target.value)}
                  className="w-full rounded border border-slate-700 bg-slate-900 px-2 py-1.5 text-xs text-white"
                >
                  <option value="">Kế thừa mặc định</option>
                  {PROVIDER_OPTIONS.map((opt) => (
                    <option key={opt.value} value={opt.value}>
                      {opt.value}
                    </option>
                  ))}
                </select>
              </label>
            ))}
          </div>
        </details>

        <div className="flex flex-wrap items-center gap-3">
          <button
            type="submit"
            disabled={saving}
            className="rounded-lg bg-emerald-600 px-4 py-2 text-sm font-semibold text-white hover:bg-emerald-500 disabled:opacity-50"
          >
            {saving ? "Đang lưu..." : "Lưu cấu hình"}
          </button>
          <button
            type="button"
            onClick={handleTest}
            disabled={testing}
            className="rounded-lg border border-slate-700 bg-slate-800 px-4 py-2 text-sm font-medium text-slate-100 hover:bg-slate-700 disabled:opacity-50"
          >
            {testing ? "Đang kiểm tra..." : "Kiểm tra kết nối"}
          </button>
        </div>

        {statusMessage && (
          <p role="status" className="text-xs text-sky-300">
            {statusMessage}
          </p>
        )}

        {testResult && (
          <div
            role="status"
            className={`rounded-lg border p-3 text-xs ${
              testResult.ok
                ? "border-emerald-700 bg-emerald-950/60 text-emerald-200"
                : "border-rose-700 bg-rose-950/60 text-rose-200"
            }`}
          >
            <p className="font-semibold">
              {testResult.ok ? "Kết nối thành công" : "Kết nối thất bại"} ({testResult.provider},{" "}
              {testResult.latencyMs}ms)
            </p>
            <p className="mt-1 font-mono">{testResult.message}</p>
          </div>
        )}
      </form>
    </section>
  );
}
