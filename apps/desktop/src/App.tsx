import { AlertTriangle } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  createVergilClient,
  isTauriRuntime,
  VergilApiError,
  type DesktopControlClient,
  type ProviderSettingsResponse,
} from "@vergil/contracts";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { Sidebar, type NavTab } from "./components/Sidebar.js";
import { evaluateAiConnection, type AiConnectionState } from "./lib/aiConnection.js";
import { BatchScanView } from "./views/BatchScanView.js";
import { HistoryView } from "./views/HistoryView.js";
import { LearningView } from "./views/LearningView.js";
import { MonitorView } from "./views/MonitorView.js";
import { OverlayView } from "./views/OverlayView.js";
import { ProgressView } from "./views/ProgressView.js";
import { ProviderSettingsView } from "./views/ProviderSettingsView.js";
import { SettingsView } from "./views/SettingsView.js";
import { SnipIntroView } from "./views/SnipIntroView.js";
import { SnipView } from "./views/SnipView.js";
import { ToastView } from "./views/ToastView.js";

const API_BASE_URL =
  import.meta.env.VITE_API_BASE_URL ?? "http://127.0.0.1:8080";

const PAGE_TITLES: Record<NavTab, string> = {
  monitor: "Giám sát",
  scanner: "Kiểm tra",
  history: "Lịch sử",
  learning: "Tự học",
  providers: "Kết nối AI",
  settings: "Cài đặt",
};

export function App({
  injectedClient,
}: {
  injectedClient?: ReturnType<typeof createVergilClient>;
} = {}) {
  const [hashRoute, setHashRoute] = useState<string>(() => window.location.hash);
  const inDesktop = isTauriRuntime();
  const client = useMemo(
    () =>
      injectedClient ??
      createVergilClient(
        inDesktop
          ? { baseUrl: API_BASE_URL, tauriInvoke: invoke }
          : { baseUrl: API_BASE_URL },
      ),
    [inDesktop, injectedClient],
  );

  useEffect(() => {
    const onHashChange = () => setHashRoute(window.location.hash);
    window.addEventListener("hashchange", onHashChange);
    return () => window.removeEventListener("hashchange", onHashChange);
  }, []);

  if (hashRoute.startsWith("#/overlay")) {
    return <OverlayView client={client} />;
  }
  if (hashRoute.startsWith("#/progress")) {
    return <ProgressView />;
  }
  if (hashRoute.startsWith("#/toast")) {
    return <ToastView />;
  }
  if (hashRoute.startsWith("#/snip-intro")) {
    return <SnipIntroView />;
  }
  if (hashRoute.startsWith("#/snip")) {
    return <SnipView />;
  }

  return <MainShell client={client} inDesktop={inDesktop} />;
}

function MainShell({
  client,
  inDesktop,
}: {
  client: ReturnType<typeof createVergilClient>;
  inDesktop: boolean;
}) {
  const desktopClient = inDesktop ? (client as DesktopControlClient) : null;

  const [activeTab, setActiveTab] = useState<NavTab>("monitor");
  const [pendingProposalsCount, setPendingProposalsCount] = useState<number>(0);
  const [aiConnection, setAiConnection] = useState<AiConnectionState>({ status: "loading" });
  const aiStatusRef = useRef<AiConnectionState["status"]>(aiConnection.status);
  aiStatusRef.current = aiConnection.status;
  const aiCheckedClientRef = useRef<ReturnType<typeof createVergilClient> | null>(null);
  const [darkMode, setDarkMode] = useState<boolean>(
    () => localStorage.getItem("vergil:darkMode") === "true",
  );
  const [uiOpacity, setUiOpacity] = useState<number>(() => {
    const raw = localStorage.getItem("vergil:uiOpacity");
    if (raw === null || raw.trim() === "") return 100;
    const saved = Number(raw);
    return Number.isFinite(saved) && saved >= 50 && saved <= 100 ? saved : 100;
  });
  const [closeToTray, setCloseToTray] = useState<boolean>(
    () => localStorage.getItem("vergil:closeToTray") !== "false",
  );

  useEffect(() => {
    localStorage.setItem("vergil:closeToTray", String(closeToTray));
    if (inDesktop) {
      invoke("set_close_to_tray", { enabled: closeToTray }).catch(() => {});
    }
  }, [closeToTray, inDesktop]);

  useEffect(() => {
    document.documentElement.classList.toggle("dark", darkMode);
    localStorage.setItem("vergil:darkMode", String(darkMode));
    if (inDesktop) {
      invoke("set_window_theme", { dark: darkMode }).catch(() => {});
    }
  }, [darkMode, inDesktop]);

  useEffect(() => {
    const clamped = Math.min(100, Math.max(50, uiOpacity));
    localStorage.setItem("vergil:uiOpacity", String(clamped));
    document.documentElement.style.setProperty(
      "--bg-alpha",
      String(clamped / 100),
    );
  }, [uiOpacity]);

  useEffect(() => {
    if (!inDesktop) return;
    invoke<string | null>("get_windows_accent_color")
      .then((hex) => {
        if (!hex || !/^#[0-9a-fA-F]{6}$/.test(hex)) return;
        const r = parseInt(hex.slice(1, 3), 16);
        const g = parseInt(hex.slice(3, 5), 16);
        const b = parseInt(hex.slice(5, 7), 16);
        const luminance = (0.299 * r + 0.587 * g + 0.114 * b) / 255;
        document.documentElement.style.setProperty("--win-accent", hex);
        document.documentElement.style.setProperty(
          "--win-accent-text",
          luminance > 0.6 ? "#18181b" : "#ffffff",
        );
      })
      .catch(() => {});
  }, [inDesktop]);

  useEffect(() => {
    const controller = new AbortController();
    client
      .getLearningOverview(controller.signal)
      .then((ov) => {
        if (!controller.signal.aborted) {
          setPendingProposalsCount(ov.pendingProposals);
        }
      })
      .catch(() => {});
    return () => controller.abort();
  }, [client, activeTab]);

  useEffect(() => {
    const sameClient = aiCheckedClientRef.current === client;
    if (
      sameClient &&
      (aiStatusRef.current === "connected" || aiStatusRef.current === "disconnected")
    ) {
      return;
    }
    aiCheckedClientRef.current = client;
    const controller = new AbortController();
    client
      .getProviderSettings(controller.signal)
      .then((res) => {
        if (!controller.signal.aborted) {
          setAiConnection(evaluateAiConnection(res));
        }
      })
      .catch((err: unknown) => {
        if (controller.signal.aborted) {
          return;
        }
        if (err instanceof VergilApiError && err.code === "RATE_LIMITED") {
          return;
        }
        setAiConnection({
          status: "unreachable",
          reason:
            "Không kết nối được dịch vụ nền Vergil. Hãy kiểm tra lại trong mục Kết nối AI.",
        });
      });
    return () => controller.abort();
  }, [client, activeTab]);

  const handleProviderSettingsChange = useCallback((next: ProviderSettingsResponse) => {
    setAiConnection(evaluateAiConnection(next));
  }, []);

  useEffect(() => {
    if (!inDesktop) return;
    const unlistenPromise = listen<string>("vergil://navigate-tab", (event) => {
      if (
        event.payload === "monitor" ||
        event.payload === "scanner" ||
        event.payload === "history" ||
        event.payload === "learning" ||
        event.payload === "providers" ||
        event.payload === "settings"
      ) {
        setActiveTab(event.payload);
      }
    });
    return () => {
      void unlistenPromise.then((unlisten) => unlisten());
    };
  }, [inDesktop]);

  const aiDisconnected =
    aiConnection.status === "disconnected" || aiConnection.status === "unreachable";

  return (
    <div className="flex h-screen overflow-hidden bg-app-surface text-zinc-900">
      <Sidebar
        activeTab={activeTab}
        onSelectTab={setActiveTab}
        pendingProposalsCount={pendingProposalsCount}
        aiDisconnected={aiDisconnected}
      />

      <div className="flex min-w-0 flex-1 flex-col overflow-hidden">
        <main className="flex-1 overflow-y-auto px-4 py-5 sm:px-6 sm:py-6 lg:px-10 lg:py-8">
          <div
            key={activeTab}
            className="page-fade-in mx-auto max-w-3xl xl:max-w-5xl 2xl:max-w-6xl"
          >
            <h1 className="mb-6 text-2xl font-semibold tracking-tight text-zinc-900 lg:text-[28px]">
              {PAGE_TITLES[activeTab]}
            </h1>
            {activeTab !== "providers" && aiDisconnected && (
              <div
                role="status"
                data-testid="ai-disconnected-banner"
                className={`mb-5 flex flex-wrap items-center justify-between gap-3 rounded-lg border px-4 py-3 text-xs ${
                  aiConnection.status === "unreachable"
                    ? "border-rose-200 bg-rose-50 text-rose-950 dark:border-rose-500/30 dark:bg-rose-950/35 dark:text-rose-100"
                    : "border-amber-200 bg-amber-50 text-amber-950 dark:border-amber-500/30 dark:bg-amber-950/35 dark:text-amber-100"
                }`}
              >
                <div className="flex min-w-0 flex-1 items-start gap-2.5">
                  <AlertTriangle
                    className={`mt-0.5 h-4 w-4 shrink-0 ${
                      aiConnection.status === "unreachable"
                        ? "text-rose-600 dark:text-rose-400"
                        : "text-amber-600 dark:text-amber-400"
                    }`}
                    aria-hidden="true"
                  />
                  <div className="space-y-0.5">
                    <p className="font-semibold">
                      {aiConnection.status === "unreachable"
                        ? "Không kết nối được dịch vụ AI"
                        : "Chưa kết nối tới AI"}
                    </p>
                    <p className="opacity-90">{aiConnection.reason}</p>
                  </div>
                </div>
                <button
                  type="button"
                  onClick={() => setActiveTab("providers")}
                  className="btn-accent shrink-0 rounded-md px-3 py-1.5 text-xs font-medium"
                >
                  Kết nối AI ngay
                </button>
              </div>
            )}
            {activeTab === "monitor" && (
              <MonitorView
                client={client}
                desktopClient={desktopClient}
                onOpenProviders={() => setActiveTab("providers")}
                onOpenScanner={() => setActiveTab("scanner")}
              />
            )}
            {activeTab === "scanner" && (
              <BatchScanView
                client={client}
                desktopClient={desktopClient}
                onOpenProviders={() => setActiveTab("providers")}
              />
            )}
            {activeTab === "history" && (
              <HistoryView client={client} desktopClient={desktopClient} />
            )}
            {activeTab === "learning" && (
              <LearningView
                client={client}
                onPendingCountChange={setPendingProposalsCount}
              />
            )}
            {activeTab === "providers" && (
              <ProviderSettingsView
                client={client}
                onSettingsChange={handleProviderSettingsChange}
              />
            )}
            {activeTab === "settings" && (
              <SettingsView
                darkMode={darkMode}
                onToggleDarkMode={setDarkMode}
                uiOpacity={uiOpacity}
                onChangeUiOpacity={(val) =>
                  setUiOpacity(Math.min(100, Math.max(50, Math.round(val))))
                }
                closeToTray={closeToTray}
                onToggleCloseToTray={setCloseToTray}
              />
            )}
          </div>
        </main>
      </div>
    </div>
  );
}
