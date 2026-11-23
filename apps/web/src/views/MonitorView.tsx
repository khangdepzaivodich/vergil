import {
  AlertCircle,
  ArrowRight,
  ChevronDown,
  ChevronUp,
  FileWarning,
  Globe,
  ImagePlus,
  Loader2,
  MessageSquareWarning,
  Shield,
  ShieldOff,
} from "lucide-react";
import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  VergilApiError,
  type ActiveBrowserSnapshot,
  type BrowserActivityEvent,
  type DesktopControlClient,
  type ProtectionMode,
  type ProtectionStatus,
  type ScanReport,
  type ScanRequestInput,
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

type ManualKind = "CHAT" | "FILE";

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

  const [manualOpen, setManualOpen] = useState(false);
  const [manualKind, setManualKind] = useState<ManualKind>("CHAT");
  const [chatApp, setChatApp] = useState("Zalo");
  const [chatText, setChatText] = useState("");
  const [imageBase64, setImageBase64] = useState<string | null>(null);
  const [imageName, setImageName] = useState<string | null>(null);
  const [fileName, setFileName] = useState("");
  const [pdfText, setPdfText] = useState("");
  const [manualScanning, setManualScanning] = useState(false);
  const [manualReport, setManualReport] = useState<ScanReport | null>(null);
  const [manualError, setManualError] = useState<{ code: string; message: string } | null>(null);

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
      setActivity((prev) => [event.payload, ...prev.filter((i) => i.id !== event.payload.id)].slice(0, 50));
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

  function handleImageSelect(e: React.ChangeEvent<HTMLInputElement>) {
    const file = e.target.files?.[0];
    if (!file) {
      setImageBase64(null);
      setImageName(null);
      return;
    }
    setImageName(file.name);
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result === "string") {
        setImageBase64(reader.result);
      }
    };
    reader.readAsDataURL(file);
  }

  async function handleManualSubmit(e: React.FormEvent) {
    e.preventDefault();
    setManualScanning(true);
    setManualError(null);

    const payload: ScanRequestInput =
      manualKind === "CHAT"
        ? {
            channel: imageBase64 ? "CHAT_IMAGE" : "CHAT_TEXT",
            input: {
              type: "CHAT",
              sourceApp: chatApp,
              ...(chatText.trim().length > 0 ? { text: chatText.trim() } : {}),
              ...(imageBase64 ? { imageBase64 } : {}),
            },
          }
        : {
            channel: "FILE_DOWNLOAD",
            input: {
              type: "FILE",
              fileName: fileName.trim(),
              isDoubleExtension: hasDoubleExtension(fileName.trim()),
              ...(pdfText.trim().length > 0 ? { extractedPdfText: pdfText.trim() } : {}),
            },
          };

    try {
      const report = await client.createScan(payload);
      setManualReport(report);
    } catch (err: unknown) {
      setManualReport(null);
      if (err instanceof VergilApiError) {
        setManualError({ code: err.code, message: err.message });
      } else {
        setManualError({
          code: "ERROR",
          message: err instanceof Error ? err.message : "Không thể thực hiện phân tích.",
        });
      }
    } finally {
      setManualScanning(false);
    }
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
                  : "Chế độ Web — mở Desktop App để giám sát trình duyệt tự động"}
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
        <div className="flex items-center justify-between">
          <h2 className="text-xs font-semibold uppercase tracking-wide text-zinc-500">
            Hoạt động trình duyệt
          </h2>
          <button
            type="button"
            onClick={() => setManualOpen((v) => !v)}
            className="inline-flex items-center gap-1 rounded-md border border-zinc-300 bg-white px-2.5 py-1 text-xs font-medium text-zinc-700 hover:bg-zinc-50"
          >
            <span>Kiểm tra chat / ảnh / tệp</span>
            {manualOpen ? (
              <ChevronUp className="h-3.5 w-3.5" aria-hidden="true" />
            ) : (
              <ChevronDown className="h-3.5 w-3.5" aria-hidden="true" />
            )}
          </button>
        </div>

        {manualOpen && (
          <form
            onSubmit={handleManualSubmit}
            className="space-y-4 rounded-lg border border-zinc-200 bg-white p-5"
          >
            <div className="inline-flex rounded-md border border-zinc-200 bg-zinc-100/80 p-0.5 text-xs">
              <button
                type="button"
                onClick={() => setManualKind("CHAT")}
                className={`inline-flex items-center gap-1.5 rounded px-3 py-1 font-medium transition-colors ${
                  manualKind === "CHAT"
                    ? "bg-white text-zinc-900 shadow-2xs"
                    : "text-zinc-600 hover:text-zinc-900"
                }`}
              >
                <MessageSquareWarning className="h-3.5 w-3.5" aria-hidden="true" />
                <span>Zalo / WhatsApp / Ảnh bill</span>
              </button>
              <button
                type="button"
                onClick={() => setManualKind("FILE")}
                className={`inline-flex items-center gap-1.5 rounded px-3 py-1 font-medium transition-colors ${
                  manualKind === "FILE"
                    ? "bg-white text-zinc-900 shadow-2xs"
                    : "text-zinc-600 hover:text-zinc-900"
                }`}
              >
                <FileWarning className="h-3.5 w-3.5" aria-hidden="true" />
                <span>Tệp / PDF</span>
              </button>
            </div>

            {manualKind === "CHAT" ? (
              <div className="space-y-3">
                <div className="grid gap-3 sm:grid-cols-3">
                  <div className="space-y-1">
                    <label htmlFor="chat-app" className="block text-xs font-medium text-zinc-700">
                      Ứng dụng
                    </label>
                    <select
                      id="chat-app"
                      value={chatApp}
                      onChange={(e) => setChatApp(e.target.value)}
                      className="w-full rounded-md border border-zinc-300 bg-white px-2.5 py-2 text-xs text-zinc-900"
                    >
                      <option value="Zalo">Zalo</option>
                      <option value="WhatsApp">WhatsApp</option>
                      <option value="Telegram">Telegram</option>
                      <option value="Messenger">Messenger</option>
                    </select>
                  </div>
                  <div className="space-y-1 sm:col-span-2">
                    <label htmlFor="chat-image" className="block text-xs font-medium text-zinc-700">
                      Ảnh chụp khung chat / giao diện / bill (tùy chọn)
                    </label>
                    <label className="flex cursor-pointer items-center gap-2 rounded-md border border-zinc-300 bg-white px-3 py-1.5 text-xs text-zinc-700 hover:bg-zinc-50">
                      <ImagePlus className="h-3.5 w-3.5 text-zinc-500" aria-hidden="true" />
                      <span className="truncate">{imageName ?? "Chọn ảnh PNG / JPG"}</span>
                      <input
                        id="chat-image"
                        type="file"
                        accept="image/png,image/jpeg,image/webp"
                        onChange={handleImageSelect}
                        className="sr-only"
                      />
                    </label>
                  </div>
                </div>

                <div className="space-y-1">
                  <label htmlFor="chat-text" className="block text-xs font-medium text-zinc-700">
                    Nội dung tin nhắn
                  </label>
                  <textarea
                    id="chat-text"
                    rows={3}
                    value={chatText}
                    onChange={(e) => setChatText(e.target.value)}
                    className="w-full rounded-md border border-zinc-300 bg-white px-3 py-2 text-[13px] text-zinc-900 focus:border-zinc-900 focus:ring-2 focus:ring-zinc-900/10 focus:outline-none"
                  />
                </div>
              </div>
            ) : (
              <div className="space-y-3">
                <div className="space-y-1">
                  <label htmlFor="file-name" className="block text-xs font-medium text-zinc-700">
                    Tên tệp
                  </label>
                  <input
                    id="file-name"
                    type="text"
                    required
                    value={fileName}
                    onChange={(e) => setFileName(e.target.value)}
                    placeholder="HoaDon.pdf"
                    className="w-full rounded-md border border-zinc-300 bg-white px-3 py-2 text-[13px] text-zinc-900 focus:border-zinc-900 focus:ring-2 focus:ring-zinc-900/10 focus:outline-none"
                  />
                </div>
                <div className="space-y-1">
                  <label htmlFor="pdf-text" className="block text-xs font-medium text-zinc-700">
                    Nội dung PDF (tùy chọn)
                  </label>
                  <textarea
                    id="pdf-text"
                    rows={3}
                    value={pdfText}
                    onChange={(e) => setPdfText(e.target.value)}
                    className="w-full rounded-md border border-zinc-300 bg-white px-3 py-2 text-[13px] text-zinc-900 focus:border-zinc-900 focus:ring-2 focus:ring-zinc-900/10 focus:outline-none"
                  />
                </div>
              </div>
            )}

            <div className="flex justify-end">
              <button
                type="submit"
                disabled={manualScanning}
                className="rounded-md bg-zinc-900 px-4 py-2 text-xs font-medium text-white hover:bg-zinc-800 disabled:opacity-50"
              >
                {manualScanning ? "Đang phân tích..." : "Phân tích"}
              </button>
            </div>
          </form>
        )}

        {manualError && (
          <div
            role="alert"
            className="flex flex-wrap items-start justify-between gap-3 rounded-lg border border-rose-200 bg-rose-50 px-4 py-3 text-xs text-rose-900"
          >
            <div className="flex items-start gap-2.5">
              <AlertCircle className="mt-0.5 h-4 w-4 shrink-0 text-rose-600" aria-hidden="true" />
              <div>
                <p className="font-medium">{manualError.code}</p>
                <p className="mt-0.5">{manualError.message}</p>
              </div>
            </div>
            {manualError.code === "SERVICE_UNAVAILABLE" && (
              <button
                type="button"
                onClick={onOpenProviders}
                className="inline-flex items-center gap-1 rounded-md border border-rose-300 bg-white px-2.5 py-1 text-xs font-medium text-rose-900 hover:bg-rose-100/60"
              >
                <span>Cấu hình AI</span>
                <ArrowRight className="h-3 w-3" aria-hidden="true" />
              </button>
            )}
          </div>
        )}

        {manualReport && <ScanResultCard report={manualReport} client={client} />}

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
                const clickable = item.scanReport !== undefined;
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

        {selectedEvent?.scanReport && (
          <ScanResultCard report={selectedEvent.scanReport} client={client} />
        )}
      </section>
    </div>
  );
}

function hasDoubleExtension(name: string): boolean {
  const lower = name.toLowerCase();
  const dangerous = [".exe", ".scr", ".bat", ".cmd", ".vbs", ".lnk", ".msi", ".hta"];
  const dots = lower.split(".").length - 1;
  return dangerous.some((ext) => lower.endsWith(ext)) && (dots >= 2 || lower.endsWith(".lnk"));
}
