import { Check, Copy, ThumbsDown, ThumbsUp } from "lucide-react";
import { useState } from "react";
import {
  VergilApiError,
  type FeedbackVerdict,
  type ScanReport,
  type VergilClient,
} from "@vergil/contracts";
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
  const [copied, setCopied] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [feedbackNote, setFeedbackNote] = useState<string | null>(null);
  const [imageExpanded, setImageExpanded] = useState(false);

  async function handleCopy() {
    await navigator.clipboard.writeText(report.shareableSummaryVi);
    setCopied(true);
    setTimeout(() => setCopied(false), 2500);
  }

  async function handleFeedback(verdict: FeedbackVerdict) {
    setSubmitting(true);
    setFeedbackNote(null);
    try {
      const res = await client.submitFeedback(
        { scanId: report.scanId, verdict },
        `fb:v1:${report.scanId}:${verdict}`,
      );
      setFeedbackNote(
        res.replayed ? "Đã ghi nhận trước đó." : "Đã lưu phản hồi.",
      );
    } catch (err: unknown) {
      if (err instanceof VergilApiError) {
        setFeedbackNote(`${err.code}: ${err.message}`);
      } else {
        setFeedbackNote("Không thể gửi phản hồi.");
      }
    } finally {
      setSubmitting(false);
    }
  }

  return (
    <article className="rounded-lg border border-zinc-200 bg-white">
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-zinc-200 px-5 py-3">
        <RiskBadge level={report.riskLevel} score={report.riskScore} />
        <span className="font-mono text-xs text-zinc-500 tabular-nums">
          {report.totalLatencyMs} ms
        </span>
      </div>

      <div className="space-y-5 px-5 py-4">
        <div className="space-y-1">
          <h2 className="text-[15px] font-semibold text-zinc-900">
            {report.headlineVi}
          </h2>
          <p className="text-[13px] leading-relaxed text-zinc-600">
            {report.explanationVi}
          </p>
          <p className="truncate pt-1 font-mono text-xs text-zinc-500">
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
          <div className="space-y-2 rounded-md border border-zinc-200 bg-zinc-50 p-3">
            <div className="flex items-center justify-between gap-2">
              <span className="text-xs font-semibold uppercase tracking-wide text-zinc-500">
                Ảnh chụp đã lưu cục bộ trên máy
              </span>
              <button
                type="button"
                onClick={() => setImageExpanded((v) => !v)}
                className="rounded border border-zinc-300 bg-white px-2 py-0.5 text-xs font-medium text-zinc-700 hover:bg-zinc-50"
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
                <li key={idx}>{reason}</li>
              ))}
            </ul>
          </div>
        )}

        {report.verifyQuestions.length > 0 && (
          <div className="rounded-md border border-zinc-200 bg-zinc-50 px-4 py-3 space-y-2.5">
            <h3 className="text-xs font-semibold uppercase tracking-wide text-zinc-700">
              Câu hỏi tự kiểm chứng
            </h3>
            {report.verifyQuestions.map((q, idx) => (
              <div key={idx} className="space-y-0.5 text-[13px]">
                <p className="font-medium text-zinc-900">{q.questionVi}</p>
                <p className="text-xs text-zinc-600">{q.safeAnswerHintVi}</p>
              </div>
            ))}
          </div>
        )}

        <details className="rounded-md border border-zinc-200 px-3.5 py-2.5 text-xs">
          <summary className="cursor-pointer font-medium text-zinc-700">
            Chi tiết từng Agent ({report.agentFindings.length})
          </summary>
          <div className="mt-2.5 divide-y divide-zinc-100">
            {report.agentFindings.map((f, idx) => (
              <div
                key={`${f.agent}-${idx}`}
                className="flex items-start justify-between gap-4 py-2"
              >
                <div className="min-w-0">
                  <p className="font-mono font-medium text-zinc-800">{f.agent}</p>
                  <p className="text-zinc-600">{f.summaryVi}</p>
                </div>
                <span className="shrink-0 font-mono text-zinc-500 tabular-nums">
                  {f.score}/100 · {f.latencyMs}ms
                </span>
              </div>
            ))}
          </div>
        </details>
      </div>

      <div className="flex flex-wrap items-center justify-between gap-2 border-t border-zinc-200 bg-zinc-50/70 px-5 py-3">
        <button
          type="button"
          onClick={handleCopy}
          className="inline-flex items-center gap-1.5 rounded-md border border-zinc-300 bg-white px-3 py-1.5 text-xs font-medium text-zinc-800 hover:bg-zinc-50"
        >
          {copied ? (
            <Check className="h-3.5 w-3.5 text-emerald-600" aria-hidden="true" />
          ) : (
            <Copy className="h-3.5 w-3.5 text-zinc-500" aria-hidden="true" />
          )}
          <span>{copied ? "Đã sao chép tóm tắt" : "Sao chép hỏi người thân"}</span>
        </button>

        <div className="flex items-center gap-2">
          <button
            type="button"
            disabled={submitting}
            onClick={() => handleFeedback("TRUE_POSITIVE")}
            className="inline-flex items-center gap-1.5 rounded-md border border-zinc-300 bg-white px-2.5 py-1.5 text-xs font-medium text-zinc-700 hover:bg-zinc-50 disabled:opacity-50"
          >
            <ThumbsUp className="h-3.5 w-3.5" aria-hidden="true" />
            <span>Cảnh báo đúng</span>
          </button>
          <button
            type="button"
            disabled={submitting}
            onClick={() => handleFeedback("FALSE_POSITIVE")}
            className="inline-flex items-center gap-1.5 rounded-md border border-zinc-300 bg-white px-2.5 py-1.5 text-xs font-medium text-zinc-700 hover:bg-zinc-50 disabled:opacity-50"
          >
            <ThumbsDown className="h-3.5 w-3.5" aria-hidden="true" />
            <span>Báo nhầm</span>
          </button>
        </div>
      </div>

      {feedbackNote && (
        <p
          role="status"
          className="border-t border-zinc-200 px-5 py-2 text-xs text-zinc-600"
        >
          {feedbackNote}
        </p>
      )}
    </article>
  );
}
