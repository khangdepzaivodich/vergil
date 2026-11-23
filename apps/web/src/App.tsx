import { useMemo, useState } from "react";
import {
  createVergilClient,
  isTauriRuntime,
  type DesktopControlClient,
} from "@vergil/contracts";
import { invoke } from "@tauri-apps/api/core";
import { Sidebar, type NavTab } from "./components/Sidebar.js";
import { HistoryView } from "./views/HistoryView.js";
import { MonitorView } from "./views/MonitorView.js";
import { ProviderSettingsView } from "./views/ProviderSettingsView.js";

const API_BASE_URL =
  import.meta.env.VITE_API_BASE_URL ?? "http://127.0.0.1:8080";

const PAGE_TITLES: Record<NavTab, string> = {
  monitor: "Giám sát",
  history: "Lịch sử",
  providers: "Kết nối AI",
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
  const desktopClient = inDesktop ? (client as DesktopControlClient) : null;

  const [activeTab, setActiveTab] = useState<NavTab>("monitor");

  return (
    <div className="flex h-screen overflow-hidden bg-white text-zinc-900">
      <Sidebar activeTab={activeTab} onSelectTab={setActiveTab} />

      <div className="flex min-w-0 flex-1 flex-col overflow-hidden">
        <header className="flex h-12 shrink-0 items-center border-b border-zinc-200 px-8">
          <h1 className="text-[14px] font-semibold tracking-tight text-zinc-900">
            {PAGE_TITLES[activeTab]}
          </h1>
        </header>

        <main className="flex-1 overflow-y-auto px-8 py-6">
          <div className="mx-auto max-w-3xl">
            {activeTab === "monitor" && (
              <MonitorView
                client={client}
                desktopClient={desktopClient}
                onOpenProviders={() => setActiveTab("providers")}
              />
            )}
            {activeTab === "history" && <HistoryView client={client} />}
            {activeTab === "providers" && <ProviderSettingsView client={client} />}
          </div>
        </main>
      </div>
    </div>
  );
}
