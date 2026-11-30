import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  isTauriRuntime,
  type AlertUserAction,
  type ScanChannel,
  type ScanReport,
} from "@vergil/contracts";
import { AlertCircle, ArrowRight, ExternalLink, X } from "lucide-react";
import { RiskBadge } from "../components/RiskBadge.js";

export interface ScanErrorPayload {
  channel: ScanChannel;
  targetPreview: string;
  message: string;
}

interface ToastViewProps {
  initialReport?: ScanReport | null;
  initialError?: ScanErrorPayload | null;
  onResolve?: (scanId: string, action: AlertUserAction) => Promise<void> | void;
  onOpenDetails?: () => Promise<void> | void;
  onOpenProviders?: () => Promise<void> | void;
}

export function ToastView({
  initialReport = null,
  initialError = null,
  onResolve,
  onOpenDetails,
  onOpenProviders,
}: ToastViewProps) {
  const [report, setReport] = useState<ScanReport | null>(initialReport);
  const [scanError, setScanError] = useState<ScanErrorPayload | null>(initialError);

  useEffect(() => {
    if (initialReport !== undefined && initialReport !== null) {
      setReport(initialReport);
      setScanError(null);
    }
  }, [initialReport]);

  useEffect(() => {
    if (initialError !== undefined && initialError !== null) {
      setScanError(initialError);
      setReport(null);
    }
  }, [initialError]);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    let active = true;

    void Promise.all([
      invoke<ScanReport | null>("get_pending_alert").catch(() => null),
      invoke<ScanErrorPayload | null>("get_pending_scan_error").catch(() => null),
    ]).then(([pendingReport, pendingError]) => {
      if (!active) return;
      if (pendingReport) {
        setReport(pendingReport);
        setScanError(null);
      } else if (pendingError) {
        setScanError(pendingError);
        setReport(null);
      }
    });

    const unlistenAlertPromise = listen<ScanReport>(
      "vergil://alert-updated",
      (event) => {
        if (active) {
          setReport(event.payload);
          setScanError(null);
        }
      },
    );

    const unlistenErrorPromise = listen<ScanErrorPayload>(
      "vergil://scan-error",
      (event) => {
        if (active) {
          setScanError(event.payload);
          setReport(null);
        }
      },
    );

    return () => {
      active = false;
      void unlistenAlertPromise.then((unlisten) => unlisten());
      void unlistenErrorPromise.then((unlisten) => unlisten());
    };
  }, []);

  async function handleDismiss() {
    if (scanError) {
      if (isTauriRuntime()) {
        await invoke("dismiss_scan_error");
      } else {
        setScanError(null);
      }
      return;
    }
    if (!report) return;
    if (onResolve) {
      await onResolve(report.scanId, "DISMISS");
    } else if (isTauriRuntime()) {
      await invoke("resolve_alert", {
        scanId: report.scanId,
        action: "DISMISS",
      });
    }
  }

  async function handleOpenProviders() {
    if (onOpenProviders) {
      await onOpenProviders();
      return;
    }
    if (isTauriRuntime()) {
      await invoke("open_providers_window");
    }
  }

  async function handleOpenDetails() {
    if (onOpenDetails) {
      await onOpenDetails();
      return;
    }
    if (report && isTauriRuntime()) {
      await invoke("show_main_window");
      await invoke("resolve_alert", {
        scanId: report.scanId,
        action: "DISMISS",
      });
    }
  }

  if (scanError) {
    return (
      <div
        role="alert"
        className="flex h-screen flex-col justify-between border border-rose-200 bg-white p-4 text-zinc-900 shadow-lg select-none"
      >
        <div className="space-y-2">
          <div className="flex items-center justify-between gap-2">
            <span className="inline-flex items-center gap-1.5 rounded-md border border-rose-200 bg-rose-50 px-2 py-0.5 text-xs font-medium text-rose-800">
              <AlertCircle className="h-3.5 w-3.5 shrink-0 text-rose-600" aria-hidden="true" />
              <span>Không thể phân tích ảnh chụp</span>
            </span>
            <button
              type="button"
              aria-label="Đóng thông báo lỗi"
              onClick={() => void handleDismiss()}
              className="rounded-md p-1 text-zinc-400 hover:bg-zinc-100 hover:text-zinc-700"
            >
              <X className="h-4 w-4" aria-hidden="true" />
            </button>
          </div>

          <p className="line-clamp-3 text-xs leading-relaxed text-zinc-700">
            {scanError.message}
          </p>
        </div>

        <div className="flex items-center justify-end gap-2 pt-2">
          <button
            type="button"
            onClick={() => void handleDismiss()}
            className="rounded-md border border-zinc-300 bg-white px-2.5 py-1 text-xs font-medium text-zinc-700 hover:bg-zinc-50"
          >
            Đóng
          </button>
          <button
            type="button"
            onClick={() => void handleOpenProviders()}
            className="inline-flex items-center gap-1 rounded-md bg-zinc-900 px-2.5 py-1 text-xs font-medium text-white hover:bg-zinc-800"
          >
            <span>Kết nối AI</span>
            <ArrowRight className="h-3 w-3" aria-hidden="true" />
          </button>
        </div>
      </div>
    );
  }

  if (!report) {
    return (
      <div className="flex h-screen items-center justify-center bg-white p-4 text-xs text-zinc-500">
        Đang tải cảnh báo...
      </div>
    );
  }

  return (
    <div
      role="status"
      aria-live="polite"
      className="flex h-screen flex-col justify-between border border-zinc-200 bg-white p-4 text-zinc-900 shadow-lg select-none"
    >
      <div className="space-y-2">
        <div className="flex items-center justify-between gap-2">
          <RiskBadge level={report.riskLevel} score={report.riskScore} />
          <button
            type="button"
            aria-label="Đóng cảnh báo"
            onClick={() => void handleDismiss()}
            className="rounded-md p-1 text-zinc-400 hover:bg-zinc-100 hover:text-zinc-700"
          >
            <X className="h-4 w-4" aria-hidden="true" />
          </button>
        </div>

        <h1 className="line-clamp-1 text-sm font-semibold text-zinc-900">
          {report.headlineVi}
        </h1>
        <p className="line-clamp-2 text-xs leading-relaxed text-zinc-600">
          {report.explanationVi}
        </p>

        {report.reasonsVi.length > 0 && (
          <p className="line-clamp-1 text-[11px] font-medium text-zinc-700">
            • {report.reasonsVi[0]}
          </p>
        )}

        {report.verifyQuestions.length > 0 && (
          <p className="line-clamp-1 rounded border border-amber-200 bg-amber-50/70 px-2 py-1 text-[11px] text-amber-900">
            Kiểm chứng: {report.verifyQuestions[0]?.questionVi}
          </p>
        )}
      </div>

      <div className="flex items-center justify-end gap-2 pt-2">
        <button
          type="button"
          onClick={() => void handleDismiss()}
          className="rounded-md border border-zinc-300 bg-white px-2.5 py-1 text-xs font-medium text-zinc-700 hover:bg-zinc-50"
        >
          Đóng
        </button>
        <button
          type="button"
          onClick={() => void handleOpenDetails()}
          className="inline-flex items-center gap-1 rounded-md bg-zinc-900 px-2.5 py-1 text-xs font-medium text-white hover:bg-zinc-800"
        >
          <ExternalLink className="h-3 w-3" aria-hidden="true" />
          <span>Xem chi tiết</span>
        </button>
      </div>
    </div>
  );
}
