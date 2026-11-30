import {
  AlertCircle,
  ArrowRight,
  ChevronDown,
  Globe,
  ImageUp,
  Loader2,
  MessageSquare,
  Search,
  ShieldCheck,
  ShieldOff,
  X,
} from "lucide-react";
import { useEffect, useMemo, useState, type ChangeEvent, type FormEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  VergilApiError,
  type ActiveBrowserSnapshot,
  type BrowserActivityEvent,
  type DesktopControlClient,
  type ProtectionMode,
  type ProtectionStatus,
  type ScanReport,
  type ScanStartedEvent,
  type TriageSource,
  type VergilClient,
} from "@vergil/contracts";
import { BrowserIcon } from "../components/BrowserIcon.js";
import { SelectDropdown } from "../components/SelectDropdown.js";
import { RiskBadge } from "../components/RiskBadge.js";
import { ScanResultCard } from "../components/ScanResultCard.js";
import type { ScanErrorPayload } from "./ToastView.js";

interface Props {
  client: VergilClient;
  desktopClient: DesktopControlClient | null;
  onOpenProviders: () => void;
}

type FilterCategory = "ALL" | "RISK" | "BYPASSED";
type ManualDemoTab = "URL" | "CHAT_TEXT" | "CHAT_IMAGE";

const MAX_DEMO_IMAGE_BYTES = 5 * 1024 * 1024;

function readFileAsBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result !== "string") {
        reject(new Error("Không đọc được tệp ảnh."));
        return;
      }
      const commaIdx = reader.result.indexOf(",");
      resolve(commaIdx >= 0 ? reader.result.slice(commaIdx + 1) : reader.result);
    };
    reader.onerror = () => reject(new Error("Không đọc được tệp ảnh."));
    reader.readAsDataURL(file);
  });
}

export function MonitorView({ client, desktopClient, onOpenProviders }: Props) {
  const TRIAGE_SOURCE_LABEL: Record<TriageSource, string> = {
    LOCAL_GATE: "Lọc nhanh",
    COMMUNITY_LIST: "Cộng đồng",
    LAYA_SYSTEM_ONE: "Laya",
  };
  const [status, setStatus] = useState<ProtectionStatus>({
    isEnabled: desktopClient !== null,
    mode: "STRICT_GUARD",
    backendConnected: true,
  });
  const [activeBrowser, setActiveBrowser] = useState<ActiveBrowserSnapshot | null>(null);
  const [scanningPreview, setScanningPreview] = useState<string | null>(null);
  const [latestSpecialScan, setLatestSpecialScan] = useState<ScanReport | null>(null);
  const [scanErrorBanner, setScanErrorBanner] = useState<ScanErrorPayload | null>(null);
  const [activity, setActivity] = useState<BrowserActivityEvent[]>([]);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [filter, setFilter] = useState<FilterCategory>("ALL");

  // Web Demo interactive manual scan state
  const [demoTab, setDemoTab] = useState<ManualDemoTab>("URL");
  const [demoUrl, setDemoUrl] = useState("");
  const [demoChatText, setDemoChatText] = useState("");
  const [demoImageBase64, setDemoImageBase64] = useState<string | null>(null);
  const [demoImageName, setDemoImageName] = useState<string | null>(null);
  const [demoImageNote, setDemoImageNote] = useState("");
  const [demoScanning, setDemoScanning] = useState(false);
  const [demoError, setDemoError] = useState<string | null>(null);
  const [demoResult, setDemoResult] = useState<ScanReport | null>(null);

  useEffect(() => {
    if (!desktopClient) return;
    let active = true;

    void Promise.all([
      desktopClient.getProtectionStatus(),
      desktopClient.getActiveBrowser(),
      desktopClient.getRecentActivity(),
      invoke<ScanErrorPayload | null>("get_pending_scan_error").catch(() => null),
    ])
      .then(([st, browser, recent, pendingErr]) => {
        if (!active) return;
        setStatus(st);
        setActiveBrowser(browser);
        setActivity(recent);
        if (pendingErr) setScanErrorBanner(pendingErr);
      })
      .catch(() => {});

    const cleanups: Array<() => void> = [];

    void listen<ActiveBrowserSnapshot>("vergil://active-browser", (event) => {
      setActiveBrowser(event.payload);
    }).then((unlisten) => cleanups.push(unlisten));

    void listen<ScanStartedEvent>("vergil://scan-started", (event) => {
      setScanningPreview(event.payload.targetPreview);
      setScanErrorBanner(null);
    }).then((unlisten) => cleanups.push(unlisten));

    void listen<ScanReport>("vergil://scan-completed", (event) => {
      setScanningPreview(null);
      setScanErrorBanner(null);
      if (event.payload.channel !== "WEB_URL") {
        setLatestSpecialScan(event.payload);
      }
    }).then((unlisten) => cleanups.push(unlisten));

    void listen<ScanErrorPayload>("vergil://scan-error", (event) => {
      setScanningPreview(null);
      setScanErrorBanner(event.payload);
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

  async function handleDemoImageChange(e: ChangeEvent<HTMLInputElement>) {
    const file = e.target.files?.[0];
    if (!file) {
      setDemoImageBase64(null);
      setDemoImageName(null);
      return;
    }
    if (file.size > MAX_DEMO_IMAGE_BYTES) {
      setDemoError("Ảnh tải lên vượt quá giới hạn 5 MB.");
      setDemoImageBase64(null);
      setDemoImageName(null);
      return;
    }
    try {
      const b64 = await readFileAsBase64(file);
      setDemoError(null);
      setDemoImageBase64(b64);
      setDemoImageName(file.name);
    } catch (err: unknown) {
      setDemoError(err instanceof Error ? err.message : "Không thể đọc tệp ảnh.");
    }
  }

  async function handleDemoScanSubmit(e: FormEvent) {
    e.preventDefault();
    if (demoScanning) return;
    setDemoError(null);

    try {
      let report: ScanReport;
      setDemoScanning(true);
      if (demoTab === "URL") {
        const trimmedUrl = demoUrl.trim();
        if (!trimmedUrl) {
          setDemoError("Vui lòng nhập đường dẫn URL (http:// hoặc https://).");
          setDemoScanning(false);
          return;
        }
        report = await client.createScan({
          channel: "WEB_URL",
          input: { type: "URL", url: trimmedUrl },
        });
      } else if (demoTab === "CHAT_TEXT") {
        const trimmedText = demoChatText.trim();
        if (!trimmedText) {
          setDemoError("Vui lòng dán nội dung tin nhắn cần kiểm tra.");
          setDemoScanning(false);
          return;
        }
        report = await client.createScan({
          channel: "CHAT_TEXT",
          input: { type: "CHAT", text: trimmedText },
        });
      } else {
        if (!demoImageBase64) {
          setDemoError("Vui lòng chọn một ảnh chụp đoạn chat hoặc hóa đơn.");
          setDemoScanning(false);
          return;
        }
        report = await client.createScan({
          channel: "CHAT_IMAGE",
          input: {
            type: "CHAT",
            imageBase64: demoImageBase64,
            ...(demoImageNote.trim().length > 0 ? { text: demoImageNote.trim() } : {}),
          },
        });
      }
      setDemoResult(report);
    } catch (err: unknown) {
      if (err instanceof VergilApiError) {
        setDemoError(`${err.code}: ${err.message}`);
      } else {
        setDemoError(err instanceof Error ? err.message : "Không thể kiểm tra nội dung.");
      }
    } finally {
      setDemoScanning(false);
    }
  }

  // 1. Metrics calculations
  const totalScanned = activity.length;
  const threatsDetected = useMemo(() => {
    return activity.filter(
      (a) =>
        a.scanReport &&
        (a.scanReport.riskLevel === "HIGH" ||
          a.scanReport.riskLevel === "CRITICAL" ||
          a.scanReport.riskLevel === "MEDIUM"),
    ).length;
  }, [activity]);

  const activeBrowserDisplay = activeBrowser?.browserName ?? (desktopClient ? "Chờ mở..." : "Chế độ Web");

  // Filtered activity list
  const filteredActivity = useMemo(() => {
    if (filter === "RISK") {
      return activity.filter((a) => a.scanReport !== undefined || a.scanError !== undefined);
    }
    if (filter === "BYPASSED") {
      return activity.filter((a) => a.scanReport === undefined && a.scanError === undefined);
    }
    return activity;
  }, [activity, filter]);

  return (
    <div className="space-y-4">
      {/* 1. Hero Status Card */}
      <section className="flex flex-wrap items-center justify-between gap-4 rounded-lg border border-zinc-200 bg-white px-5 py-4">
        <div className="flex items-center gap-3.5">
          <div className="relative flex h-10 w-10 items-center justify-center rounded-lg bg-zinc-100 dark:bg-zinc-800">
            {desktopClient ? (
              status.isEnabled ? (
                <>
                  <span className="absolute -top-0.5 -right-0.5 flex h-2.5 w-2.5">
                    <span className="absolute inline-flex h-full w-full animate-ping rounded-full bg-emerald-400 opacity-75"></span>
                    <span className="relative inline-flex h-2.5 w-2.5 rounded-full bg-emerald-500"></span>
                  </span>
                  <ShieldCheck className="h-5 w-5 text-emerald-500" aria-hidden="true" />
                </>
              ) : (
                <ShieldOff className="h-5 w-5 text-zinc-400" aria-hidden="true" />
              )
            ) : (
              <Globe className="h-5 w-5 text-zinc-700" aria-hidden="true" />
            )}
          </div>
          <div>
            <div className="flex items-center gap-2">
              <h2 className="text-[14px] font-semibold text-zinc-900">
                {desktopClient
                  ? status.isEnabled
                    ? "Bảo vệ thời gian thực"
                    : "Tạm dừng giám sát"
                  : "Chế độ Web Demo"}
              </h2>
              <span
                className={`rounded-full px-2 py-0.5 text-[10px] font-medium tracking-wide uppercase ${
                  desktopClient
                    ? status.isEnabled
                      ? "bg-emerald-500/10 text-emerald-600 dark:text-emerald-400"
                      : "bg-zinc-200 text-zinc-600 dark:bg-zinc-700 dark:text-zinc-300"
                    : "bg-zinc-100 text-zinc-700"
                }`}
              >
                {desktopClient ? (status.isEnabled ? "Đang bật" : "Tắt") : "Web Demo"}
              </span>
            </div>
            <p className="text-xs text-zinc-500">
              {desktopClient
                ? activeBrowser?.host
                  ? `Đang soi: ${activeBrowser.browserName} · ${activeBrowser.host}`
                  : "Phát hiện URL trình duyệt và cảnh báo lừa đảo"
                : "Giám sát nền chỉ khả dụng trên ứng dụng Windows · Có thể kiểm tra URL, tin nhắn, hoặc ảnh ngay bên dưới"}
            </p>
          </div>
        </div>

        {desktopClient && (
          <div className="flex items-center gap-2">
            <span className="text-xs font-medium text-zinc-600 dark:text-zinc-400">
              {status.isEnabled ? "Bật" : "Tắt"}
            </span>
            <button
              type="button"
              role="switch"
              aria-checked={status.isEnabled}
              onClick={() => void toggleProtection()}
              title={status.isEnabled ? "Tạm dừng" : "Kích hoạt"}
              className={`win-toggle relative inline-flex h-6 w-11 shrink-0 cursor-pointer items-center rounded-full transition-colors ${
                status.isEnabled ? "bg-zinc-900" : "bg-zinc-300 dark:bg-zinc-700"
              }`}
            >
              <span
                className={`inline-block h-4 w-4 transform rounded-full bg-white transition-transform ${
                  status.isEnabled ? "translate-x-6" : "translate-x-1"
                }`}
              />
            </button>
          </div>
        )}
      </section>

      {/* Web Demo Interactive Manual Scan (US-15) */}
      {!desktopClient && (
        <section
          aria-label="Kiểm tra nhanh trên Web Demo"
          className="space-y-4 rounded-lg border border-zinc-200 bg-white p-5"
        >
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <h3 className="text-sm font-semibold text-zinc-900">
                Kiểm tra thủ công (Web Demo)
              </h3>
              <p className="text-xs text-zinc-500">
                Nhập đường dẫn, đoạn chat đáng ngờ hoặc tải ảnh chụp hóa đơn để hệ thống đa tác tử phân tích.
              </p>
            </div>

            <div className="flex items-center gap-1 rounded-md border border-zinc-200 bg-zinc-50 p-0.5">
              <button
                type="button"
                onClick={() => {
                  setDemoTab("URL");
                  setDemoError(null);
                }}
                aria-pressed={demoTab === "URL"}
                className={`inline-flex items-center gap-1.5 rounded px-2.5 py-1 text-xs font-medium transition-colors ${
                  demoTab === "URL" ? "bg-white text-zinc-900 shadow-xs" : "text-zinc-600 hover:text-zinc-900"
                }`}
              >
                <Globe className="h-3.5 w-3.5" aria-hidden="true" />
                <span>URL</span>
              </button>
              <button
                type="button"
                onClick={() => {
                  setDemoTab("CHAT_TEXT");
                  setDemoError(null);
                }}
                aria-pressed={demoTab === "CHAT_TEXT"}
                className={`inline-flex items-center gap-1.5 rounded px-2.5 py-1 text-xs font-medium transition-colors ${
                  demoTab === "CHAT_TEXT" ? "bg-white text-zinc-900 shadow-xs" : "text-zinc-600 hover:text-zinc-900"
                }`}
              >
                <MessageSquare className="h-3.5 w-3.5" aria-hidden="true" />
                <span>Tin nhắn</span>
              </button>
              <button
                type="button"
                onClick={() => {
                  setDemoTab("CHAT_IMAGE");
                  setDemoError(null);
                }}
                aria-pressed={demoTab === "CHAT_IMAGE"}
                className={`inline-flex items-center gap-1.5 rounded px-2.5 py-1 text-xs font-medium transition-colors ${
                  demoTab === "CHAT_IMAGE" ? "bg-white text-zinc-900 shadow-xs" : "text-zinc-600 hover:text-zinc-900"
                }`}
              >
                <ImageUp className="h-3.5 w-3.5" aria-hidden="true" />
                <span>Ảnh chụp</span>
              </button>
            </div>
          </div>

          <form onSubmit={(e) => void handleDemoScanSubmit(e)} className="space-y-3">
            {demoTab === "URL" && (
              <div className="space-y-1">
                <label htmlFor="demo-scan-url" className="block text-xs font-medium text-zinc-700">
                  Đường dẫn trang web
                </label>
                <input
                  id="demo-scan-url"
                  type="url"
                  value={demoUrl}
                  onChange={(e) => setDemoUrl(e.target.value)}
                  placeholder="https://momo-vn.com/qua-tang"
                  className="w-full rounded-md border border-zinc-300 bg-white px-3 py-2 text-[13px] text-zinc-900 placeholder:text-zinc-400 focus:border-zinc-900 focus:ring-2 focus:ring-zinc-900/10 focus:outline-none"
                />
              </div>
            )}

            {demoTab === "CHAT_TEXT" && (
              <div className="space-y-1">
                <label htmlFor="demo-scan-chat" className="block text-xs font-medium text-zinc-700">
                  Nội dung tin nhắn
                </label>
                <textarea
                  id="demo-scan-chat"
                  rows={4}
                  value={demoChatText}
                  onChange={(e) => setDemoChatText(e.target.value)}
                  placeholder="Dán đoạn hội thoại Zalo, Telegram, SMS đáng ngờ..."
                  className="w-full rounded-md border border-zinc-300 bg-white px-3 py-2 text-[13px] text-zinc-900 placeholder:text-zinc-400 focus:border-zinc-900 focus:ring-2 focus:ring-zinc-900/10 focus:outline-none"
                />
              </div>
            )}

            {demoTab === "CHAT_IMAGE" && (
              <div className="space-y-2.5">
                <div className="space-y-1">
                  <label htmlFor="demo-scan-image" className="block text-xs font-medium text-zinc-700">
                    Ảnh chụp màn hình / hóa đơn (PNG, JPG, WebP ≤ 5 MB)
                  </label>
                  <input
                    id="demo-scan-image"
                    type="file"
                    accept="image/png,image/jpeg,image/webp"
                    onChange={(e) => void handleDemoImageChange(e)}
                    className="block w-full text-xs text-zinc-700 file:mr-3 file:rounded-md file:border file:border-zinc-300 file:bg-zinc-50 file:px-3 file:py-1.5 file:text-xs file:font-medium file:text-zinc-800 hover:file:bg-zinc-100"
                  />
                  {demoImageName && (
                    <p className="font-mono text-[11px] text-zinc-500">Đã chọn: {demoImageName}</p>
                  )}
                </div>

                <div className="space-y-1">
                  <label htmlFor="demo-scan-image-note" className="block text-xs font-medium text-zinc-700">
                    Ngữ cảnh kèm theo (tùy chọn)
                  </label>
                  <input
                    id="demo-scan-image-note"
                    type="text"
                    value={demoImageNote}
                    onChange={(e) => setDemoImageNote(e.target.value)}
                    placeholder="Ví dụ: Người lạ gửi ảnh hóa đơn chuyển khoản yêu cầu bấm link..."
                    className="w-full rounded-md border border-zinc-300 bg-white px-3 py-2 text-[13px] text-zinc-900 placeholder:text-zinc-400 focus:border-zinc-900 focus:ring-2 focus:ring-zinc-900/10 focus:outline-none"
                  />
                </div>
              </div>
            )}

            <div className="flex flex-wrap items-center justify-end gap-2">
              <button
                type="submit"
                disabled={demoScanning}
                className="btn-accent inline-flex items-center gap-1.5 rounded-md px-4 py-2 text-xs font-medium disabled:opacity-50"
              >
                {demoScanning ? (
                  <>
                    <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden="true" />
                    <span>Đang phân tích...</span>
                  </>
                ) : (
                  <>
                    <Search className="h-3.5 w-3.5" aria-hidden="true" />
                    <span>Kiểm tra ngay</span>
                  </>
                )}
              </button>
            </div>
          </form>

          {demoError && (
            <div
              role="alert"
              className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-rose-200 bg-rose-50 px-3.5 py-2.5 text-xs text-rose-900"
            >
              <span>{demoError}</span>
              <button
                type="button"
                onClick={onOpenProviders}
                className="inline-flex items-center gap-1 rounded-md border border-rose-300 bg-white px-2.5 py-1 font-medium text-rose-800 hover:bg-rose-100"
              >
                <span>Kết nối AI</span>
                <ArrowRight className="h-3 w-3" aria-hidden="true" />
              </button>
            </div>
          )}

          {demoResult && <ScanResultCard report={demoResult} client={client} />}
        </section>
      )}

      {/* Mode Configuration Card */}
      {desktopClient && (
        <section className="flex flex-col gap-3 rounded-lg border border-zinc-200 bg-white p-4 sm:flex-row sm:items-center sm:justify-between dark:border-zinc-800 dark:bg-zinc-900">
          <div className="space-y-0.5">
            <h3 className="text-sm font-semibold text-zinc-900 dark:text-zinc-100">
              Chế độ bảo vệ
            </h3>
            <p className="text-xs text-zinc-500">
              {status.mode === "STRICT_GUARD"
                ? "Nghiêm ngặt: Cảnh báo mức cao và chặn trang nguy hiểm."
                : "Cảnh báo: Hiển thị thông báo nhắc nhở, không chặn trang."}
            </p>
          </div>
          <div className="shrink-0">
            <SelectDropdown<ProtectionMode>
              value={status.mode}
              options={[
                { value: "STRICT_GUARD", label: "Nghiêm ngặt" },
                { value: "WARN_ONLY", label: "Cảnh báo" },
              ]}
              onChange={(mode) => void changeMode(mode)}
              ariaLabel="Chọn chế độ bảo vệ"
            />
          </div>
        </section>
      )}

      {/* 2. Mini KPI Stats */}
      <div className="grid grid-cols-1 gap-2 sm:grid-cols-3">
        <div className="rounded-lg border border-zinc-200 bg-white p-3.5">
          <span className="text-[11px] font-medium uppercase tracking-wider text-zinc-400">
            Tổng URL đã duyệt
          </span>
          <p className="mt-1 font-mono text-xl font-bold text-zinc-900 tabular-nums">
            {totalScanned}
          </p>
        </div>

        <div className="rounded-lg border border-zinc-200 bg-white p-3.5">
          <span className="text-[11px] font-medium uppercase tracking-wider text-zinc-400">
            Nguy cơ phát hiện
          </span>
          <p className={`mt-1 font-mono text-xl font-bold tabular-nums ${threatsDetected > 0 ? "text-rose-500" : "text-emerald-500"}`}>
            {threatsDetected}
          </p>
        </div>

        <div className="rounded-lg border border-zinc-200 bg-white p-3.5">
          <span className="text-[11px] font-medium uppercase tracking-wider text-zinc-400">
            Trình duyệt hoạt động
          </span>
          <p className="mt-1 truncate font-mono text-base font-semibold text-zinc-900">
            {activeBrowserDisplay}
          </p>
        </div>
      </div>

      {scanningPreview && (
        <div
          role="status"
          className="flex items-center gap-2.5 rounded-lg border border-zinc-200 bg-zinc-50 px-4 py-2.5 text-xs text-zinc-700 dark:bg-zinc-800"
        >
          <Loader2 className="h-3.5 w-3.5 animate-spin text-zinc-500" aria-hidden="true" />
          <span className="truncate font-mono">Đang phân tích sâu {scanningPreview}</span>
        </div>
      )}

      {scanErrorBanner && (
        <div
          role="alert"
          className="flex flex-wrap items-start justify-between gap-3 rounded-lg border border-rose-200 bg-rose-50 px-4 py-3 text-xs text-rose-900 dark:border-rose-900/50 dark:bg-rose-950/40 dark:text-rose-200"
        >
          <div className="flex items-start gap-2.5">
            <AlertCircle className="mt-0.5 h-4 w-4 shrink-0 text-rose-600" aria-hidden="true" />
            <div>
              <p className="font-semibold">
                Không thể phân tích {scanErrorBanner.targetPreview}
              </p>
              <p className="mt-0.5">{scanErrorBanner.message}</p>
            </div>
          </div>
          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={onOpenProviders}
              className="inline-flex cursor-pointer items-center gap-1 rounded-md border border-rose-300 bg-rose-100 px-2.5 py-1 text-xs font-medium text-rose-900 transition-colors hover:bg-rose-200"
            >
              <span>Kết nối AI</span>
              <ArrowRight className="h-3 w-3" aria-hidden="true" />
            </button>
            <button
              type="button"
              aria-label="Đóng thông báo lỗi"
              onClick={() => {
                setScanErrorBanner(null);
                void invoke("dismiss_scan_error").catch(() => {});
              }}
              className="rounded-md p-1 text-rose-500 hover:bg-rose-100 hover:text-rose-800"
            >
              <X className="h-3.5 w-3.5" aria-hidden="true" />
            </button>
          </div>
        </div>
      )}

      {latestSpecialScan && (
        <section className="space-y-2">
          <div className="flex items-center justify-between">
            <h2 className="text-xs font-semibold uppercase tracking-wide text-zinc-500">
              Kết quả phân tích vừa hoàn tất
            </h2>
            <button
              type="button"
              onClick={() => setLatestSpecialScan(null)}
              className="text-xs text-zinc-500 hover:text-zinc-800"
            >
              Ẩn
            </button>
          </div>
          <ScanResultCard report={latestSpecialScan} client={client} />
        </section>
      )}

      {/* 3. Activity section with filters */}
      <section className="space-y-2">
        <div className="flex items-center justify-between gap-3">
          <h2 className="text-xs font-semibold uppercase tracking-wide text-zinc-500">
            Nhật ký duyệt web
          </h2>
          <div className="flex items-center gap-1">
            <button
              type="button"
              onClick={() => setFilter("ALL")}
              className={`rounded-md px-2.5 py-1 text-xs font-medium transition-colors ${
                filter === "ALL"
                  ? "bg-zinc-200 text-zinc-900 dark:bg-zinc-700 dark:text-white"
                  : "text-zinc-500 hover:text-zinc-900 dark:hover:text-white"
              }`}
            >
              Tất cả ({activity.length})
            </button>
            <button
              type="button"
              onClick={() => setFilter("RISK")}
              className={`rounded-md px-2.5 py-1 text-xs font-medium transition-colors ${
                filter === "RISK"
                  ? "bg-zinc-200 text-zinc-900 dark:bg-zinc-700 dark:text-white"
                  : "text-zinc-500 hover:text-zinc-900 dark:hover:text-white"
              }`}
            >
              Cần chú ý ({activity.filter((a) => a.scanReport !== undefined || a.scanError !== undefined).length})
            </button>
            <button
              type="button"
              onClick={() => setFilter("BYPASSED")}
              className={`rounded-md px-2.5 py-1 text-xs font-medium transition-colors ${
                filter === "BYPASSED"
                  ? "bg-zinc-200 text-zinc-900 dark:bg-zinc-700 dark:text-white"
                  : "text-zinc-500 hover:text-zinc-900 dark:hover:text-white"
              }`}
            >
              Đã bỏ qua ({activity.filter((a) => a.scanReport === undefined && a.scanError === undefined).length})
            </button>
          </div>
        </div>

        {filteredActivity.length === 0 ? (
          <div
            role="status"
            className="flex flex-col items-center justify-center rounded-lg border border-dashed border-zinc-300 py-12 text-center dark:border-zinc-700"
          >
            <Globe className="h-6 w-6 text-zinc-400" aria-hidden="true" />
            <p className="mt-2 text-xs font-medium text-zinc-500">
              Không có hoạt động nào trong bộ lọc này
            </p>
          </div>
        ) : (
          <ul className="space-y-2">
            {filteredActivity.map((item) => {
              const isSelected = selectedId === item.id;
              const hasReport = item.scanReport !== undefined;
              const hasError = item.scanError !== undefined;
              const clickable = hasReport || hasError;

              return (
                <li
                  key={item.id}
                  className={`overflow-hidden rounded-lg border transition-all ${
                    isSelected
                      ? "border-zinc-400 bg-white ring-1 ring-zinc-400 dark:border-zinc-500 dark:ring-zinc-500"
                      : "border-zinc-200 bg-white"
                  }`}
                >
                  <button
                    type="button"
                    disabled={!clickable}
                    onClick={() => setSelectedId(isSelected ? null : item.id)}
                    className="flex w-full items-center justify-between gap-4 px-4 py-3 text-left"
                  >
                    <div className="flex min-w-0 flex-1 items-center gap-3">
                      <div className="flex h-10 w-10 shrink-0 items-center justify-center">
                        <BrowserIcon name={item.browserName} className="h-9 w-9" />
                      </div>
                      <div className="min-w-0 flex-1 space-y-0.5">
                        <div className="flex items-center gap-2">
                          <span className="truncate font-mono text-xs font-semibold text-zinc-900">
                            {item.host}
                          </span>
                          <span className="rounded bg-zinc-100 px-1.5 py-0.2 font-mono text-[10px] text-zinc-500 dark:bg-zinc-800">
                            {item.browserName}
                          </span>
                        </div>
                        <p className="truncate text-xs text-zinc-500">
                          {item.scanError ?? item.triage.reasonVi}
                        </p>
                      </div>
                    </div>

                    <div className="flex shrink-0 items-center gap-2.5">
                      {item.scanReport ? (
                        <RiskBadge
                          level={item.scanReport.riskLevel}
                          score={item.scanReport.riskScore}
                        />
                      ) : item.scanError ? (
                        <span className="inline-flex items-center gap-1 rounded-md border border-rose-200 bg-rose-50 px-2 py-0.5 text-xs font-medium text-rose-800 dark:border-rose-900/50 dark:bg-rose-950/40 dark:text-rose-300">
                          Lỗi quét
                        </span>
                      ) : (
                        <span className="inline-flex items-center gap-1 rounded-md border border-zinc-200 bg-zinc-50 px-2 py-0.5 text-xs font-normal text-zinc-600 dark:border-zinc-700/60 dark:bg-zinc-800 dark:text-zinc-400">
                          Bỏ qua · {TRIAGE_SOURCE_LABEL[item.triage.source]}
                        </span>
                      )}
                      <span className="font-mono text-[11px] text-zinc-400 tabular-nums">
                        {new Date(item.observedAt).toLocaleTimeString("vi-VN")}
                      </span>
                      {clickable && (
                        <ChevronDown
                          className={`h-3.5 w-3.5 text-zinc-400 transition-transform duration-150 ${
                            isSelected ? "rotate-180" : ""
                          }`}
                        />
                      )}
                    </div>
                  </button>

                  {/* 4. Inline Expanded Details Accordion */}
                  {isSelected && hasReport && item.scanReport && (
                    <div className="border-t border-zinc-200 p-4 dark:border-zinc-700/60">
                      <ScanResultCard report={item.scanReport} client={client} />
                    </div>
                  )}

                  {isSelected && hasError && !hasReport && (
                    <div className="border-t border-zinc-200 p-4 dark:border-zinc-700/60">
                      <div
                        role="alert"
                        className="flex flex-wrap items-start justify-between gap-3 rounded-lg border border-rose-200 bg-rose-50 px-4 py-3 text-xs text-rose-900 dark:border-rose-900/50 dark:bg-rose-950/40 dark:text-rose-200"
                      >
                        <div className="flex items-start gap-2.5">
                          <AlertCircle className="mt-0.5 h-4 w-4 shrink-0 text-rose-600" aria-hidden="true" />
                          <div>
                            <p className="font-medium">{item.host}</p>
                            <p className="mt-0.5">{item.scanError}</p>
                          </div>
                        </div>
                        <button
                          type="button"
                          onClick={onOpenProviders}
                          className="inline-flex cursor-pointer items-center gap-1 rounded-md border border-rose-300 bg-rose-100 px-2.5 py-1 text-xs font-medium text-rose-900 transition-colors hover:bg-rose-200"
                        >
                          <span>Cấu hình AI</span>
                          <ArrowRight className="h-3 w-3" aria-hidden="true" />
                        </button>
                      </div>
                    </div>
                  )}
                </li>
              );
            })}
          </ul>
        )}
      </section>
    </div>
  );
}
