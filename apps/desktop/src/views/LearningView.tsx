import {
  AlertCircle,
  BookOpen,
  Brain,
  History,
  Layers,
  Loader2,
  RefreshCw,
  ShieldCheck,
  Sparkles,
} from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import {
  VergilApiError,
  type LearningApprovalMode,
  type LearningMemoriesResponse,
  type LearningOverviewResponse,
  type LearningProposalView,
  type LearningSkillSummary,
  type LearningTimelineEvent,
  type VergilClient,
} from "@vergil/contracts";
import { SelectDropdown, type DropdownOption } from "../components/SelectDropdown.js";
import { MemoryTab } from "../components/learning/MemoryTab.js";
import { ProposalsTab } from "../components/learning/ProposalsTab.js";
import { SkillsTab } from "../components/learning/SkillsTab.js";
import { TeachModal } from "../components/learning/TeachModal.js";
import { TimelineTab } from "../components/learning/TimelineTab.js";

interface Props {
  client: VergilClient;
  onPendingCountChange?: (count: number) => void;
}

type SubTab = "proposals" | "skills" | "memory" | "timeline";

const APPROVAL_OPTIONS: ReadonlyArray<DropdownOption<LearningApprovalMode>> = [
  { value: "STAGED_APPROVAL", label: "Chờ duyệt (An toàn)" },
  { value: "AUTO_APPLY_SAFE", label: "Tự áp dụng tác động thấp" },
  { value: "STRICT_APPROVAL", label: "Duyệt thủ công tuyệt đối" },
];

export function LearningView({ client, onPendingCountChange }: Props) {
  const [subTab, setSubTab] = useState<SubTab>("proposals");
  const [overview, setOverview] = useState<LearningOverviewResponse | null>(null);
  const [skills, setSkills] = useState<LearningSkillSummary[]>([]);
  const [memories, setMemories] = useState<LearningMemoriesResponse | null>(null);
  const [proposals, setProposals] = useState<LearningProposalView[]>([]);
  const [timeline, setTimeline] = useState<LearningTimelineEvent[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [banner, setBanner] = useState<string | null>(null);
  const [busyProposalId, setBusyProposalId] = useState<string | null>(null);
  const [reviewing, setReviewing] = useState(false);
  const [teachOpen, setTeachOpen] = useState(false);

  const loadAll = useCallback(
    async (signal?: AbortSignal) => {
      setLoading(true);
      setError(null);
      try {
        const [ov, sk, mem, props, tl] = await Promise.all([
          client.getLearningOverview(signal),
          client.listLearningSkills(signal),
          client.getLearningMemories(signal),
          client.listLearningProposals(undefined, signal),
          client.listLearningTimeline(60, signal),
        ]);
        if (signal?.aborted) return;
        setOverview(ov);
        setSkills(sk);
        setMemories(mem);
        setProposals(props);
        setTimeline(tl);
        onPendingCountChange?.(ov.pendingProposals);
      } catch (err: unknown) {
        if (signal?.aborted) return;
        if (err instanceof VergilApiError) {
          setError(`${err.code}: ${err.message}`);
        } else {
          setError(err instanceof Error ? err.message : "Không thể tải dữ liệu tự học.");
        }
      } finally {
        if (!signal?.aborted) setLoading(false);
      }
    },
    [client, onPendingCountChange],
  );

  useEffect(() => {
    const controller = new AbortController();
    void loadAll(controller.signal);
    return () => controller.abort();
  }, [loadAll]);

  async function handleApprovalModeChange(mode: LearningApprovalMode) {
    setError(null);
    try {
      await client.updateLearningSettings({ approvalMode: mode });
      await loadAll();
    } catch (err: unknown) {
      setError(err instanceof Error ? err.message : "Không thể cập nhật chế độ duyệt.");
    }
  }

  async function handleToggleEnabled() {
    if (!overview) return;
    setError(null);
    try {
      await client.updateLearningSettings({ enabled: !overview.settings.enabled });
      await loadAll();
    } catch (err: unknown) {
      setError(err instanceof Error ? err.message : "Không thể đổi trạng thái tự học.");
    }
  }

  async function handleApprove(proposalId: string) {
    setBusyProposalId(proposalId);
    setError(null);
    try {
      await client.approveLearningProposal(proposalId);
      setBanner("Đã duyệt và kích hoạt tri thức mới vào Frozen Snapshot.");
      await loadAll();
    } catch (err: unknown) {
      setError(err instanceof Error ? err.message : "Không thể duyệt đề xuất.");
    } finally {
      setBusyProposalId(null);
    }
  }

  async function handleReject(proposalId: string) {
    setBusyProposalId(proposalId);
    setError(null);
    try {
      await client.rejectLearningProposal(proposalId);
      setBanner("Đã từ chối đề xuất.");
      await loadAll();
    } catch (err: unknown) {
      setError(err instanceof Error ? err.message : "Không thể từ chối đề xuất.");
    } finally {
      setBusyProposalId(null);
    }
  }

  async function handleRollback(revisionId: string) {
    setError(null);
    try {
      const res = await client.rollbackLearningRevision(revisionId);
      setBanner(res.messageVi);
      await loadAll();
    } catch (err: unknown) {
      setError(err instanceof Error ? err.message : "Không thể khôi phục phiên bản.");
    }
  }

  async function handleTriggerReview() {
    setReviewing(true);
    setError(null);
    setBanner(null);
    try {
      const res = await client.triggerLearningReview();
      setBanner(res.messageVi);
      await loadAll();
    } catch (err: unknown) {
      if (err instanceof VergilApiError) {
        setError(`${err.code}: ${err.message}`);
      } else {
        setError(err instanceof Error ? err.message : "Không thể rà soát lúc này.");
      }
    } finally {
      setReviewing(false);
    }
  }

  return (
    <div className="space-y-4">
      {overview && (
        <section className="space-y-3 rounded-lg border border-zinc-200 bg-white p-4 dark:border-zinc-700">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="flex items-center gap-2.5">
              <div className="flex h-9 w-9 items-center justify-center rounded-lg bg-amber-50 text-amber-700 dark:bg-amber-950/50 dark:text-amber-300">
                <Brain className="h-5 w-5" aria-hidden="true" />
              </div>
              <div>
                <p className="text-sm font-semibold text-zinc-900">
                  Vòng lặp Tự học
                </p>
                <p className="font-mono text-[11px] text-zinc-500">
                  {overview.storageMode === "HYBRID_POSTGRES_AND_FILES"
                    ? "Hybrid PostgreSQL + Markdown"
                    : "Local Markdown + BM25"}{" "}
                  · {overview.learningDir}
                </p>
              </div>
            </div>

            <div className="flex flex-wrap items-center gap-2">
              <button
                type="button"
                role="switch"
                aria-checked={overview.settings.enabled}
                aria-label="Bật hoặc tắt tự học"
                onClick={() => void handleToggleEnabled()}
                className="win-toggle relative inline-flex h-5 w-9 cursor-pointer items-center rounded-full transition-colors"
              >
                <span
                  className={`inline-block h-3.5 w-3.5 transform rounded-full bg-white transition-transform ${
                    overview.settings.enabled ? "translate-x-4.5" : "translate-x-1"
                  }`}
                />
              </button>

              <SelectDropdown
                value={overview.settings.approvalMode}
                options={APPROVAL_OPTIONS}
                onChange={(m) => void handleApprovalModeChange(m)}
                ariaLabel="Chế độ phê duyệt tự học"
              />

              <button
                type="button"
                disabled={reviewing}
                onClick={() => void handleTriggerReview()}
                className="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-zinc-300 bg-white px-2.5 py-1.5 text-xs font-medium text-zinc-700 transition-colors hover:bg-zinc-50 disabled:opacity-50 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-200"
              >
                {reviewing ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden="true" />
                ) : (
                  <RefreshCw className="h-3.5 w-3.5" aria-hidden="true" />
                )}
                <span>Rà soát &amp; Học ngay</span>
              </button>

              <button
                type="button"
                onClick={() => setTeachOpen(true)}
                className="btn-accent inline-flex cursor-pointer items-center gap-1.5 rounded-md px-3 py-1.5 text-xs font-semibold"
              >
                <Sparkles className="h-3.5 w-3.5" aria-hidden="true" />
                <span>Dạy Vergil</span>
              </button>
            </div>
          </div>

          <div className="grid grid-cols-2 gap-2.5 sm:grid-cols-4">
            <div className="rounded-md border border-zinc-200 bg-zinc-50/70 px-3 py-2 dark:border-zinc-700">
              <p className="text-[11px] text-zinc-500">Kỹ năng đang bật</p>
              <p className="font-mono text-base font-semibold text-zinc-900 tabular-nums">
                {overview.activeSkills}/{overview.totalSkills}
              </p>
            </div>
            <div className="rounded-md border border-zinc-200 bg-zinc-50/70 px-3 py-2 dark:border-zinc-700">
              <p className="text-[11px] text-zinc-500">Đề xuất chờ duyệt</p>
              <p className="font-mono text-base font-semibold text-amber-700 tabular-nums dark:text-amber-300">
                {overview.pendingProposals}
              </p>
            </div>
            <div className="rounded-md border border-zinc-200 bg-zinc-50/70 px-3 py-2 dark:border-zinc-700">
              <p className="text-[11px] text-zinc-500">Lượt khớp kỹ năng</p>
              <p className="font-mono text-base font-semibold text-zinc-900 tabular-nums">
                {overview.totalSkillHits}
              </p>
            </div>
            <div className="rounded-md border border-zinc-200 bg-zinc-50/70 px-3 py-2 dark:border-zinc-700">
              <p className="text-[11px] text-zinc-500">Tiền lệ đã ghi</p>
              <p className="font-mono text-base font-semibold text-zinc-900 tabular-nums">
                {overview.totalEpisodes}
              </p>
            </div>
          </div>
        </section>
      )}

      {banner && (
        <div
          role="status"
          className="flex items-center gap-2 rounded-md border border-emerald-200 bg-emerald-50 px-3 py-2 text-xs text-emerald-900 dark:border-emerald-900/60 dark:bg-emerald-950/35 dark:text-emerald-200"
        >
          <ShieldCheck className="h-4 w-4 shrink-0" aria-hidden="true" />
          <span>{banner}</span>
        </div>
      )}

      {error && (
        <div
          role="alert"
          className="flex items-start gap-2 rounded-md border border-rose-200 bg-rose-50 px-3 py-2 text-xs text-rose-900 dark:border-rose-900/60 dark:bg-rose-950/40 dark:text-rose-200"
        >
          <AlertCircle className="mt-0.5 h-4 w-4 shrink-0" aria-hidden="true" />
          <span>{error}</span>
        </div>
      )}

      <div className="flex flex-wrap items-center gap-1.5 border-b border-zinc-200 pb-2 dark:border-zinc-700">
        {[
          { id: "proposals" as const, label: `Đề xuất (${proposals.length})`, Icon: ShieldCheck },
          { id: "skills" as const, label: `Kỹ năng (${skills.length})`, Icon: Layers },
          { id: "memory" as const, label: "Bộ nhớ (MEMORY / USER)", Icon: BookOpen },
          { id: "timeline" as const, label: "Hành trình & Tiền lệ", Icon: History },
        ].map(({ id, label, Icon }) => (
          <button
            key={id}
            type="button"
            onClick={() => setSubTab(id)}
            className={`inline-flex cursor-pointer items-center gap-1.5 rounded-md px-3 py-1.5 text-xs font-medium transition-colors ${
              subTab === id
                ? "btn-accent"
                : "border border-zinc-200 bg-white text-zinc-600 hover:bg-zinc-50 dark:border-zinc-700 dark:text-zinc-300"
            }`}
          >
            <Icon className="h-3.5 w-3.5" aria-hidden="true" />
            <span>{label}</span>
          </button>
        ))}
      </div>

      {loading && !overview ? (
        <div className="space-y-2 rounded-lg border border-zinc-200 p-4">
          <div className="h-12 animate-pulse rounded bg-zinc-100" />
          <div className="h-24 animate-pulse rounded bg-zinc-100" />
        </div>
      ) : (
        <>
          {subTab === "proposals" && (
            <ProposalsTab
              proposals={proposals}
              busyId={busyProposalId}
              onApprove={handleApprove}
              onReject={handleReject}
            />
          )}
          {subTab === "skills" && (
            <SkillsTab
              client={client}
              skills={skills}
              onRefresh={loadAll}
              onRollbackRevision={handleRollback}
            />
          )}
          {subTab === "memory" && memories && (
            <MemoryTab
              client={client}
              memories={memories}
              onRefresh={loadAll}
              onRollbackRevision={handleRollback}
            />
          )}
          {subTab === "timeline" && <TimelineTab client={client} timeline={timeline} />}
        </>
      )}

      {teachOpen && (
        <TeachModal
          client={client}
          onClose={() => setTeachOpen(false)}
          onTaught={(res) => {
            setTeachOpen(false);
            setBanner(res.summaryVi);
            setSubTab("proposals");
            void loadAll();
          }}
        />
      )}
    </div>
  );
}
