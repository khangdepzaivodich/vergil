import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  isTauriRuntime,
  VergilApiError,
  type AlertUserAction,
  type FeedbackVerdict,
  type ScanReport,
  type VergilClient,
} from "@vergil/contracts";
import { Check, Copy, ShieldAlert, ThumbsDown, ThumbsUp, Trash2, X } from "lucide-react";
import { RiskBadge } from "../components/RiskBadge.js";

interface PendingAlertQueueInfoPayload {
  report: ScanReport;
  pendingCount: number;
  canTrashFile: boolean;
  fileName?: string | null;
}

interface TrashFileResultPayload {
  moved: boolean;
  fileName: string;
  remainingAlerts: number;
}

interface OverlayViewProps {
  client?: VergilClient;
  initialReport?: ScanReport | null;
  pendingCount?: number;
  canTrashFile?: boolean;
  fileName?: string | null;
  onResolve?: (scanId: string, action: AlertUserAction) => Promise<void> | void;
  onMoveToTrash?: (scanId: string) => Promise<void> | void;
  onFeedback?: (scanId: string, verdict: FeedbackVerdict) => Promise<void> | void;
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
  client,
  initialReport = null,
  pendingCount,
  canTrashFile,
  fileName,
  onResolve,
  onMoveToTrash,
  onFeedback,
}: OverlayViewProps) {
  const [report, setReport] = useState<ScanReport | null>(initialReport);
  const [queueCount, setQueueCount] = useState<number>(pendingCount ?? 1);
  const [trashable, setTrashable] = useState<boolean>(canTrashFile ?? false);
  const [flaggedFileName, setFlaggedFileName] = useState<string | null>(fileName ?? null);
  const [confirmTrash, setConfirmTrash] = useState(false);
  const [trashing, setTrashing] = useState(false);
  const [trashError, setTrashError] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const [busyAction, setBusyAction] = useState<AlertUserAction | null>(null);
  const [submittingFeedback, setSubmittingFeedback] = useState(false);
  const [feedbackNote, setFeedbackNote] = useState<string | null>(null);

  useEffect(() => {
    if (initialReport !== undefined && initialReport !== null) {
      setReport(initialReport);
    }
  }, [initialReport]);

  useEffect(() => {
    if (pendingCount !== undefined) {
      setQueueCount(pendingCount);
    }
  }, [pendingCount]);

  useEffect(() => {
    if (canTrashFile !== undefined) {
      setTrashable(canTrashFile);
    }
  }, [canTrashFile]);

  useEffect(() => {
    if (fileName !== undefined) {
      setFlaggedFileName(fileName);
    }
  }, [fileName]);

  useEffect(() => {
    setConfirmTrash(false);
    setTrashError(null);
    setFeedbackNote(null);
  }, [report?.scanId]);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    let active = true;

    const applyQueueInfo = (info: PendingAlertQueueInfoPayload | null) => {
      if (!active || !info) return;
      setReport(info.report);
      setQueueCount(info.pendingCount);
      setTrashable(info.canTrashFile);
      setFlaggedFileName(info.fileName ?? null);
    };

    invoke<PendingAlertQueueInfoPayload | null>("get_pending_alert_queue_info")
      .then((info) => {
        if (info) {
          applyQueueInfo(info);
        } else {
          void invoke<ScanReport | null>("get_pending_alert")
            .then((pending) => {
              if (active && pending) setReport(pending);
            })
            .catch(() => {});
        }
      })
      .catch(() => {
        void invoke<ScanReport | null>("get_pending_alert")
          .then((pending) => {
            if (active && pending) setReport(pending);
          })
          .catch(() => {});
      });

    const unlistenQueuePromise = listen<PendingAlertQueueInfoPayload>(
      "vergil://alert-queue-updated",
      (event) => {
        applyQueueInfo(event.payload);
      },
    );

    const unlistenPromise = listen<ScanReport>(
      "vergil://alert-updated",
      (event) => {
        if (active) setReport(event.payload);
      },
    );

    return () => {
      active = false;
      void unlistenQueuePromise.then((unlisten) => unlisten());
      void unlistenPromise.then((unlisten) => unlisten());
    };
  }, []);

  async function handleResolve(action: AlertUserAction) {
    if (!report || busyAction || trashing) return;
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

  async function handleConfirmMoveToTrash() {
    if (!report || trashing || busyAction) return;
    setTrashing(true);
    setTrashError(null);
    try {
      if (onMoveToTrash) {
        await onMoveToTrash(report.scanId);
      } else if (isTauriRuntime()) {
        await invoke<TrashFileResultPayload>("move_alert_file_to_trash", {
          scanId: report.scanId,
          confirmed: true,
        });
      }
      setConfirmTrash(false);
    } catch (err: unknown) {
      setTrashError(
        err instanceof Error
          ? err.message
          : typeof err === "string"
            ? err
            : "Không thể chuyển tệp vào Thùng rác.",
      );
    } finally {
      setTrashing(false);
    }
  }

  async function handleFeedback(verdict: FeedbackVerdict) {
    if (!report || submittingFeedback) return;
    setSubmittingFeedback(true);
    setFeedbackNote(null);
    try {
      if (onFeedback) {
        await onFeedback(report.scanId, verdict);
        setFeedbackNote("Đã lưu phản hồi.");
      } else if (client) {
        const res = await client.submitFeedback(
          { scanId: report.scanId, verdict },
          `fb:overlay:${report.scanId}:${verdict}`,
        );
        setFeedbackNote(
          res.replayed ? "Đã ghi nhận trước đó." : "Đã lưu phản hồi.",
        );
      }
    } catch (err: unknown) {
      if (err instanceof VergilApiError) {
        setFeedbackNote(`${err.code}: ${err.message}`);
      } else {
        setFeedbackNote("Không thể gửi phản hồi.");
      }
    } finally {
      setSubmittingFeedback(false);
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

  const displayFileName = flaggedFileName ?? report.targetPreview;
  const showTrashButton = report.channel === "FILE_DOWNLOAD" && trashable;
  const showFeedbackBar = Boolean(onFeedback || client);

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
            {queueCount > 1 && (
              <span className="rounded-full border border-rose-200 bg-rose-50 px-2 py-0.5 font-mono text-[11px] font-semibold text-rose-700 tabular-nums">
                Cảnh báo 1/{queueCount}
              </span>
            )}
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
          <div className="space-y-2 rounded-lg border border-amber-200 bg-amber-50/70 p-3">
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

        {confirmTrash && showTrashButton && (
          <div
            role="region"
            aria-label="Xác nhận chuyển tệp vào Thùng rác"
            className="space-y-2.5 rounded-lg border border-rose-300 bg-rose-50/80 p-3 text-xs text-rose-950"
          >
            <p className="font-medium">
              Xác nhận chuyển tệp <span className="font-mono font-semibold">{displayFileName}</span> vào Thùng rác (có thể khôi phục trong Recycle Bin)?
            </p>
            <div className="flex flex-wrap items-center justify-end gap-2">
              <button
                type="button"
                onClick={() => {
                  setConfirmTrash(false);
                  setTrashError(null);
                }}
                disabled={trashing}
                className="rounded-md border border-zinc-300 bg-white px-3 py-1.5 font-medium text-zinc-700 hover:bg-zinc-50 disabled:opacity-50"
              >
                Hủy
              </button>
              <button
                type="button"
                onClick={() => void handleConfirmMoveToTrash()}
                disabled={trashing}
                className="inline-flex items-center gap-1.5 rounded-md bg-rose-700 px-3 py-1.5 font-semibold text-white hover:bg-rose-800 disabled:opacity-50"
              >
                <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
                <span>{trashing ? "Đang chuyển..." : "Xác nhận chuyển vào Thùng rác"}</span>
              </button>
            </div>
          </div>
        )}

        {trashError && (
          <p role="alert" className="rounded-md border border-rose-200 bg-rose-50 px-3 py-2 text-xs text-rose-800">
            {trashError}
          </p>
        )}
      </div>

      <div className="mt-4 space-y-2.5 border-t border-zinc-200 pt-3">
        {showFeedbackBar && (
          <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
            <div className="flex items-center gap-2">
              <span className="text-zinc-500">Đánh giá cảnh báo:</span>
              <button
                type="button"
                disabled={submittingFeedback}
                onClick={() => void handleFeedback("TRUE_POSITIVE")}
                className="inline-flex items-center gap-1 rounded-md border border-zinc-300 bg-white px-2.5 py-1 font-medium text-zinc-700 hover:bg-zinc-50 disabled:opacity-50"
              >
                <ThumbsUp className="h-3 w-3" aria-hidden="true" />
                <span>Cảnh báo đúng</span>
              </button>
              <button
                type="button"
                disabled={submittingFeedback}
                onClick={() => void handleFeedback("FALSE_POSITIVE")}
                className="inline-flex items-center gap-1 rounded-md border border-zinc-300 bg-white px-2.5 py-1 font-medium text-zinc-700 hover:bg-zinc-50 disabled:opacity-50"
              >
                <ThumbsDown className="h-3 w-3" aria-hidden="true" />
                <span>Báo nhầm</span>
              </button>
            </div>
            {feedbackNote && (
              <span role="status" className="text-zinc-600">
                {feedbackNote}
              </span>
            )}
          </div>
        )}

        <div className="flex flex-wrap items-center justify-end gap-2">
          <button
            type="button"
            onClick={() => void handleResolve("CONTINUE_ANYWAY")}
            disabled={busyAction !== null || trashing}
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

          {showTrashButton && !confirmTrash && (
            <button
              type="button"
              onClick={() => setConfirmTrash(true)}
              disabled={busyAction !== null || trashing}
              className="inline-flex items-center gap-1.5 rounded-lg border border-rose-300 bg-rose-50 px-3.5 py-2 text-sm font-medium text-rose-800 hover:bg-rose-100 disabled:opacity-50"
            >
              <Trash2 className="h-4 w-4" aria-hidden="true" />
              <span>Chuyển vào Thùng rác</span>
            </button>
          )}

          <button
            type="button"
            onClick={() => void handleResolve("CLOSE_AND_BLOCK")}
            disabled={busyAction !== null || trashing}
            className="inline-flex items-center gap-1.5 rounded-lg bg-rose-600 px-4 py-2 text-sm font-semibold text-white hover:bg-rose-700 disabled:opacity-50"
          >
            <X className="h-4 w-4" aria-hidden="true" />
            <span>{primaryActionLabel(report.channel)}</span>
          </button>
        </div>
      </div>
    </div>
  );
}
