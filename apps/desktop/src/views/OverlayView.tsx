import { useEffect, useRef, useState, type MouseEvent as ReactMouseEvent } from "react";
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
import { GripHorizontal, ShieldAlert, ThumbsDown, ThumbsUp, Trash2, X } from "lucide-react";
import { AgentFindingsPanel, getAlertEvidenceReasons } from "../components/AgentFindingsPanel.js";
import { RiskBadge } from "../components/RiskBadge.js";
import { isInteractiveDragTarget, startNativeWindowDrag } from "../lib/windowDrag.js";

export interface HighlightTargetRect {
  kind: "FORM" | "SENSITIVE_INPUT" | "SUSPICIOUS_LINK";
  label: string;
  leftPct: number;
  topPct: number;
  widthPct: number;
  heightPct: number;
}

interface PendingAlertQueueInfoPayload {
  report: ScanReport;
  pendingCount: number;
  canTrashFile: boolean;
  fileName?: string | null;
  highlightTargets?: HighlightTargetRect[];
  pinnedToBrowser?: boolean;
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
  highlightTargets?: HighlightTargetRect[];
  pinnedToBrowser?: boolean;
  onResolve?: (scanId: string, action: AlertUserAction) => Promise<void> | void;
  onMoveToTrash?: (scanId: string) => Promise<void> | void;
  onFeedback?: (scanId: string, verdict: FeedbackVerdict) => Promise<void> | void;
}

function primaryActionLabel(channel: ScanReport["channel"]): string {
  switch (channel) {
    case "WEB_URL":
      return "Đóng trang";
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
  highlightTargets,
  pinnedToBrowser: pinnedToBrowserProp,
  onResolve,
  onMoveToTrash,
  onFeedback,
}: OverlayViewProps) {
  const [report, setReport] = useState<ScanReport | null>(initialReport);
  const [queueCount, setQueueCount] = useState<number>(pendingCount ?? 1);
  const [trashable, setTrashable] = useState<boolean>(canTrashFile ?? false);
  const [flaggedFileName, setFlaggedFileName] = useState<string | null>(fileName ?? null);
  const [targets, setTargets] = useState<HighlightTargetRect[]>(highlightTargets ?? []);
  const [pinnedToBrowser, setPinnedToBrowser] = useState<boolean>(pinnedToBrowserProp ?? false);
  const [cardOffset, setCardOffset] = useState<{ x: number; y: number }>({ x: 0, y: 0 });
  const dragCleanupRef = useRef<(() => void) | null>(null);
  const [confirmTrash, setConfirmTrash] = useState(false);
  const [trashing, setTrashing] = useState(false);
  const [trashError, setTrashError] = useState<string | null>(null);
  const [busyAction, setBusyAction] = useState<AlertUserAction | null>(null);
  const [submittingFeedback, setSubmittingFeedback] = useState(false);
  const [feedbackReason, setFeedbackReason] = useState("");
  const [feedbackNote, setFeedbackNote] = useState<string | null>(null);

  useEffect(() => {
    document.documentElement.style.backgroundColor = "transparent";
    document.body.classList.remove("bg-white", "text-zinc-900");
    document.body.style.backgroundColor = "transparent";
  }, []);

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
    if (highlightTargets !== undefined) {
      setTargets(highlightTargets);
    }
  }, [highlightTargets]);

  useEffect(() => {
    if (pinnedToBrowserProp !== undefined) {
      setPinnedToBrowser(pinnedToBrowserProp);
    }
  }, [pinnedToBrowserProp]);

  useEffect(() => {
    setConfirmTrash(false);
    setTrashError(null);
    setFeedbackNote(null);
    setCardOffset({ x: 0, y: 0 });
  }, [report?.scanId]);

  useEffect(() => {
    return () => {
      dragCleanupRef.current?.();
      dragCleanupRef.current = null;
    };
  }, []);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    let active = true;

    const applyQueueInfo = (info: PendingAlertQueueInfoPayload | null) => {
      if (!active || !info) return;
      setReport(info.report);
      setQueueCount(info.pendingCount);
      setTrashable(info.canTrashFile);
      setFlaggedFileName(info.fileName ?? null);
      setTargets(info.highlightTargets ?? []);
      setPinnedToBrowser(info.pinnedToBrowser ?? false);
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
    const note = feedbackReason.trim() || undefined;
    try {
      if (onFeedback) {
        await onFeedback(report.scanId, verdict);
        setFeedbackNote("Đã lưu phản hồi.");
      } else if (client) {
        const res = await client.submitFeedback(
          { scanId: report.scanId, verdict, note },
          `fb:overlay:${report.scanId}:${verdict}`,
        );
        setFeedbackNote(
          res.replayed ? "Đã ghi nhận trước đó." : "Đã lưu phản hồi để Vergil học.",
        );
      }
    } catch (err: unknown) {
      if (err instanceof VergilApiError) {
        setFeedbackNote(`${err.code}: ${err.message}`);
      } else if (typeof err === "string" && err.trim().length > 0) {
        setFeedbackNote(err);
      } else if (err instanceof Error && err.message.trim().length > 0) {
        setFeedbackNote(err.message);
      } else {
        setFeedbackNote("Không thể gửi phản hồi.");
      }
    } finally {
      setSubmittingFeedback(false);
    }
  }

  if (!report) {
    return (
      <div className="flex h-screen w-screen items-center justify-center bg-transparent p-4 select-none">
        <div className="flex w-full max-w-[640px] items-center justify-center rounded-xl border border-zinc-200 bg-white p-8 text-sm text-zinc-500 shadow-[0_20px_60px_rgba(0,0,0,0.28)] ring-1 ring-black/10">
          Đang tải thông tin cảnh báo...
        </div>
      </div>
    );
  }

  const displayFileName = flaggedFileName ?? report.targetPreview;
  const showContinueButton =
    report.channel === "WEB_URL" || report.channel === "REMOTE_ACCESS";
  const showTrashButton = report.channel === "FILE_DOWNLOAD" && trashable;
  const showFeedbackBar = Boolean(onFeedback || client);
  const evidenceReasons = getAlertEvidenceReasons(report);

  const primaryTarget = targets[0];
  const primaryCenterX = primaryTarget
    ? primaryTarget.leftPct + primaryTarget.widthPct / 2
    : null;
  const alignmentClass =
    primaryCenterX === null
      ? "justify-center"
      : primaryCenterX < 0.42
        ? "justify-end pr-6"
        : primaryCenterX > 0.58
          ? "justify-start pl-6"
          : "justify-center";

  function handleHeaderMouseDown(event: ReactMouseEvent<HTMLDivElement>) {
    if (event.button !== 0 || isInteractiveDragTarget(event.target)) return;
    if (!pinnedToBrowser) {
      startNativeWindowDrag(event);
      return;
    }

    event.preventDefault();
    dragCleanupRef.current?.();

    const startX = event.clientX;
    const startY = event.clientY;
    const originX = cardOffset.x;
    const originY = cardOffset.y;

    const onMove = (moveEvent: MouseEvent) => {
      const nextX = Math.max(-480, Math.min(480, originX + (moveEvent.clientX - startX)));
      const nextY = Math.max(-320, Math.min(320, originY + (moveEvent.clientY - startY)));
      setCardOffset({ x: nextX, y: nextY });
    };

    const cleanup = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", cleanup);
      dragCleanupRef.current = null;
    };

    dragCleanupRef.current = cleanup;
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", cleanup);
  }

  return (
    <div
      data-testid="overlay-root"
      className={`relative flex h-screen w-screen items-center overflow-hidden bg-transparent p-4 select-none ${alignmentClass}`}
    >
      {targets.map((target, idx) => (
        <div
          key={`${target.kind}-${idx}`}
          data-testid="uia-highlight-shield"
          className="pointer-events-none absolute z-0 rounded-lg border-2 border-rose-500 bg-rose-600/35 shadow-[0_0_24px_rgba(244,63,94,0.45)]"
          style={{
            left: `${target.leftPct * 100}%`,
            top: `${target.topPct * 100}%`,
            width: `${target.widthPct * 100}%`,
            height: `${target.heightPct * 100}%`,
          }}
        >
          <span className="absolute -top-6 left-0 inline-flex items-center gap-1 rounded bg-rose-600 px-2 py-0.5 text-[11px] font-semibold whitespace-nowrap text-white shadow">
            {target.label}
          </span>
        </div>
      ))}

      <div
        role="alertdialog"
        aria-modal="true"
        aria-labelledby="vergil-overlay-headline"
        style={
          pinnedToBrowser && (cardOffset.x !== 0 || cardOffset.y !== 0)
            ? { transform: `translate3d(${cardOffset.x}px, ${cardOffset.y}px, 0)` }
            : undefined
        }
        className="relative z-10 flex max-h-full w-full max-w-[640px] flex-col justify-between overflow-hidden rounded-xl border border-zinc-200 bg-white p-6 text-zinc-900 shadow-[0_20px_60px_rgba(0,0,0,0.28)] ring-1 ring-black/10"
      >
        <div className="space-y-4 overflow-y-auto pr-1">
          <div
            data-testid="overlay-drag-header"
            data-tauri-drag-region={!pinnedToBrowser ? "" : undefined}
            onMouseDown={handleHeaderMouseDown}
            title="Kéo để di chuyển cửa sổ cảnh báo"
            className="flex cursor-grab items-center justify-between gap-3 border-b border-zinc-200 pb-3 active:cursor-grabbing"
          >
            <div className="flex flex-wrap items-center gap-2 text-rose-700">
              <GripHorizontal className="h-4 w-4 shrink-0 text-zinc-400" aria-hidden="true" />
              <ShieldAlert className="h-5 w-5 shrink-0" aria-hidden="true" />
              <span className="text-sm font-semibold">Cảnh báo bảo vệ Vergil</span>
              {queueCount > 1 && (
                <span className="rounded-full border border-rose-200 bg-rose-50 px-2 py-0.5 font-mono text-[11px] font-semibold text-rose-700 tabular-nums">
                  Cảnh báo 1/{queueCount}
                </span>
              )}
              {targets.length > 0 && (
                <span className="rounded-full border border-rose-300 bg-rose-100 px-2 py-0.5 text-[11px] font-semibold text-rose-800">
                  Đã khoanh {targets.length} vùng nghi ngờ
                </span>
              )}
            </div>
            <RiskBadge level={report.riskLevel} score={report.riskScore} />
          </div>

        <div className="min-w-0 space-y-1.5">
          <h1
            id="vergil-overlay-headline"
            className="break-words text-lg font-semibold leading-snug text-zinc-900 [overflow-wrap:anywhere]"
          >
            {report.headlineVi}
          </h1>
          <p className="break-words text-sm leading-relaxed text-zinc-700 [overflow-wrap:anywhere]">
            {report.explanationVi}
          </p>
          {report.targetPreview && (
            <p
              title={report.targetPreview}
              className="truncate rounded-md bg-zinc-100 px-2.5 py-1 font-mono text-xs text-zinc-600"
            >
              {report.targetPreview}
            </p>
          )}
        </div>

        {evidenceReasons.length > 0 && (
          <div className="space-y-1.5">
            <h2 className="text-xs font-semibold uppercase tracking-wide text-zinc-500">
              Bằng chứng &amp; dấu hiệu phát hiện
            </h2>
            <ul className="list-disc space-y-1 pl-5 text-sm text-zinc-700">
              {evidenceReasons.map((reason, idx) => (
                <li key={idx} className="break-words [overflow-wrap:anywhere]">{reason}</li>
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

        <AgentFindingsPanel report={report} defaultOpen />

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
                className="cursor-pointer rounded-md border border-zinc-300 bg-white px-3 py-1.5 font-medium text-zinc-700 transition-colors hover:bg-zinc-50 disabled:cursor-not-allowed disabled:opacity-50"
              >
                Hủy
              </button>
              <button
                type="button"
                onClick={() => void handleConfirmMoveToTrash()}
                disabled={trashing}
                className="inline-flex cursor-pointer items-center gap-1.5 rounded-md bg-rose-700 px-3 py-1.5 font-semibold text-white transition-colors hover:bg-rose-800 disabled:cursor-not-allowed disabled:opacity-50"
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
            <div className="flex flex-wrap items-center gap-2">
              <span className="text-zinc-500">Đánh giá cảnh báo:</span>
              <input
                type="text"
                maxLength={300}
                value={feedbackReason}
                onChange={(e) => setFeedbackReason(e.target.value)}
                placeholder="Ghi chú lý do (tùy chọn)..."
                aria-label="Ghi chú lý do phản hồi"
                className="w-44 rounded-md border border-zinc-300 bg-white px-2 py-1 text-xs text-zinc-800 placeholder:text-zinc-400"
              />
              <button
                type="button"
                disabled={submittingFeedback}
                onClick={() => void handleFeedback("TRUE_POSITIVE")}
                className="inline-flex cursor-pointer items-center gap-1 rounded-md border border-zinc-300 bg-white px-2.5 py-1 font-medium text-zinc-700 transition-colors hover:bg-zinc-50 disabled:cursor-not-allowed disabled:opacity-50"
              >
                <ThumbsUp className="h-3 w-3" aria-hidden="true" />
                <span>Cảnh báo đúng</span>
              </button>
              <button
                type="button"
                disabled={submittingFeedback}
                onClick={() => void handleFeedback("FALSE_POSITIVE")}
                className="inline-flex cursor-pointer items-center gap-1 rounded-md border border-zinc-300 bg-white px-2.5 py-1 font-medium text-zinc-700 transition-colors hover:bg-zinc-50 disabled:cursor-not-allowed disabled:opacity-50"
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
          {showContinueButton && (
            <button
              type="button"
              onClick={() => void handleResolve("CONTINUE_ANYWAY")}
              disabled={busyAction !== null || trashing}
              className="cursor-pointer rounded-lg border border-zinc-300 bg-white px-3.5 py-2 text-sm font-medium text-zinc-700 transition-colors hover:bg-zinc-50 disabled:cursor-not-allowed disabled:opacity-50"
            >
              Vẫn tiếp tục
            </button>
          )}

          {showTrashButton && !confirmTrash && (
            <button
              type="button"
              onClick={() => setConfirmTrash(true)}
              disabled={busyAction !== null || trashing}
              className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg border border-rose-300 bg-rose-50 px-3.5 py-2 text-sm font-medium text-rose-800 transition-colors hover:bg-rose-100 disabled:cursor-not-allowed disabled:opacity-50"
            >
              <Trash2 className="h-4 w-4" aria-hidden="true" />
              <span>Chuyển vào Thùng rác</span>
            </button>
          )}

          <button
            type="button"
            onClick={() => void handleResolve("CLOSE_AND_BLOCK")}
            disabled={busyAction !== null || trashing}
            className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg bg-rose-600 px-4 py-2 text-sm font-semibold text-white transition-colors hover:bg-rose-700 disabled:cursor-not-allowed disabled:opacity-50"
          >
            <X className="h-4 w-4" aria-hidden="true" />
            <span>{primaryActionLabel(report.channel)}</span>
          </button>
        </div>
      </div>
      </div>
    </div>
  );
}
