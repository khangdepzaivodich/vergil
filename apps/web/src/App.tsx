import { useEffect, useMemo, useState } from "react";
import {
  SCHEMA_VERSION,
  VergilApiError,
  createVergilClient,
  isTauriRuntime,
  type HealthResponse,
} from "@vergil/contracts";
import { invoke } from "@tauri-apps/api/core";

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

  useEffect(() => {
    const controller = new AbortController();
    client
      .getHealth(controller.signal)
      .then((data) => {
        setHealth({ kind: "ready", data });
      })
      .catch((err: unknown) => {
        if (controller.signal.aborted) {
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
    return () => controller.abort();
  }, [client]);

  return (
    <main className="mx-auto flex min-h-screen max-w-3xl flex-col justify-center gap-6 px-6 py-12">
      <header className="space-y-2">
        <p className="text-xs font-semibold tracking-widest text-emerald-400 uppercase">
          Vergil Foundation · Contract v{SCHEMA_VERSION}
        </p>
        <h1 className="text-3xl font-bold tracking-tight text-white">
          Vergil Anti-Scam Guardian
        </h1>
        <p className="text-sm text-slate-300">
          Giao diện dùng chung cho Tauri v2 Desktop và Web Demo. Chế độ hiện tại:{" "}
          <span className="font-mono font-semibold text-sky-300">
            {client.runtime}
          </span>
        </p>
      </header>

      <section
        aria-label="Backend health status"
        className="rounded-xl border border-slate-800 bg-slate-900/70 p-5"
      >
        <h2 className="mb-3 text-sm font-semibold text-slate-200">
          Trạng thái kết nối Rust Backend ({API_BASE_URL})
        </h2>

        {health.kind === "loading" && (
          <p className="text-sm text-slate-400">Đang kiểm tra /api/v1/health...</p>
        )}

        {health.kind === "ready" && (
          <dl className="grid grid-cols-2 gap-3 text-sm">
            <div>
              <dt className="text-slate-400">Trạng thái</dt>
              <dd className="font-mono font-semibold text-emerald-400">
                {health.data.status}
              </dd>
            </div>
            <div>
              <dt className="text-slate-400">PostgreSQL</dt>
              <dd className="font-mono text-slate-200">{health.data.dbStatus}</dd>
            </div>
            <div>
              <dt className="text-slate-400">LLM Backend</dt>
              <dd className="font-mono text-slate-200">
                {health.data.activeLlmBackend}
              </dd>
            </div>
            <div>
              <dt className="text-slate-400">Phiên bản</dt>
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
    </main>
  );
}
