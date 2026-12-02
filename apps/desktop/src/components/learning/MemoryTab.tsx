import { RotateCcw, Save } from "lucide-react";
import { useEffect, useState } from "react";
import {
  VergilApiError,
  type LearningMemoriesResponse,
  type LearningMemoryView,
  type MemoryKind,
  type VergilClient,
} from "@vergil/contracts";

interface Props {
  client: VergilClient;
  memories: LearningMemoriesResponse;
  onRefresh: () => Promise<void>;
  onRollbackRevision: (revisionId: string) => Promise<void>;
}

function MemoryEditorCard({
  title,
  subtitle,
  view,
  onSave,
  onRollbackRevision,
}: {
  title: string;
  subtitle: string;
  view: LearningMemoryView;
  onSave: (kind: MemoryKind, contentMd: string) => Promise<void>;
  onRollbackRevision: (revisionId: string) => Promise<void>;
}) {
  const [content, setContent] = useState(view.contentMd);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);

  useEffect(() => {
    setContent(view.contentMd);
  }, [view.contentMd, view.version]);

  const pct = Math.min(100, Math.round((content.length / view.charLimit) * 100));

  async function handleSave() {
    setSaving(true);
    setError(null);
    setStatus(null);
    try {
      await onSave(view.kind, content);
      setStatus("Đã lưu và cập nhật Frozen Snapshot.");
    } catch (err: unknown) {
      if (err instanceof VergilApiError) {
        setError(err.details[0]?.message ?? `${err.code}: ${err.message}`);
      } else {
        setError(err instanceof Error ? err.message : "Không thể cập nhật bộ nhớ.");
      }
    } finally {
      setSaving(false);
    }
  }

  return (
    <section className="space-y-3 rounded-lg border border-zinc-200 bg-white p-4 dark:border-zinc-700">
      <div className="flex flex-wrap items-start justify-between gap-2">
        <div>
          <h3 className="text-sm font-semibold text-zinc-900">{title}</h3>
          <p className="text-xs text-zinc-500">{subtitle}</p>
        </div>
        <span className="font-mono text-xs text-zinc-500 tabular-nums">
          v{view.version} · {content.length}/{view.charLimit} ký tự
        </span>
      </div>

      <div className="h-1.5 w-full overflow-hidden rounded-full bg-zinc-200 dark:bg-zinc-700">
        <div
          className={`h-full transition-all ${
            pct > 90 ? "bg-rose-500" : pct > 75 ? "bg-amber-500" : "bg-emerald-500"
          }`}
          style={{ width: `${pct}%` }}
        />
      </div>

      <textarea
        rows={8}
        maxLength={view.charLimit}
        value={content}
        onChange={(e) => setContent(e.target.value)}
        aria-label={title}
        className="w-full rounded-md border border-zinc-300 bg-white px-3 py-2 font-mono text-xs leading-relaxed text-zinc-900 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-100"
      />

      {error && (
        <p role="alert" className="rounded border border-rose-200 bg-rose-50 px-2.5 py-1.5 text-xs text-rose-800">
          {error}
        </p>
      )}
      {status && (
        <p role="status" className="rounded border border-emerald-200 bg-emerald-50 px-2.5 py-1.5 text-xs text-emerald-800">
          {status}
        </p>
      )}

      <div className="flex items-center justify-end">
        <button
          type="button"
          disabled={saving}
          onClick={() => void handleSave()}
          className="btn-accent inline-flex cursor-pointer items-center gap-1.5 rounded-md px-3 py-1.5 text-xs font-semibold disabled:opacity-50"
        >
          <Save className="h-3.5 w-3.5" aria-hidden="true" />
          <span>{saving ? "Đang lưu..." : "Lưu bộ nhớ"}</span>
        </button>
      </div>

      {view.revisions.length > 0 && (
        <div className="space-y-1.5 rounded-md border border-zinc-200 bg-zinc-50 p-2.5 text-xs dark:border-zinc-700">
          <p className="font-semibold text-zinc-700">Lịch sử thay đổi</p>
          {view.revisions.slice(0, 5).map((rev) => (
            <div key={rev.revisionId} className="flex items-center justify-between gap-2">
              <span className="truncate text-zinc-600">
                <span className="font-mono font-semibold">v{rev.version}</span> · {rev.summaryVi}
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
    </section>
  );
}

export function MemoryTab({ client, memories, onRefresh, onRollbackRevision }: Props) {
  async function handleSave(kind: MemoryKind, contentMd: string) {
    await client.updateLearningMemory(kind, { contentMd });
    await onRefresh();
  }

  return (
    <div className="grid gap-4 lg:grid-cols-2">
      <MemoryEditorCard
        title="Bộ nhớ Chống lừa đảo (MEMORY.md)"
        subtitle="Tri thức tổng quát tiêm dạng Frozen Snapshot vào hệ thống Multi-Agent."
        view={memories.globalMemory}
        onSave={handleSave}
        onRollbackRevision={onRollbackRevision}
      />
      <MemoryEditorCard
        title="Hồ sơ Ngữ cảnh Người dùng (USER.md)"
        subtitle="Thói quen & ngoại lệ an toàn cá nhân (chỉ áp dụng sau khi duyệt)."
        view={memories.userProfile}
        onSave={handleSave}
        onRollbackRevision={onRollbackRevision}
      />
    </div>
  );
}
