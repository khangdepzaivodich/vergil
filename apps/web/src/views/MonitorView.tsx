import {
  AlertCircle,
  ArrowRight,
  Globe,
  Loader2,
  Shield,
  ShieldOff,
} from "lucide-react";
import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  type ActiveBrowserSnapshot,
  type BrowserActivityEvent,
  type DesktopControlClient,
  type ProtectionMode,
  type ProtectionStatus,
  type ScanStartedEvent,
  type TriageSource,
  type VergilClient,
} from "@vergil/contracts";
import { RiskBadge } from "../components/RiskBadge.js";
import { ScanResultCard } from "../components/ScanResultCard.js";

interface Props {
  client: VergilClient;
  desktopClient: DesktopControlClient | null;
  onOpenProviders: () => void;
}

const TRIAGE_SOURCE_LABEL: Record<TriageSource, string> = {
  LOCAL_GATE: "Lọc nhanh",
  COMMUNITY_LIST: "Cộng đồng",
  LAYA_SYSTEM_ONE: "Laya",
};

export function MonitorView({ client, desktopClient, onOpenProviders }: Props) {
  const [status, setStatus] = useState<ProtectionStatus>({
    isEnabled: true,
    mode: "STRICT_GUARD",
    backendConnected: true,
  });
  const [activeBrowser, setActiveBrowser] = useState<ActiveBrowserSnapshot | null>(null);
  const [scanningPreview, setScanningPreview] = useState<string | null>(null);
  const [activity, setActivity] = useState<BrowserActivityEvent[]>([]);
  const [selectedId, setSelectedId] = useState<string | null>(null);

  useEffect(() => {
    if (!desktopClient) return;
    let active = true;

    void Promise.all([
      desktopClient.getProtectionStatus(),
      desktopClient.getActiveBrowser(),
      desktopClient.getRecentActivity(),
    ])
      .then(([st, browser, recent]) => {
        if (!active) return;
        setStatus(st);
        setActiveBrowser(browser);
        setActivity(recent);
      })
      .catch(() => {});

    const cleanups: Array<() => void> = [];

    void listen<ActiveBrowserSnapshot>("vergil://active-browser", (event) => {
      setActiveBrowser(event.payload);
    }).then((unlisten) => cleanups.push(unlisten));

    void listen<ScanStartedEvent>("vergil://scan-started", (event) => {
      setScanningPreview(event.payload.targetPreview);
    }).then((unlisten) => cleanups.push(unlisten));

    void listen<BrowserActivityEvent>("vergil://browser-activity", (event) => {
      setScanningPreview(null);
      setActivity((prev) =>
        [event.payload, ...prev.filter((i) => i.id !== event.payload.id)].slice(0, 50),
      );
      if (event.payload.scanReport && event.payload.scanReport.riskLevel !== "LOW") {
        setSelectedId(event.payload.id);
      }
    }).then((unlisten) => cleanups.push(unlisten));

    void listen<ProtectionStatus>("vergil://protection-changed", (event) => {
      setStatus(event.payload);
    }).then((unlisten) => cleanups.push(unlisten));

    return () => {
      active = false;
      for (const unlisten of cleanups) {
        unlisten();
      }
    };
  }, [desktopClient]);

  async function toggleProtection() {
    if (!desktopClient) return;
    const next = await desktopClient.setProtectionEnabled(!status.isEnabled);
    setStatus(next);
  }

  async function changeMode(mode: ProtectionMode) {
    if (!desktopClient) return;
    const next = await desktopClient.setProtectionMode(mode);
    setStatus(next);
  }

  const selectedEvent = activity.find((item) => item.id === selectedId) ?? null;

  return (
    <div className="space-y-5">
      <section className="flex flex-wrap items-center justify-between gap-4 rounded-lg border border-zinc-200 bg-white px-5 py-4">
        <div className="flex items-center gap-3">
          <span
            className={`flex h-9 w-9 items-center justify-center rounded-lg border ${
              status.isEnabled
                ? "border-emerald-200 bg-emerald-50 text-emerald-700"
                : "border-zinc-200 bg-zinc-100 text-zinc-500"
            }`}
          >
            {status.isEnabled ? (
              <Shield className="h-4 w-4" aria-hidden="true" />
            ) : (
              <ShieldOff className="h-4 w-4" aria-hidden="true" />
            )}
          </span>
          <div>
            <p className="text-[13px] font-semibold text-zinc-900">
              {status.isEnabled ? "Đang giám sát trình duyệt" : "Đã tạm dừng giám sát"}
            </p>
            <p className="text-xs text-zinc-500">
              {activeBrowser?.host
                ? `${activeBrowser.browserName} · ${activeBrowser.host}`
                : desktopClient
                  ? "Tự động theo dõi Chrome, Edge, Cốc Cốc, Firefox"
                  : "Mở Desktop App để giám sát trình duyệt tự động"}
            </p>
          </div>
        </div>

        {desktopClient && (
          <div className="flex items-center gap-2.5">
            <div className="inline-flex rounded-md border border-zinc-200 bg-zinc-100/80 p-0.5 text-xs">
              <button
                type="button"
                onClick={() => void changeMode("STRICT_GUARD")}
                className={`rounded px-2.5 py-1 font-medium transition-colors ${
                  status.mode === "STRICT_GUARD"
                    ? "bg-white text-zinc-900 shadow-2xs"
                    : "text-zinc-600 hover:text-zinc-900"
                }`}
              >
                Chặn cảnh báo
              </button>
              <button
                type="button"
                onClick={() => void changeMode("WARN_ONLY")}
                className={`rounded px-2.5 py-1 font-medium transition-colors ${
                  status.mode === "WARN_ONLY"
                    ? "bg-white text-zinc-900 shadow-2xs"
                    : "text-zinc-600 hover:text-zinc-900"
                }`}
              >
                Nhắc nhẹ
              </button>
            </div>

            <button
              type="button"
              onClick={() => void toggleProtection()}
              className={`rounded-md px-3 py-1.5 text-xs font-medium transition-colors ${
                status.isEnabled
                  ? "border border-zinc-300 bg-white text-zinc-800 hover:bg-zinc-50"
                  : "bg-zinc-900 text-white hover:bg-zinc-800"
              }`}
            >
              {status.isEnabled ? "Tạm dừng" : "Bật lại"}
            </button>
          </div>
        )}
      </section>

      {scanningPreview && (
        <div
          role="status"
          className="flex items-center gap-2.5 rounded-lg border border-zinc-200 bg-zinc-50 px-4 py-2.5 text-xs text-zinc-700"
        >
          <Loader2 className="h-3.5 w-3.5 animate-spin text-zinc-500" aria-hidden="true" />
          <span className="truncate font-mono">Đang phân tích {scanningPreview}</span>
        </div>
      )}

      <section className="space-y-2.5">
        <h2 className="text-xs font-semibold uppercase tracking-wide text-zinc-500">
          Hoạt động trình duyệt
        </h2>

        {activity.length === 0 ? (
          <div
            role="status"
            className="flex flex-col items-center justify-center rounded-lg border border-dashed border-zinc-300 py-14 text-center"
          >
            <Globe className="h-6 w-6 text-zinc-400" aria-hidden="true" />
            <p className="mt-2 text-xs font-medium text-zinc-600">
              Chưa ghi nhận tab trình duyệt nào
            </p>
          </div>
        ) : (
          <div className="overflow-hidden rounded-lg border border-zinc-200 bg-white">
            <ul className="divide-y divide-zinc-200">
              {activity.map((item) => {
                const isSelected = selectedId === item.id;
                const clickable = item.scanReport !== undefined || item.scanError !== undefined;
                return (
                  <li key={item.id}>
                    <button
                      type="button"
                      disabled={!clickable}
                      onClick={() => setSelectedId(isSelected ? null : item.id)}
                      className={`flex w-full items-center justify-between gap-4 px-4 py-3 text-left transition-colors ${
                        clickable
                          ? isSelected
                            ? "bg-zinc-100/80"
                            : "hover:bg-zinc-50"
                          : "cursor-default"
                      }`}
                    >
                      <div className="min-w-0 flex-1 space-y-0.5">
                        <div className="flex items-center gap-2">
                          <span className="truncate font-mono text-xs font-medium text-zinc-900">
                            {item.host}
                          </span>
                          <span className="shrink-0 text-[11px] text-zinc-400">
                            {item.browserName}
                          </span>
                        </div>
                        <p className="truncate text-xs text-zinc-500">
                          {item.scanError ?? item.triage.reasonVi}
                        </p>
                      </div>

                      <div className="flex shrink-0 items-center gap-2.5">
                        {item.scanReport ? (
                          <RiskBadge
                            level={item.scanReport.riskLevel}
                            score={item.scanReport.riskScore}
                          />
                        ) : item.scanError ? (
                          <span className="inline-flex items-center gap-1 rounded-md border border-rose-200 bg-rose-50 px-2 py-0.5 text-xs font-medium text-rose-800">
                            Lỗi quét
                          </span>
                        ) : (
                          <span className="inline-flex items-center gap-1 rounded-md border border-zinc-200 bg-zinc-50 px-2 py-0.5 text-xs text-zinc-600">
                            Bỏ qua · {TRIAGE_SOURCE_LABEL[item.triage.source]}
                          </span>
                        )}
                        <span className="font-mono text-[11px] text-zinc-400 tabular-nums">
                          {new Date(item.observedAt).toLocaleTimeString("vi-VN")}
                        </span>
                      </div>
                    </button>
                  </li>
                );
              })}
            </ul>
          </div>
        )}

        {selectedEvent?.scanError && !selectedEvent.scanReport && (
          <div
            role="alert"
            className="flex flex-wrap items-start justify-between gap-3 rounded-lg border border-rose-200 bg-rose-50 px-4 py-3 text-xs text-rose-900"
          >
            <div className="flex items-start gap-2.5">
              <AlertCircle className="mt-0.5 h-4 w-4 shrink-0 text-rose-600" aria-hidden="true" />
              <div>
                <p className="font-medium">{selectedEvent.host}</p>
                <p className="mt-0.5">{selectedEvent.scanError}</p>
              </div>
            </div>
            <button
              type="button"
              onClick={onOpenProviders}
              className="inline-flex items-center gap-1 rounded-md border border-rose-300 bg-white px-2.5 py-1 text-xs font-medium text-rose-900 hover:bg-rose-100/60"
            >
              <span>Cấu hình AI</span>
              <ArrowRight className="h-3 w-3" aria-hidden="true" />
            </button>
          </div>
        )}

        {selectedEvent?.scanReport && (
          <ScanResultCard report={selectedEvent.scanReport} client={client} />
        )}
      </section>
    </div>
  );
}
