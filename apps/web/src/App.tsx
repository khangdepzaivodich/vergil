import { useCallback, useEffect, useMemo, useState } from "react";
import {
  SCHEMA_VERSION,
  VergilApiError,
  createVergilClient,
  isTauriRuntime,
  type HealthResponse,
} from "@vergil/contracts";
import { invoke } from "@tauri-apps/api/core";
import { ProviderHarnessPanel } from "./components/ProviderHarnessPanel.js";
import { QuickScanPanel } from "./components/QuickScanPanel.js";

type HealthState =
  | { kind: "loading" }
  | { kind: "ready"; data: HealthResponse }
  | { kind: "error"; message: string; requestId?: string | undefined };

const API_BASE_URL =
  import.meta.env.VITE_API_BASE_URL ?? "http://127.0.0.1:8080";

export function App() {
  const inDesktop = isTauriRuntime();
  const client = useMemo(
    () =>
      createVergilClient(
        inDesktop
          ? { baseUrl: API_BASE_URL, tauriInvoke: invoke }
          : { baseUrl: API_BASE_URL },
      ),
    [inDesktop],
  );

  const [health, setHealth] = useState<HealthState>({ kind: "loading" });

  const refreshHealth = useCallback(
    (signal?: AbortSignal) => {
      client
        .getHealth(signal)
        .then((data) => {
          setHealth({ kind: "ready", data });
        })
        .catch((err: unknown) => {
          if (signal?.aborted) {
            return;
          }
          if (err instanceof VergilApiError) {
            setHealth({
              kind: "error",
              message: `${err.code}: ${err.message}`,
              requestId: err.requestId,
            });
            return;
          }
          setHealth({
            kind: "error",
            message: err instanceof Error ? err.message : "Backend unreachable",
          });
        });
    },
    [client],
  );

  useEffect(() => {
    const controller = new AbortController();
    refreshHealth(controller.signal);
    return () => controller.abort();
  }, [refreshHealth]);

  return (
    <main className="mx-auto flex min-h-screen max-w-4xl flex-col gap-6 px-6 py-10">
      <header className="space-y-2">
        <p className="text-xs font-semibold tracking-widest text-emerald-400 uppercase">
          Vergil Multi-Agent Core · Contract v{SCHEMA_VERSION}
        </p>
        <h1 className="text-3xl font-bold tracking-tight text-white">
          Vergil Anti-Scam Guardian
        </h1>
        <p className="text-sm text-slate-300">
          Chế độ chạy:{" "}
          <span className="font-mono font-semibold text-sky-300">
            {client.runtime}
          </span>
        </p>
      </header>

      <section
        aria-label="Backend health status"
        className="rounded-xl border border-slate-800 bg-slate-900/70 p-4"
      >
        {health.kind === "loading" && (
          <p className="text-sm text-slate-400">Đang kiểm tra /api/v1/health...</p>
        )}

        {health.kind === "ready" && (
          <dl className="grid grid-cols-2 gap-3 text-sm sm:grid-cols-4">
            <div>
              <dt className="text-xs text-slate-400">Trạng thái</dt>
              <dd className="font-mono font-semibold text-emerald-400">
                {health.data.status}
              </dd>
            </div>
            <div>
              <dt className="text-xs text-slate-400">PostgreSQL</dt>
              <dd className="font-mono text-slate-200">{health.data.dbStatus}</dd>
            </div>
            <div>
              <dt className="text-xs text-slate-400">AI Backend</dt>
              <dd className="font-mono text-sky-300">
                {health.data.activeLlmBackend}
              </dd>
            </div>
            <div>
              <dt className="text-xs text-slate-400">Phiên bản</dt>
              <dd className="font-mono text-slate-200">{health.data.version}</dd>
            </div>
          </dl>
        )}

        {health.kind === "error" && (
          <div role="alert" className="space-y-1 text-sm text-amber-300">
            <p className="font-medium">Chưa kết nối được Backend: {health.message}</p>
            {health.requestId !== undefined && (
              <p className="font-mono text-xs text-slate-400">
                Request ID: {health.requestId}
              </p>
            )}
          </div>
        )}
      </section>

      <QuickScanPanel client={client} />
      <ProviderHarnessPanel client={client} onUpdated={() => refreshHealth()} />
    </main>
  );
}
