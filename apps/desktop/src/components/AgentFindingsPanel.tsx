import { ChevronDown, Sparkles } from "lucide-react";
import type { AgentKind, ScanReport } from "@vergil/contracts";

export const AGENT_LABELS: Record<AgentKind, string> = {
  DOMAIN: "Kiểm tra tên miền & thương hiệu",
  CONTENT_CHAT: "Đánh giá nội dung",
  FORM_VISUAL: "Biểu mẫu & hình ảnh",
  EXPLAINER: "Tổng hợp & kết luận",
};

export const SIGNAL_LABELS: Record<string, string> = {
  ONLINE_GAMBLING_BETTING: "Cờ bạc trực tuyến",
  GAMBLING_POPUP_ADS: "Popup / quảng cáo cờ bạc",
  GAMBLING_POPUP_OVERLAY: "Popup cờ bạc che màn hình",
  PIRATED_CRACKED_SOFTWARE: "Phần mềm / game crack (nguy cơ mã độc)",
  FAKE_DOCUMENT_ILLEGAL_SERVICE: "Làm bằng / giấy tờ giả",
  ILLEGAL_ACTIVITY_GUIDE: "Nội dung trái pháp luật",
  ILLEGAL_SERVICE_ORDER_FORM: "Form dịch vụ trái pháp luật",
  INVESTMENT_SCAM_PONZI: "Đầu tư / tài chính lừa đảo",
  OTP_CARD_HARVEST: "Thu thập OTP / thẻ",
  URGENCY_COERCION: "Thúc ép / đe dọa",
  IMPERSONATION_AUTHORITY: "Giả danh cơ quan / thương hiệu",
  MALICIOUS_APP_INSTALL: "Dụ cài ứng dụng lạ",
  OTP_FORM_FIELD: "Biểu mẫu đòi OTP / mật khẩu",
  IMPERSONATED_BRAND_UI: "Giao diện giả mạo thương hiệu",
  FAKE_TRANSFER_BILL: "Biên lai chuyển khoản giả",
  THREAT_BLACKLIST_MATCH: "Trong danh sách chặn Vergil",
  TLS_CERTIFICATE_INVALID: "Chứng chỉ SSL/TLS không hợp lệ",
  NEWLY_REGISTERED_DOMAIN: "Tên miền mới đăng ký",
  CLOAKING_CONTENT_MISMATCH: "Nghi vấn che giấu nội dung",
  CLOAKING_DUAL_UA_EVASION: "Trả nội dung khác nhau cho Bot và Trình duyệt",
  CLOAKING_HIDDEN_SENSITIVE_FORM: "Ẩn biểu mẫu nhạy cảm khỏi máy chủ kiểm tra",
  CLOAKING_CROSS_DOMAIN_REDIRECT: "Chuyển hướng sang tên miền lạ",
  REMOTE_ACCESS_BANK_COMBO: "Điều khiển từ xa + trang tài chính",
  DOUBLE_EXTENSION_EXECUTABLE: "Tệp giả mạo phần mở rộng",
};

const HIDDEN_SIGNALS = new Set([
  "MULTI_AGENT_SYNTHESIS",
  "EXPLAINER_SKIPPED_LOW_RISK",
]);

export function getAlertEvidenceReasons(report: ScanReport): string[] {
  if (report.reasonsVi.length > 0) {
    return report.reasonsVi;
  }

  const collected: string[] = [];
  for (const finding of report.agentFindings) {
    if (finding.agent === "EXPLAINER" || finding.confidence <= 0) continue;
    const summary = finding.summaryVi.trim();
    if (summary.length > 0 && !collected.includes(summary)) {
      collected.push(summary);
      if (collected.length >= 4) break;
    }
  }
  if (collected.length === 0) {
    for (const finding of report.agentFindings) {
      if (finding.agent === "EXPLAINER") continue;
      const summary = finding.summaryVi.trim();
      if (summary.length > 0 && !collected.includes(summary)) {
        collected.push(summary);
        if (collected.length >= 4) break;
      }
    }
  }
  return collected;
}

interface AgentFindingsPanelProps {
  report: ScanReport;
  defaultOpen?: boolean;
  compact?: boolean;
}

export function AgentFindingsPanel({
  report,
  defaultOpen = false,
  compact = false,
}: AgentFindingsPanelProps) {
  if (report.agentFindings.length === 0) {
    return null;
  }

  return (
    <details
      open={defaultOpen}
      className={`group min-w-0 overflow-hidden rounded-md border border-zinc-200 bg-zinc-50/50 text-xs dark:border-zinc-700/80 dark:bg-zinc-900/40 ${
        compact ? "px-2.5 py-1.5" : "px-3.5 py-2.5"
      }`}
    >
      <summary className="flex cursor-pointer list-none items-center justify-between gap-2 font-medium text-zinc-700 select-none dark:text-zinc-200 [&::-webkit-details-marker]:hidden">
        <span>Chi tiết suy luận từng Agent ({report.agentFindings.length})</span>
        <ChevronDown
          className="h-3.5 w-3.5 shrink-0 text-zinc-400 transition-transform duration-150 group-open:rotate-180"
          aria-hidden="true"
        />
      </summary>
      <div className="mt-2 divide-y divide-zinc-200/70 dark:divide-zinc-700/60">
        {report.appliedSkills && report.appliedSkills.length > 0 && (
          <div className="flex flex-wrap items-center gap-1.5 pb-2">
            <span className="inline-flex items-center gap-1 text-[11px] font-medium text-amber-800 dark:text-amber-300">
              <Sparkles className="h-3 w-3" aria-hidden="true" />
              <span>Kỹ năng tự học đã áp dụng:</span>
            </span>
            {report.appliedSkills.map((sk) => (
              <span
                key={sk.skillId}
                className="inline-flex items-center rounded border border-amber-200 bg-amber-50 px-1.5 py-0.5 text-[10px] font-medium text-amber-900 dark:border-amber-800/60 dark:bg-amber-950/40 dark:text-amber-200"
              >
                {sk.name} (v{sk.version})
              </span>
            ))}
          </div>
        )}
        {report.agentFindings.map((f, idx) => {
          const agentTitle =
            f.agent === "CONTENT_CHAT" && report.channel === "WEB_URL"
              ? "Đánh giá nội dung trang web"
              : AGENT_LABELS[f.agent];
          const visibleSignals = f.signals.filter(
            (sig) => !HIDDEN_SIGNALS.has(sig),
          );
          const scoreTone =
            f.score >= 70
              ? "border-rose-200 bg-rose-50 text-rose-800 dark:border-rose-800/70 dark:bg-rose-950/50 dark:text-rose-200"
              : f.score >= 40
                ? "border-amber-200 bg-amber-50 text-amber-800 dark:border-amber-800/70 dark:bg-amber-950/50 dark:text-amber-200"
                : "border-zinc-200 bg-white text-zinc-600 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-300";
          return (
            <div
              key={`${f.agent}-${idx}`}
              className="flex items-start justify-between gap-3 py-2 first:pt-0 last:pb-0"
            >
              <div className="min-w-0 flex-1 space-y-1">
                <p className="font-medium text-zinc-900 dark:text-zinc-100">
                  {agentTitle}
                </p>
                <p className="break-words leading-relaxed text-zinc-600 [overflow-wrap:anywhere] dark:text-zinc-300">
                  {f.summaryVi}
                </p>
                {visibleSignals.length > 0 && (
                  <div className="flex flex-wrap gap-1 pt-0.5">
                    {visibleSignals.map((sig) => (
                      <span
                        key={sig}
                        className="inline-flex items-center rounded border border-zinc-200 bg-white px-1.5 py-0.5 text-[10px] font-medium text-zinc-700 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-200"
                      >
                        {SIGNAL_LABELS[sig] ?? sig}
                      </span>
                    ))}
                  </div>
                )}
              </div>
              <span
                className={`shrink-0 rounded border px-1.5 py-0.5 font-mono text-[11px] font-medium whitespace-nowrap tabular-nums ${scoreTone}`}
              >
                {f.score}/100 · {f.latencyMs}ms
              </span>
            </div>
          );
        })}
      </div>
    </details>
  );
}
