import { useState } from "react";
import {
  VergilApiError,
  type FeedbackVerdict,
  type RiskLevel,
  type ScanReport,
  type ScanRequestInput,
  type VergilClient,
} from "@vergil/contracts";

interface Props {
  client: VergilClient;
}

const RISK_STYLE: Record<RiskLevel, { label: string; classes: string }> = {
  LOW: {
    label: "THẤP (An toàn)",
    classes: "border-emerald-700 bg-emerald-950/70 text-emerald-200",
  },
  MEDIUM: {
    label: "TRUNG BÌNH (Cẩn trọng)",
    classes: "border-amber-700 bg-amber-950/70 text-amber-200",
  },
  HIGH: {
    label: "CAO (Nghi lừa đảo)",
    classes: "border-orange-700 bg-orange-950/70 text-orange-200",
  },
  CRITICAL: {
    label: "NGUY HIỂM (Chặn ngay)",
    classes: "border-rose-700 bg-rose-950/70 text-rose-200",
  },
};

export function QuickScanPanel({ client }: Props) {
  const [urlInput, setUrlInput] = useState("https://momo-vn.com/nhan-qua");
  const [scanning, setScanning] = useState(false);
  const [report, setReport] = useState<ScanReport | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const [feedbackStatus, setFeedbackStatus] = useState<string | null>(null);

  async function runScan(payload: ScanRequestInput) {
    setScanning(true);
    setErrorMsg(null);
    setFeedbackStatus(null);
    setCopied(false);
    try {
      const res = await client.createScan(payload);
      setReport(res);
    } catch (err: unknown) {
      if (err instanceof VergilApiError) {
        setErrorMsg(`${err.code}: ${err.message}`);
      } else {
        setErrorMsg(err instanceof Error ? err.message : "Scan failed");
      }
    } finally {
      setScanning(false);
    }
  }

  async function handleCopySummary() {
    if (!report) return;
    await navigator.clipboard.writeText(report.shareableSummaryVi);
    setCopied(true);
    setTimeout(() => setCopied(false), 3000);
  }

  async function handleFeedback(verdict: FeedbackVerdict) {
    if (!report) return;
    try {
      const res = await client.submitFeedback(
        { scanId: report.scanId, verdict },
        `fb:v1:${report.scanId}:${verdict}`,
      );
      setFeedbackStatus(
        res.replayed
          ? "Phản hồi này đã được ghi nhận trước đó."
          : "Cảm ơn! Hệ thống đã ghi nhận phản hồi để tinh chỉnh độ chính xác.",
      );
    } catch (err: unknown) {
      setFeedbackStatus(err instanceof Error ? err.message : "Gửi phản hồi thất bại.");
    }
  }

  return (
    <section
      aria-label="Kiểm thử quét lừa đảo trực tiếp"
      className="rounded-xl border border-slate-800 bg-slate-900/70 p-5 space-y-4"
    >
      <div>
        <h2 className="text-base font-semibold text-white">
          Quét nhanh URL / Tệp tải về (Privacy-First)
        </h2>
        <p className="text-xs text-slate-400">
          Không phân tích tin nhắn chat cá nhân để bảo vệ quyền riêng tư. Chỉ kiểm tra tên miền, nội dung trang web, biểu mẫu/ảnh và tệp tải về.
        </p>
      </div>

      <div className="flex flex-wrap gap-2">
        <button
          type="button"
          disabled={scanning}
          onClick={() =>
            runScan({
              channel: "WEB_URL",
              input: {
                type: "URL",
                url: "https://momo-vn.com/nhan-qua",
                pageTitle: "Nhận thưởng MoMo 5.000.000đ",
                htmlSnippet: '<form><input name="otp" placeholder="Nhập mã OTP" /></form>',
                extractedText: "Xác nhận chuyển khoản gấp trong vòng 5 phút và nhập mã OTP",
                activeRemoteTools: ["AnyDesk.exe"],
              },
            })
          }
          className="rounded-md border border-rose-800 bg-rose-950/60 px-3 py-1.5 text-xs font-medium text-rose-200 hover:bg-rose-900/60"
        >
          Thử: Giả MoMo + OTP + AnyDesk
        </button>
        <button
          type="button"
          disabled={scanning}
          onClick={() =>
            runScan({
              channel: "FILE_DOWNLOAD",
              input: {
                type: "FILE",
                fileName: "HoaDon_Thue_2026.pdf.exe",
                extractedUrls: ["https://dichvucong-gia.xyz/tai-app"],
                extractedPdfText: "Cài đặt ứng dụng dịch vụ công .apk để hoàn thuế ngay",
                isDoubleExtension: true,
              },
            })
          }
          className="rounded-md border border-amber-800 bg-amber-950/60 px-3 py-1.5 text-xs font-medium text-amber-200 hover:bg-amber-900/60"
        >
          Thử: File giả đuôi kép .pdf.exe
        </button>
        <button
          type="button"
          disabled={scanning}
          onClick={() =>
            runScan({
              channel: "WEB_URL",
              input: {
                type: "URL",
                url: "https://vcbdigibank.vietcombank.com.vn/login",
                pageTitle: "VCB Digibank",
                extractedText: "Đăng nhập ngân hàng số Vietcombank chính thức",
              },
            })
          }
          className="rounded-md border border-emerald-800 bg-emerald-950/60 px-3 py-1.5 text-xs font-medium text-emerald-200 hover:bg-emerald-900/60"
        >
          Thử: Vietcombank chính thức (An toàn)
        </button>
      </div>

      <form
        onSubmit={(e) => {
          e.preventDefault();
          void runScan({
            channel: "WEB_URL",
            input: { type: "URL", url: urlInput.trim() },
          });
        }}
        className="flex gap-2"
      >
        <input
          type="url"
          required
          value={urlInput}
          onChange={(e) => setUrlInput(e.target.value)}
          placeholder="https://..."
          className="flex-1 rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 text-sm text-white focus:border-sky-500 focus:outline-none"
        />
        <button
          type="submit"
          disabled={scanning}
          className="rounded-lg bg-sky-600 px-4 py-2 text-sm font-semibold text-white hover:bg-sky-500 disabled:opacity-50"
        >
          {scanning ? "Đang quét..." : "Quét ngay"}
        </button>
      </form>

      {errorMsg && (
        <p role="alert" className="text-xs text-rose-300">
          {errorMsg}
        </p>
      )}

      {report && (
        <div className="rounded-xl border border-slate-700 bg-slate-950/80 p-4 space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span
              className={`rounded-md border px-2.5 py-1 text-xs font-bold ${RISK_STYLE[report.riskLevel].classes}`}
            >
              {RISK_STYLE[report.riskLevel].label} · {report.riskScore}/100
            </span>
            <span className="font-mono text-xs text-slate-400">
              {report.recommendedAction} · {report.totalLatencyMs}ms
            </span>
          </div>

          <h3 className="text-sm font-semibold text-white">{report.headlineVi}</h3>
          <p className="text-xs text-slate-300">{report.explanationVi}</p>

          {report.reasonsVi.length > 0 && (
            <ul className="list-disc space-y-1 pl-5 text-xs text-slate-300">
              {report.reasonsVi.map((reason, idx) => (
                <li key={idx}>{reason}</li>
              ))}
            </ul>
          )}

          {report.verifyQuestions.length > 0 && (
            <div className="rounded-lg border border-slate-800 bg-slate-900 p-3 space-y-2">
              <p className="text-xs font-semibold text-sky-300">Câu hỏi kiểm chứng nhanh:</p>
              {report.verifyQuestions.map((q, idx) => (
                <div key={idx} className="text-xs">
                  <p className="font-medium text-white">{q.questionVi}</p>
                  <p className="text-slate-400">{q.safeAnswerHintVi}</p>
                </div>
              ))}
            </div>
          )}

          <div className="flex flex-wrap items-center gap-2 pt-1">
            <button
              type="button"
              onClick={handleCopySummary}
              className="rounded-md border border-slate-700 bg-slate-800 px-3 py-1.5 text-xs text-slate-100 hover:bg-slate-700"
            >
              {copied ? "Đã copy bản tóm tắt!" : "Copy bản tóm tắt hỏi người thân"}
            </button>
            <button
              type="button"
              onClick={() => handleFeedback("TRUE_POSITIVE")}
              className="rounded-md border border-emerald-800 bg-emerald-950/60 px-3 py-1.5 text-xs text-emerald-200 hover:bg-emerald-900/60"
            >
              Cảnh báo đúng
            </button>
            <button
              type="button"
              onClick={() => handleFeedback("FALSE_POSITIVE")}
              className="rounded-md border border-slate-700 bg-slate-900 px-3 py-1.5 text-xs text-slate-300 hover:bg-slate-800"
            >
              Báo nhầm (An toàn)
            </button>
          </div>

          {feedbackStatus && (
            <p role="status" className="text-xs text-emerald-300">
              {feedbackStatus}
            </p>
          )}
        </div>
      )}
    </section>
  );
}
