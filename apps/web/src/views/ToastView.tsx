import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  isTauriRuntime,
  type AlertUserAction,
  type ScanReport,
} from "@vergil/contracts";
import { ExternalLink, X } from "lucide-react";
import { RiskBadge } from "../components/RiskBadge.js";

interface ToastViewProps {
  initialReport?: ScanReport | null;
  onResolve?: (scanId: string, action: AlertUserAction) => Promise<void> | void;
  onOpenDetails?: () => Promise<void> | void;
}

export function ToastView({
  initialReport = null,
  onResolve,
  onOpenDetails,
}: ToastViewProps) {
  const [report, setReport] = useState<ScanReport | null>(initialReport);

  useEffect(() => {
    if (initialReport !== undefined && initialReport !== null) {
      setReport(initialReport);
    }
  }, [initialReport]);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    let active = true;

    invoke<ScanReport | null>("get_pending_alert")
      .then((pending) => {
        if (active && pending) setReport(pending);
      })
      .catch(() => {});

    const unlistenPromise = listen<ScanReport>(
      "vergil://alert-updated",
      (event) => {
        if (active) setReport(event.payload);
      },
    );

    return () => {
      active = false;
      void unlistenPromise.then((unlisten) => unlisten());
    };
  }, []);

  async function handleDismiss() {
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

  if (!report) {
    return (
      <div className="flex h-screen items-center justify-center bg-white p-4 text-xs text-zinc-500">
        Đang tải cảnh báo...
      </div>
    );
  }

  return (
    <div className="flex h-screen flex-col justify-between border border-zinc-200 bg-white p-4 text-zinc-900 shadow-lg select-none">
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
