import { RotateCcw, Save, Trash2 } from "lucide-react";
import { useState } from "react";
import {
  VergilApiError,
  type LearningSkillDetail,
  type LearningSkillSummary,
  type SkillOrigin,
  type SkillStatus,
  type VergilClient,
} from "@vergil/contracts";

interface Props {
  client: VergilClient;
  skills: LearningSkillSummary[];
  onRefresh: () => Promise<void>;
  onRollbackRevision: (revisionId: string) => Promise<void>;
}

const ORIGIN_LABEL: Record<SkillOrigin, string> = {
  SEED: "Hạt giống",
  LEARNED_FEEDBACK: "Từ phản hồi",
  LEARNED_REVIEW: "Rà soát AI",
  MANUAL_TEACH: "Người dùng dạy",
};

export function SkillsTab({ client, skills, onRefresh, onRollbackRevision }: Props) {
  const [selectedSlug, setSelectedSlug] = useState<string | null>(null);
  const [detail, setDetail] = useState<LearningSkillDetail | null>(null);
  const [editBody, setEditBody] = useState("");
  const [editKeywords, setEditKeywords] = useState("");
  const [loadingDetail, setLoadingDetail] = useState(false);
  const [saving, setSaving] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  async function selectSkill(slug: string) {
    if (selectedSlug === slug && detail) {
      setSelectedSlug(null);
      setDetail(null);
      return;
    }
    setSelectedSlug(slug);
    setLoadingDetail(true);
    setError(null);
    setMessage(null);
    try {
      const d = await client.getLearningSkill(slug);
      setDetail(d);
      setEditBody(d.bodyMd);
      setEditKeywords(d.summary.triggerKeywords.join(", "));
    } catch (err: unknown) {
      setError(err instanceof Error ? err.message : "Không thể tải chi tiết kỹ năng.");
    } finally {
      setLoadingDetail(false);
    }
  }

  async function toggleStatus(skill: LearningSkillSummary) {
    const nextStatus: SkillStatus = skill.status === "ACTIVE" ? "DISABLED" : "ACTIVE";
    setError(null);
    try {
      const updated = await client.updateLearningSkill(skill.skillId, { status: nextStatus });
      if (detail?.summary.skillId === skill.skillId) {
        setDetail(updated);
      }
      await onRefresh();
    } catch (err: unknown) {
      setError(err instanceof Error ? err.message : "Không thể đổi trạng thái kỹ năng.");
    }
  }

  async function saveDetail() {
    if (!detail || saving) return;
    setSaving(true);
    setError(null);
    setMessage(null);
    try {
      const keywords = editKeywords
        .split(",")
        .map((k) => k.trim())
        .filter((k) => k.length > 0);
      const updated = await client.updateLearningSkill(detail.summary.skillId, {
        bodyMd: editBody,
        triggerKeywords: keywords,
      });
      setDetail(updated);
      setMessage(`Đã lưu phiên bản v${updated.summary.version}.`);
      await onRefresh();
    } catch (err: unknown) {
      if (err instanceof VergilApiError) {
        setError(err.details[0]?.message ?? `${err.code}: ${err.message}`);
      } else {
        setError(err instanceof Error ? err.message : "Không thể lưu kỹ năng.");
      }
    } finally {
      setSaving(false);
    }
  }

  async function handleDelete(slug: string) {
    setError(null);
    try {
      await client.deleteLearningSkill(slug);
      if (selectedSlug === slug) {
        setSelectedSlug(null);
        setDetail(null);
      }
      await onRefresh();
    } catch (err: unknown) {
      setError(err instanceof Error ? err.message : "Không thể xóa kỹ năng.");
    }
  }

  return (
    <div className="space-y-3">
      {error && (
        <p role="alert" className="rounded-md border border-rose-200 bg-rose-50 px-3 py-2 text-xs text-rose-800">
          {error}
        </p>
      )}
      {message && (
        <p role="status" className="rounded-md border border-emerald-200 bg-emerald-50 px-3 py-2 text-xs text-emerald-800">
          {message}
        </p>
      )}

      <div className="divide-y divide-zinc-200 rounded-lg border border-zinc-200 bg-white dark:divide-zinc-700 dark:border-zinc-700">
        {skills.map((s) => {
          const isOpen = selectedSlug === s.skillId;
          return (
            <div key={s.skillId} className="p-3.5">
              <div className="flex flex-wrap items-start justify-between gap-3">
                <button
                  type="button"
                  onClick={() => void selectSkill(s.skillId)}
                  className="min-w-0 flex-1 cursor-pointer text-left"
                >
                  <div className="flex flex-wrap items-center gap-2 text-[11px]">
                    <span
                      className={`rounded border px-1.5 py-0.5 font-medium ${
                        s.status === "ACTIVE"
                          ? "border-emerald-200 bg-emerald-50 text-emerald-700 dark:border-emerald-800/60 dark:bg-emerald-950/40 dark:text-emerald-300"
                          : "border-zinc-200 bg-zinc-100 text-zinc-600 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-300"
                      }`}
                    >
                      {s.status === "ACTIVE" ? "Đang bật" : s.status === "DISABLED" ? "Đang tắt" : "Ngưng dùng"}
                    </span>
                    <span className="text-zinc-500">
                      {ORIGIN_LABEL[s.origin]} · v{s.version} · {s.hitCount} lượt khớp
                    </span>
                  </div>
                  <p className="mt-1 text-sm font-semibold text-zinc-900">{s.name}</p>
                  <p className="text-xs text-zinc-600">{s.description}</p>
                  <p className="mt-1 font-mono text-[11px] text-zinc-500">{s.skillId}</p>
                </button>

                <div className="flex shrink-0 items-center gap-2">
                  <button
                    type="button"
                    role="switch"
                    aria-checked={s.status === "ACTIVE"}
                    aria-label={`Bật hoặc tắt kỹ năng ${s.name}`}
                    onClick={() => void toggleStatus(s)}
                    className="win-toggle relative inline-flex h-5 w-9 shrink-0 cursor-pointer items-center rounded-full transition-colors"
                  >
                    <span
                      className={`inline-block h-3.5 w-3.5 transform rounded-full bg-white transition-transform ${
                        s.status === "ACTIVE" ? "translate-x-4.5" : "translate-x-1"
                      }`}
                    />
                  </button>
                  {s.origin !== "SEED" && (
                    <button
                      type="button"
                      onClick={() => void handleDelete(s.skillId)}
                      aria-label={`Xóa kỹ năng ${s.name}`}
                      className="cursor-pointer rounded-md border border-zinc-200 p-1.5 text-zinc-500 transition-colors hover:border-rose-200 hover:bg-rose-50 hover:text-rose-700 dark:border-zinc-700"
                    >
                      <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
                    </button>
                  )}
                </div>
              </div>

              {isOpen && (
                <div className="mt-3 space-y-3 border-t border-zinc-200 pt-3 dark:border-zinc-700">
                  {loadingDetail || !detail ? (
                    <p className="text-xs text-zinc-500">Đang tải nội dung SKILL.md...</p>
                  ) : (
                    <>
                      <div>
                        <label
                          htmlFor={`kw-${s.skillId}`}
                          className="mb-1 block text-xs font-medium text-zinc-700"
                        >
                          Từ khóa kích hoạt (cách nhau bởi dấu phẩy)
                        </label>
                        <input
                          id={`kw-${s.skillId}`}
                          type="text"
                          value={editKeywords}
                          onChange={(e) => setEditKeywords(e.target.value)}
                          className="w-full rounded-md border border-zinc-300 bg-white px-2.5 py-1.5 font-mono text-xs text-zinc-900 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-100"
                        />
                      </div>
                      <div>
                        <label
                          htmlFor={`body-${s.skillId}`}
                          className="mb-1 block text-xs font-medium text-zinc-700"
                        >
                          Hướng dẫn SKILL.md ({editBody.length}/3000 ký tự)
                        </label>
                        <textarea
                          id={`body-${s.skillId}`}
                          rows={6}
                          value={editBody}
                          onChange={(e) => setEditBody(e.target.value)}
                          className="w-full rounded-md border border-zinc-300 bg-white px-2.5 py-2 font-mono text-xs text-zinc-900 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-100"
                        />
                      </div>
                      <div className="flex justify-end">
                        <button
                          type="button"
                          disabled={saving}
                          onClick={() => void saveDetail()}
                          className="btn-accent inline-flex cursor-pointer items-center gap-1.5 rounded-md px-3 py-1.5 text-xs font-semibold disabled:opacity-50"
                        >
                          <Save className="h-3.5 w-3.5" aria-hidden="true" />
                          <span>{saving ? "Đang lưu..." : "Lưu SKILL.md"}</span>
                        </button>
                      </div>

                      {detail.revisions.length > 0 && (
                        <div className="space-y-1.5 rounded-md border border-zinc-200 bg-zinc-50 p-2.5 text-xs dark:border-zinc-700">
                          <p className="font-semibold text-zinc-700">Lịch sử phiên bản</p>
                          {detail.revisions.map((rev) => (
                            <div
                              key={rev.revisionId}
                              className="flex items-center justify-between gap-2"
                            >
                              <span className="truncate text-zinc-600">
                                <span className="font-mono font-semibold">v{rev.version}</span> ·{" "}
                                {rev.summaryVi}
                              </span>
                              <button
                                type="button"
                                onClick={() => void onRollbackRevision(rev.revisionId)}
                                className="inline-flex shrink-0 cursor-pointer items-center gap-1 rounded border border-zinc-300 bg-white px-2 py-0.5 text-[11px] font-medium text-zinc-700 hover:bg-zinc-100 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-200"
                              >
                                <RotateCcw className="h-3 w-3" aria-hidden="true" />
                                <span>Khôi phục</span>
                              </button>
                            </div>
                          ))}
                        </div>
                      )}
                    </>
                  )}
                </div>
              )}
            </div>
          );
        })}
      </div>
    </div>
  );
}
