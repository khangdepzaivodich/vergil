import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  isTauriRuntime,
  type AlertUserAction,
  type ScanReport,
} from "@vergil/contracts";
import { Check, Copy, ShieldAlert, X } from "lucide-react";
import { RiskBadge } from "../components/RiskBadge.js";

interface OverlayViewProps {
  initialReport?: ScanReport | null;
  onResolve?: (scanId: string, action: AlertUserAction) => Promise<void> | void;
}

function primaryActionLabel(channel: ScanReport["channel"]): string {
  switch (channel) {
    case "WEB_URL":
      return "Đóng trang & Chặn";
    case "REMOTE_ACCESS":
      return "Đóng tab ngân hàng ngay";
    case "FILE_DOWNLOAD":
      return "Đóng cảnh báo (Không mở tệp)";
    case "CHAT_TEXT":
    case "CHAT_IMAGE":
      return "Đóng cảnh báo";
  }
}

export function OverlayView({
  initialReport = null,
  onResolve,
}: OverlayViewProps) {
  const [report, setReport] = useState<ScanReport | null>(initialReport);
  const [copied, setCopied] = useState(false);
  const [busyAction, setBusyAction] = useState<AlertUserAction | null>(null);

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

  async function handleResolve(action: AlertUserAction) {
    if (!report || busyAction) return;
    setBusyAction(action);
    try {
      if (onResolve) {
        await onResolve(report.scanId, action);
      } else if (isTauriRuntime()) {
        await invoke("resolve_alert", { scanId: report.scanId, action });
      }
    } finally {
      setBusyAction(null);
    }
  }

  async function handleCopy() {
    if (!report) return;
    await navigator.clipboard.writeText(report.shareableSummaryVi);
    setCopied(true);
    setTimeout(() => setCopied(false), 2000);
  }

  if (!report) {
    return (
      <div className="flex h-screen items-center justify-center bg-white p-6 text-sm text-zinc-500">
        Đang tải thông tin cảnh báo...
      </div>
    );
  }

  return (
    <div
      role="alertdialog"
      aria-modal="true"
      aria-labelledby="vergil-overlay-headline"
      className="flex h-screen flex-col justify-between bg-white p-6 text-zinc-900 select-none"
    >
      <div className="space-y-4 overflow-y-auto pr-1">
        <div className="flex items-center justify-between gap-3 border-b border-zinc-200 pb-3">
          <div className="flex items-center gap-2 text-rose-700">
            <ShieldAlert className="h-5 w-5 shrink-0" aria-hidden="true" />
            <span className="text-sm font-semibold">Cảnh báo bảo vệ Vergil</span>
          </div>
          <RiskBadge level={report.riskLevel} score={report.riskScore} />
        </div>

        <div className="space-y-1.5">
          <h1
            id="vergil-overlay-headline"
            className="text-lg font-semibold leading-snug text-zinc-900"
          >
            {report.headlineVi}
          </h1>
          <p className="text-sm leading-relaxed text-zinc-700">
            {report.explanationVi}
          </p>
          {report.targetPreview && (
            <p className="truncate rounded-md bg-zinc-100 px-2.5 py-1 font-mono text-xs text-zinc-600">
              {report.targetPreview}
            </p>
          )}
        </div>

        {report.reasonsVi.length > 0 && (
          <div className="space-y-1.5">
            <h2 className="text-xs font-semibold uppercase tracking-wide text-zinc-500">
              Dấu hiệu phát hiện
            </h2>
            <ul className="list-disc space-y-1 pl-5 text-sm text-zinc-700">
              {report.reasonsVi.map((reason, idx) => (
                <li key={idx}>{reason}</li>
              ))}
            </ul>
          </div>
        )}

        {report.verifyQuestions.length > 0 && (
          <div className="rounded-lg border border-amber-200 bg-amber-50/70 p-3 space-y-2">
            <h2 className="text-xs font-semibold uppercase tracking-wide text-amber-800">
              Câu hỏi tự kiểm chứng
            </h2>
            <ul className="space-y-2 text-sm text-amber-950">
              {report.verifyQuestions.slice(0, 2).map((q, idx) => (
                <li key={idx} className="space-y-0.5">
                  <p className="font-medium">{q.questionVi}</p>
                  <p className="text-xs text-amber-800">{q.safeAnswerHintVi}</p>
                </li>
              ))}
            </ul>
          </div>
        )}
      </div>

      <div className="mt-4 flex flex-wrap items-center justify-end gap-2.5 border-t border-zinc-200 pt-4">
        <button
          type="button"
          onClick={() => void handleResolve("CONTINUE_ANYWAY")}
          disabled={busyAction !== null}
          className="rounded-lg border border-zinc-300 bg-white px-3.5 py-2 text-sm font-medium text-zinc-700 hover:bg-zinc-50 disabled:opacity-50"
        >
          Vẫn tiếp tục
        </button>

        <button
          type="button"
          onClick={() => void handleCopy()}
          className="inline-flex items-center gap-1.5 rounded-lg border border-zinc-300 bg-white px-3.5 py-2 text-sm font-medium text-zinc-800 hover:bg-zinc-50"
        >
          {copied ? (
            <>
              <Check className="h-4 w-4 text-emerald-600" aria-hidden="true" />
              <span>Đã sao chép</span>
            </>
          ) : (
            <>
              <Copy className="h-4 w-4" aria-hidden="true" />
              <span>Sao chép hỏi người thân</span>
            </>
          )}
        </button>

        <button
          type="button"
          onClick={() => void handleResolve("CLOSE_AND_BLOCK")}
          disabled={busyAction !== null}
          className="inline-flex items-center gap-1.5 rounded-lg bg-rose-600 px-4 py-2 text-sm font-semibold text-white hover:bg-rose-700 disabled:opacity-50"
        >
          <X className="h-4 w-4" aria-hidden="true" />
          <span>{primaryActionLabel(report.channel)}</span>
        </button>
      </div>
    </div>
  );
}
