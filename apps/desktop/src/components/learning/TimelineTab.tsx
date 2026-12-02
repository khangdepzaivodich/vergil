import { Search } from "lucide-react";
import { useState, type FormEvent } from "react";
import type {
  EpisodeSearchHit,
  FeedbackVerdict,
  LearningTimelineEvent,
  ScanChannel,
  VergilClient,
} from "@vergil/contracts";
import { RiskBadge } from "../RiskBadge.js";

interface Props {
  client: VergilClient;
  timeline: LearningTimelineEvent[];
}

const EVENT_TYPE_LABELS: Record<string, string> = {
  SEED_INITIALIZED: "Khởi tạo",
  PROPOSAL_CREATED: "Đề xuất mới",
  PROPOSAL_APPROVED: "Đã duyệt",
  PROPOSAL_AUTO_APPLIED: "Tự áp dụng",
  PROPOSAL_REJECTED: "Từ chối",
  PROPOSAL_BLOCKED: "Chặn bảo mật",
  REVISION_ROLLED_BACK: "Khôi phục",
  SKILL_UPDATED: "Sửa kỹ năng",
  SKILL_DELETED: "Xóa kỹ năng",
  MEMORY_UPDATED: "Sửa bộ nhớ",
  SETTINGS_UPDATED: "Cấu hình",
};

const CHANNEL_LABELS: Record<ScanChannel, string> = {
  WEB_URL: "Web",
  CHAT_TEXT: "Tin nhắn",
  CHAT_IMAGE: "Ảnh chat",
  FILE_DOWNLOAD: "Tệp tải về",
  REMOTE_ACCESS: "Điều khiển từ xa",
};

const VERDICT_LABELS: Record<FeedbackVerdict, string> = {
  TRUE_POSITIVE: "Cảnh báo đúng",
  FALSE_POSITIVE: "Báo nhầm",
};

export function TimelineTab({ client, timeline }: Props) {
  const [query, setQuery] = useState("");
  const [hits, setHits] = useState<EpisodeSearchHit[] | null>(null);
  const [searching, setSearching] = useState(false);

  async function handleSearch(event: FormEvent) {
    event.preventDefault();
    setSearching(true);
    try {
      const res = await client.searchLearningEpisodes(query.trim(), 15);
      setHits(res.hits);
    } finally {
      setSearching(false);
    }
  }

  return (
    <div className="grid gap-4 lg:grid-cols-2">
      <section className="space-y-3 rounded-lg border border-zinc-200 bg-white p-4 dark:border-zinc-700">
        <div>
          <h3 className="text-sm font-semibold text-zinc-900">Hành trình tự học</h3>
          <p className="text-xs text-zinc-500">
            Nhật ký tiến hóa kỹ năng, duyệt đề xuất, chặn bảo mật và khôi phục.
          </p>
        </div>

        {timeline.length === 0 ? (
          <p className="py-8 text-center text-xs text-zinc-500">Chưa có sự kiện nào.</p>
        ) : (
          <ol className="space-y-2.5">
            {timeline.map((ev) => (
              <li
                key={ev.eventId}
                className="rounded-md border border-zinc-200 bg-zinc-50/70 px-3 py-2 text-xs dark:border-zinc-700"
              >
                <div className="flex items-center justify-between gap-2 text-[11px] text-zinc-500">
                  <span className="font-medium text-zinc-700">
                    {EVENT_TYPE_LABELS[ev.eventType] ?? ev.eventType}
                  </span>
                  <span className="tabular-nums">
                    {new Date(ev.createdAt).toLocaleString("vi-VN")}
                  </span>
                </div>
                <p className="mt-1 font-medium text-zinc-900">{ev.titleVi}</p>
                <p className="mt-0.5 text-zinc-600">{ev.detailVi}</p>
              </li>
            ))}
          </ol>
        )}
      </section>

      <section className="space-y-3 rounded-lg border border-zinc-200 bg-white p-4 dark:border-zinc-700">
        <div>
          <h3 className="text-sm font-semibold text-zinc-900">Hồi tưởng tiền lệ (Episode Search)</h3>
          <p className="text-xs text-zinc-500">
            Tìm kiếm các lượt quét &amp; phản hồi đã che thông tin nhạy cảm (FTS / BM25).
          </p>
        </div>

        <form onSubmit={(e) => void handleSearch(e)} className="flex items-center gap-2">
          <input
            type="text"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Nhập từ khóa, tên miền hoặc tín hiệu..."
            aria-label="Tìm kiếm tiền lệ tự học"
            className="min-w-0 flex-1 rounded-md border border-zinc-300 bg-white px-3 py-1.5 text-xs text-zinc-900 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-100"
          />
          <button
            type="submit"
            disabled={searching}
            className="btn-accent inline-flex cursor-pointer items-center gap-1.5 rounded-md px-3 py-1.5 text-xs font-semibold disabled:opacity-50"
          >
            <Search className="h-3.5 w-3.5" aria-hidden="true" />
            <span>{searching ? "Đang tìm..." : "Tìm"}</span>
          </button>
        </form>

        {hits && hits.length === 0 && (
          <p className="py-6 text-center text-xs text-zinc-500">
            Không tìm thấy tiền lệ phù hợp.
          </p>
        )}

        {hits && hits.length > 0 && (
          <div className="space-y-2">
            {hits.map((h) => (
              <div
                key={h.scanId}
                className="space-y-1 rounded-md border border-zinc-200 bg-zinc-50/70 p-2.5 text-xs dark:border-zinc-700"
              >
                <div className="flex items-center justify-between gap-2">
                  <RiskBadge level={h.riskLevel} score={h.riskScore} />
                  <span className="text-[11px] text-zinc-500">{CHANNEL_LABELS[h.channel]}</span>
                </div>
                <p className="truncate font-mono text-[11px] text-zinc-700">{h.targetPreview}</p>
                <p className="text-zinc-600">{h.summaryVi}</p>
                {h.feedbackVerdict && (
                  <p className="text-[11px] font-medium text-amber-800 dark:text-amber-300">
                    Phản hồi: {VERDICT_LABELS[h.feedbackVerdict]}
                    {h.feedbackNote ? ` — "${h.feedbackNote}"` : ""}
                  </p>
                )}
              </div>
            ))}
          </div>
        )}
      </section>
    </div>
  );
}
