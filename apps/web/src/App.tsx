import { useCallback, useEffect, useMemo, useState } from "react";
import {
  VergilApiError,
  createVergilClient,
  isTauriRuntime,
  type HealthResponse,
} from "@vergil/contracts";
import { invoke } from "@tauri-apps/api/core";
import { Sidebar, type NavTab } from "./components/Sidebar.js";
import { HistoryView } from "./views/HistoryView.js";
import { ProviderSettingsView } from "./views/ProviderSettingsView.js";
import { ScanView } from "./views/ScanView.js";

const API_BASE_URL =
  import.meta.env.VITE_API_BASE_URL ?? "http://127.0.0.1:8080";

const PAGE_TITLES: Record<NavTab, string> = {
  scan: "Kiểm tra an toàn",
  history: "Lịch sử kiểm tra",
  providers: "Kết nối AI & Agent Harness",
};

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

  const [activeTab, setActiveTab] = useState<NavTab>("scan");
  const [health, setHealth] = useState<HealthResponse | null>(null);
  const [healthError, setHealthError] = useState<string | null>(null);

  const refreshHealth = useCallback(
    (signal?: AbortSignal) => {
      client
        .getHealth(signal)
        .then((data) => {
          setHealth(data);
          setHealthError(null);
        })
        .catch((err: unknown) => {
          if (signal?.aborted) return;
          setHealth(null);
          if (err instanceof VergilApiError) {
            setHealthError(`${err.code}: ${err.message}`);
          } else {
            setHealthError(err instanceof Error ? err.message : "Backend unreachable");
          }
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
    <div className="flex h-screen overflow-hidden bg-white text-zinc-900">
      <Sidebar
        activeTab={activeTab}
        onSelectTab={setActiveTab}
        runtime={client.runtime}
        health={health}
        healthError={healthError}
        onRefreshHealth={() => refreshHealth()}
      />

      <div className="flex min-w-0 flex-1 flex-col overflow-hidden">
        <header className="flex h-13 shrink-0 items-center justify-between border-b border-zinc-200 px-8">
          <h1 className="text-[15px] font-semibold tracking-tight text-zinc-900">
            {PAGE_TITLES[activeTab]}
          </h1>
          <span className="font-mono text-xs text-zinc-400">
            {API_BASE_URL || window.location.origin}
          </span>
        </header>

        <main className="flex-1 overflow-y-auto px-8 py-6">
          <div className="mx-auto max-w-3xl">
            {activeTab === "scan" && (
              <ScanView
                client={client}
                onOpenProviders={() => setActiveTab("providers")}
              />
            )}
            {activeTab === "history" && <HistoryView client={client} />}
            {activeTab === "providers" && (
              <ProviderSettingsView
                client={client}
                onUpdated={() => refreshHealth()}
              />
            )}
          </div>
        </main>
      </div>
    </div>
  );
}
