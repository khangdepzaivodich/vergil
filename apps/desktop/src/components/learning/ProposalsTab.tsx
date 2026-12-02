import { Check, ShieldAlert, X } from "lucide-react";
import { useState } from "react";
import type {
  LearningProposalView,
  LearningTriggerSource,
  ProposalKind,
  ProposalStatus,
} from "@vergil/contracts";

interface Props {
  proposals: LearningProposalView[];
  busyId: string | null;
  onApprove: (proposalId: string) => Promise<void>;
  onReject: (proposalId: string) => Promise<void>;
}

const TRIGGER_LABELS: Record<LearningTriggerSource, string> = {
  FEEDBACK: "Từ phản hồi",
  PERIODIC_REVIEW: "Rà soát định kỳ",
  MANUAL_TEACH: "Dạy thủ công",
};

function formatTargetLabel(kind: ProposalKind, targetKey: string): string {
  if (targetKey === "GLOBAL_MEMORY") return "Bộ nhớ chung";
  if (targetKey === "USER_PROFILE") return "Hồ sơ cá nhân";
  if (kind === "UPSERT_MEMORY" || kind === "PRUNE_MEMORY") {
    return `Bộ nhớ: ${targetKey}`;
  }
  return `Kỹ năng: ${targetKey}`;
}

const STATUS_BADGE: Record<ProposalStatus, { label: string; cls: string }> = {
  PENDING_REVIEW: {
    label: "Chờ duyệt",
    cls: "border-amber-200 bg-amber-50 text-amber-800 dark:border-amber-800/60 dark:bg-amber-950/40 dark:text-amber-300",
  },
  AUTO_APPLIED: {
    label: "Tự áp dụng",
    cls: "border-emerald-200 bg-emerald-50 text-emerald-800 dark:border-emerald-800/60 dark:bg-emerald-950/40 dark:text-emerald-300",
  },
  APPROVED: {
    label: "Đã duyệt",
    cls: "border-emerald-200 bg-emerald-50 text-emerald-800 dark:border-emerald-800/60 dark:bg-emerald-950/40 dark:text-emerald-300",
  },
  REJECTED: {
    label: "Đã từ chối",
    cls: "border-zinc-200 bg-zinc-100 text-zinc-600 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-300",
  },
  BLOCKED_SECURITY: {
    label: "Bị chặn bảo mật",
    cls: "border-rose-300 bg-rose-50 text-rose-800 dark:border-rose-800/70 dark:bg-rose-950/50 dark:text-rose-200",
  },
  ROLLED_BACK: {
    label: "Đã khôi phục",
    cls: "border-zinc-200 bg-zinc-100 text-zinc-600 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-300",
  },
};

export function ProposalsTab({ proposals, busyId, onApprove, onReject }: Props) {
  const [filter, setFilter] = useState<"PENDING" | "ALL">("PENDING");

  const visible =
    filter === "PENDING"
      ? proposals.filter(
          (p) => p.status === "PENDING_REVIEW" || p.status === "BLOCKED_SECURITY",
        )
      : proposals;

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-1.5">
          <button
            type="button"
            onClick={() => setFilter("PENDING")}
            className={`cursor-pointer rounded-md px-2.5 py-1 text-xs font-medium transition-colors ${
              filter === "PENDING"
                ? "btn-accent"
                : "border border-zinc-200 bg-white text-zinc-600 hover:bg-zinc-50 dark:border-zinc-700 dark:text-zinc-300"
            }`}
          >
            Cần chú ý (
            {
              proposals.filter(
                (p) =>
                  p.status === "PENDING_REVIEW" || p.status === "BLOCKED_SECURITY",
              ).length
            }
            )
          </button>
          <button
            type="button"
            onClick={() => setFilter("ALL")}
            className={`cursor-pointer rounded-md px-2.5 py-1 text-xs font-medium transition-colors ${
              filter === "ALL"
                ? "btn-accent"
                : "border border-zinc-200 bg-white text-zinc-600 hover:bg-zinc-50 dark:border-zinc-700 dark:text-zinc-300"
            }`}
          >
            Tất cả ({proposals.length})
          </button>
        </div>
      </div>

      {visible.length === 0 ? (
        <div className="rounded-lg border border-dashed border-zinc-300 py-12 text-center text-xs text-zinc-500 dark:border-zinc-700">
          Chưa có đề xuất tự học nào trong mục này. Hãy gửi phản hồi hoặc nhấn &ldquo;Dạy Vergil&rdquo;.
        </div>
      ) : (
        <div className="space-y-3">
          {visible.map((p) => {
            const st = STATUS_BADGE[p.status];
            const isBusy = busyId === p.proposalId;
            return (
              <article
                key={p.proposalId}
                className="rounded-lg border border-zinc-200 bg-white p-4 dark:border-zinc-700"
              >
                <div className="flex flex-wrap items-start justify-between gap-3">
                  <div className="space-y-1">
                    <div className="flex flex-wrap items-center gap-1.5 text-[11px]">
                      <span
                        className={`inline-flex items-center gap-1 rounded border px-2 py-0.5 font-medium ${st.cls}`}
                      >
                        {p.status === "BLOCKED_SECURITY" && (
                          <ShieldAlert className="h-3 w-3" aria-hidden="true" />
                        )}
                        <span>{st.label}</span>
                      </span>
                      {p.impactLevel === "HIGH" && p.securityReport.passed && (
                        <span
                          title="Thay đổi ảnh hưởng rộng, cần xem kỹ trước khi duyệt"
                          className="rounded border border-amber-200 bg-amber-50 px-2 py-0.5 font-medium text-amber-800 dark:border-amber-800/60 dark:bg-amber-950/30 dark:text-amber-300"
                        >
                          Ảnh hưởng cao
                        </span>
                      )}
                      {!p.securityReport.passed && p.status !== "BLOCKED_SECURITY" && (
                        <span className="inline-flex items-center gap-1 rounded border border-rose-300 bg-rose-50 px-2 py-0.5 font-semibold text-rose-800 dark:border-rose-800/70 dark:bg-rose-950/40 dark:text-rose-200">
                          <ShieldAlert className="h-3 w-3" aria-hidden="true" />
                          <span>Bị chặn bảo mật</span>
                        </span>
                      )}
                    </div>
                    <h3 className="text-sm font-semibold text-zinc-900">{p.titleVi}</h3>
                    <p className="text-xs text-zinc-600">{p.rationaleVi}</p>
                    <p className="text-[11px] text-zinc-500">
                      {formatTargetLabel(p.kind, p.targetKey)}
                      {p.scope === "PERSONAL" ? " (Cá nhân)" : ""} ·{" "}
                      {TRIGGER_LABELS[p.triggerSource]} ·{" "}
                      <span className="tabular-nums">
                        {new Date(p.createdAt).toLocaleString("vi-VN")}
                      </span>
                    </p>
                  </div>

                  {p.status === "PENDING_REVIEW" && p.securityReport.passed && (
                    <div className="flex shrink-0 items-center gap-2">
                      <button
                        type="button"
                        disabled={isBusy}
                        onClick={() => void onReject(p.proposalId)}
                        className="inline-flex cursor-pointer items-center gap-1 rounded-md border border-zinc-300 bg-white px-2.5 py-1.5 text-xs font-medium text-zinc-700 transition-colors hover:bg-zinc-50 disabled:cursor-not-allowed disabled:opacity-50 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-200"
                      >
                        <X className="h-3.5 w-3.5" aria-hidden="true" />
                        <span>Từ chối</span>
                      </button>
                      <button
                        type="button"
                        disabled={isBusy}
                        onClick={() => void onApprove(p.proposalId)}
                        className="btn-accent inline-flex cursor-pointer items-center gap-1 rounded-md px-3 py-1.5 text-xs font-semibold transition-opacity disabled:cursor-not-allowed disabled:opacity-50"
                      >
                        <Check className="h-3.5 w-3.5" aria-hidden="true" />
                        <span>{isBusy ? "Đang áp dụng..." : "Duyệt & Áp dụng"}</span>
                      </button>
                    </div>
                  )}
                </div>

                {!p.securityReport.passed && p.securityReport.findings.length > 0 && (
                  <div className="mt-3 rounded-md border border-rose-200 bg-rose-50/80 p-2.5 text-xs text-rose-900 dark:border-rose-900/60 dark:bg-rose-950/35 dark:text-rose-200">
                    <p className="font-semibold">Phát hiện rủi ro bảo mật (đã chặn tự động):</p>
                    <ul className="mt-1 list-disc space-y-0.5 pl-4">
                      {p.securityReport.findings.map((f, idx) => (
                        <li key={idx}>
                          <span className="font-mono font-semibold">[{f.code}]</span> {f.messageVi}
                        </li>
                      ))}
                    </ul>
                  </div>
                )}

                {p.diffPreview && (
                  <pre className="mt-3 max-h-52 overflow-x-auto overflow-y-auto rounded-md border border-zinc-200 bg-zinc-50 p-2.5 font-mono text-[11px] leading-relaxed text-zinc-800 dark:border-zinc-700 dark:bg-zinc-950/60 dark:text-zinc-200">
                    {p.diffPreview.split("\n").map((line, i) => {
                      const cls = line.startsWith("+") && !line.startsWith("+++")
                        ? "text-emerald-700 dark:text-emerald-300"
                        : line.startsWith("-") && !line.startsWith("---")
                          ? "text-rose-700 dark:text-rose-300"
                          : "text-zinc-600 dark:text-zinc-400";
                      return (
                        <div key={i} className={cls}>
                          {line || " "}
                        </div>
                      );
                    })}
                  </pre>
                )}
              </article>
            );
          })}
        </div>
      )}
    </div>
  );
}
