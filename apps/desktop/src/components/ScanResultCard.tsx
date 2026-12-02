import { ThumbsDown, ThumbsUp } from "lucide-react";
import { useState } from "react";
import {
  VergilApiError,
  type FeedbackVerdict,
  type ScanReport,
  type VergilClient,
} from "@vergil/contracts";
import { AgentFindingsPanel } from "./AgentFindingsPanel.js";
import { RiskBadge } from "./RiskBadge.js";

interface Props {
  report: ScanReport;
  client: VergilClient;
  previewImageSrc?: string | null;
  previewImageLoading?: boolean;
}

export function ScanResultCard({
  report,
  client,
  previewImageSrc,
  previewImageLoading = false,
}: Props) {
  const [submitting, setSubmitting] = useState(false);
  const [feedbackReason, setFeedbackReason] = useState("");
  const [feedbackNote, setFeedbackNote] = useState<string | null>(null);
  const [imageExpanded, setImageExpanded] = useState(false);

  async function handleFeedback(verdict: FeedbackVerdict) {
    setSubmitting(true);
    setFeedbackNote(null);
    const note = feedbackReason.trim() || undefined;
    try {
      const res = await client.submitFeedback(
        { scanId: report.scanId, verdict, note },
        `fb:v1:${report.scanId}:${verdict}`,
      );
      setFeedbackNote(
        res.replayed ? "Đã ghi nhận trước đó." : "Đã lưu phản hồi để Vergil tự học.",
      );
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
      setSubmitting(false);
    }
  }

  return (
    <article className="min-w-0 overflow-hidden rounded-lg border border-zinc-200 bg-white">
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-zinc-200 px-5 py-3">
        <RiskBadge level={report.riskLevel} score={report.riskScore} />
        <span className="font-mono text-xs text-zinc-500 tabular-nums">
          {report.totalLatencyMs} ms
        </span>
      </div>

      <div className="space-y-5 px-5 py-4">
        <div className="min-w-0 space-y-1">
          <h2 className="break-words text-[15px] font-semibold text-zinc-900 [overflow-wrap:anywhere]">
            {report.headlineVi}
          </h2>
          <p className="break-words text-[13px] leading-relaxed text-zinc-600 [overflow-wrap:anywhere]">
            {report.explanationVi}
          </p>
          <p
            title={report.targetPreview}
            className="truncate pt-1 font-mono text-xs text-zinc-500"
          >
            {report.targetPreview}
          </p>
        </div>

        {previewImageLoading && (
          <div
            role="status"
            aria-label="Đang tải ảnh chụp cục bộ"
            className="h-40 animate-pulse rounded-md bg-zinc-100"
          />
        )}

        {!previewImageLoading && previewImageSrc && (
          <div className="space-y-2 rounded-md border border-zinc-200 bg-zinc-50 p-3 dark:border-zinc-700 dark:bg-zinc-900/40">
            <div className="flex items-center justify-between gap-2">
              <span className="text-xs font-semibold uppercase tracking-wide text-zinc-500">
                Ảnh chụp đã lưu cục bộ trên máy
              </span>
              <button
                type="button"
                onClick={() => setImageExpanded((v) => !v)}
                className="cursor-pointer rounded border border-zinc-300 bg-white px-2 py-0.5 text-xs font-medium text-zinc-700 transition-colors hover:bg-zinc-50 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-200"
              >
                {imageExpanded ? "Thu nhỏ" : "Phóng to"}
              </button>
            </div>
            <button
              type="button"
              onClick={() => setImageExpanded((v) => !v)}
              aria-label={imageExpanded ? "Thu nhỏ ảnh chụp" : "Phóng to ảnh chụp"}
              className={`block w-full text-left ${imageExpanded ? "cursor-zoom-out" : "cursor-zoom-in"}`}
            >
              <img
                src={previewImageSrc}
                alt="Ảnh chụp màn hình đã quét"
                className={
                  imageExpanded
                    ? "max-h-[75vh] w-full rounded bg-zinc-50 object-contain"
                    : "max-h-64 w-auto max-w-full rounded bg-zinc-50 object-contain"
                }
              />
            </button>
          </div>
        )}

        {report.channel === "CHAT_IMAGE" && !previewImageLoading && !previewImageSrc && (
          <p className="text-xs text-zinc-500">
            Không có ảnh xem trước cục bộ cho lượt quét này (ảnh chụp chỉ được lưu cục bộ trên thiết bị từ các lượt quét mới).
          </p>
        )}

        {report.reasonsVi.length > 0 && (
          <div className="space-y-1.5">
            <h3 className="text-xs font-semibold uppercase tracking-wide text-zinc-500">
              Bằng chứng phát hiện
            </h3>
            <ul className="list-disc space-y-1 pl-4 text-[13px] text-zinc-700">
              {report.reasonsVi.map((reason, idx) => (
                <li key={idx} className="break-words [overflow-wrap:anywhere]">{reason}</li>
              ))}
            </ul>
          </div>
        )}

        {report.verifyQuestions.length > 0 && (
          <div className="space-y-2.5 rounded-md border border-amber-200/80 bg-amber-50/55 px-4 py-3 dark:border-amber-800/50 dark:bg-amber-950/25">
            <h3 className="text-xs font-semibold uppercase tracking-wide text-amber-800 dark:text-amber-300">
              Câu hỏi tự kiểm chứng
            </h3>
            {report.verifyQuestions.map((q, idx) => (
              <div key={idx} className="space-y-0.5 text-[13px]">
                <p className="break-words font-medium text-zinc-900 [overflow-wrap:anywhere]">{q.questionVi}</p>
                <p className="break-words text-xs text-amber-900/85 [overflow-wrap:anywhere] dark:text-amber-200/85">{q.safeAnswerHintVi}</p>
              </div>
            ))}
          </div>
        )}

        <AgentFindingsPanel report={report} />
      </div>

      <div className="flex flex-wrap items-center justify-end gap-2 border-t border-zinc-200 bg-zinc-50/70 px-5 py-3 dark:border-zinc-700 dark:bg-zinc-900/40">
        <div className="flex flex-wrap items-center gap-2">
          <input
            type="text"
            maxLength={300}
            value={feedbackReason}
            onChange={(e) => setFeedbackReason(e.target.value)}
            placeholder="Ghi chú ngắn cho Vergil học (tùy chọn)..."
            aria-label="Ghi chú phản hồi"
            className="w-48 rounded-md border border-zinc-300 bg-white px-2.5 py-1 text-xs text-zinc-800 placeholder:text-zinc-400 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-200"
          />
          <button
            type="button"
            disabled={submitting}
            onClick={() => handleFeedback("TRUE_POSITIVE")}
            className="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-zinc-300 bg-white px-2.5 py-1.5 text-xs font-medium text-zinc-700 transition-colors hover:bg-zinc-50 disabled:cursor-not-allowed disabled:opacity-50 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-200"
          >
            <ThumbsUp className="h-3.5 w-3.5" aria-hidden="true" />
            <span>Cảnh báo đúng</span>
          </button>
          <button
            type="button"
            disabled={submitting}
            onClick={() => handleFeedback("FALSE_POSITIVE")}
            className="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-zinc-300 bg-white px-2.5 py-1.5 text-xs font-medium text-zinc-700 transition-colors hover:bg-zinc-50 disabled:cursor-not-allowed disabled:opacity-50 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-200"
          >
            <ThumbsDown className="h-3.5 w-3.5" aria-hidden="true" />
            <span>Báo nhầm</span>
          </button>
        </div>
      </div>

      {feedbackNote && (
        <p
          role="status"
          className="break-words border-t border-zinc-200 px-5 py-2 text-xs text-zinc-600 [overflow-wrap:anywhere]"
        >
          {feedbackNote}
        </p>
      )}
    </article>
  );
}
