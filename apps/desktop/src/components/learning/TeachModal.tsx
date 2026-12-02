import { AlertCircle, Loader2, Sparkles, X } from "lucide-react";
import { useState, type FormEvent } from "react";
import {
  VergilApiError,
  type ManualTeachResponse,
  type ScanChannel,
  type TeachTargetKind,
  type VergilClient,
} from "@vergil/contracts";
import { SelectDropdown, type DropdownOption } from "../SelectDropdown.js";

interface Props {
  client: VergilClient;
  onClose: () => void;
  onTaught: (res: ManualTeachResponse) => void;
}

type ChannelChoice = "ANY" | ScanChannel;

const CHANNEL_OPTIONS: ReadonlyArray<DropdownOption<ChannelChoice>> = [
  { value: "ANY", label: "Mọi kênh (Tự động chọn)" },
  { value: "WEB_URL", label: "Trang web (URL)" },
  { value: "CHAT_TEXT", label: "Tin nhắn Zalo / Chat" },
  { value: "CHAT_IMAGE", label: "Ảnh chụp đoạn chat / Bill" },
  { value: "FILE_DOWNLOAD", label: "Tệp tin tải xuống" },
];

const TARGET_OPTIONS: ReadonlyArray<DropdownOption<TeachTargetKind>> = [
  { value: "AUTO", label: "Tự động phân loại (Skill / Memory)" },
  { value: "SKILL", label: "Tạo / cập nhật Kỹ năng (SKILL.md)" },
  { value: "GLOBAL_MEMORY", label: "Bộ nhớ chung (MEMORY.md)" },
  { value: "USER_PROFILE", label: "Hồ sơ cá nhân (USER.md)" },
];

export function TeachModal({ client, onClose, onTaught }: Props) {
  const [title, setTitle] = useState("");
  const [lesson, setLesson] = useState("");
  const [sampleText, setSampleText] = useState("");
  const [channel, setChannel] = useState<ChannelChoice>("ANY");
  const [targetKind, setTargetKind] = useState<TeachTargetKind>("AUTO");
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function handleSubmit(event: FormEvent) {
    event.preventDefault();
    if (!title.trim() || !lesson.trim() || submitting) return;
    setSubmitting(true);
    setError(null);
    try {
      const res = await client.teachVergil({
        title: title.trim(),
        lesson: lesson.trim(),
        channel: channel === "ANY" ? undefined : channel,
        sampleText: sampleText.trim() || undefined,
        targetKind,
      });
      onTaught(res);
    } catch (err: unknown) {
      if (err instanceof VergilApiError) {
        const detailMsg = err.details[0]?.message;
        setError(detailMsg ? `${err.code}: ${detailMsg}` : `${err.code}: ${err.message}`);
      } else {
        setError(err instanceof Error ? err.message : "Không thể dạy bài học mới.");
      }
    } finally {
      setSubmitting(false);
    }
  }

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="teach-vergil-title"
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/45 p-4 backdrop-blur-[1px]"
    >
      <div className="w-full max-w-xl rounded-lg border border-zinc-200 bg-white p-5 shadow-xl dark:border-zinc-700 dark:bg-zinc-900">
        <div className="flex items-start justify-between gap-3 border-b border-zinc-200 pb-3 dark:border-zinc-700">
          <div className="flex items-center gap-2">
            <Sparkles className="h-5 w-5 text-amber-600 dark:text-amber-400" aria-hidden="true" />
            <div>
              <h2 id="teach-vergil-title" className="text-base font-semibold text-zinc-900">
                Dạy Vergil (/learn)
              </h2>
              <p className="text-xs text-zinc-500">
                Chưng cất thủ đoạn lừa đảo mới hoặc quy tắc chống báo nhầm thành SKILL.md / MEMORY.md.
              </p>
            </div>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label="Đóng hộp thoại dạy Vergil"
            className="cursor-pointer rounded-md p-1 text-zinc-500 transition-colors hover:bg-zinc-100 hover:text-zinc-900 dark:hover:bg-zinc-800"
          >
            <X className="h-4 w-4" aria-hidden="true" />
          </button>
        </div>

        <form onSubmit={(e) => void handleSubmit(e)} className="mt-4 space-y-3.5 text-sm">
          <div>
            <label htmlFor="teach-title" className="mb-1 block text-xs font-medium text-zinc-700">
              Tiêu đề bài học
            </label>
            <input
              id="teach-title"
              type="text"
              required
              maxLength={140}
              value={title}
              onChange={(e) => setTitle(e.target.value)}
              placeholder="Ví dụ: Giả danh Điện lực EVN đòi tiền điện qua Zalo"
              className="w-full rounded-md border border-zinc-300 bg-white px-3 py-2 text-xs text-zinc-900 placeholder:text-zinc-400 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-100"
            />
          </div>

          <div className="grid gap-3 sm:grid-cols-2">
            <div>
              <span className="mb-1 block text-xs font-medium text-zinc-700">Kênh áp dụng</span>
              <SelectDropdown
                value={channel}
                options={CHANNEL_OPTIONS}
                onChange={setChannel}
                ariaLabel="Kênh áp dụng"
              />
            </div>
            <div>
              <span className="mb-1 block text-xs font-medium text-zinc-700">Loại tri thức</span>
              <SelectDropdown
                value={targetKind}
                options={TARGET_OPTIONS}
                onChange={setTargetKind}
                ariaLabel="Loại tri thức"
              />
            </div>
          </div>

          <div>
            <label htmlFor="teach-lesson" className="mb-1 block text-xs font-medium text-zinc-700">
              Quy trình nhận diện / Kinh nghiệm cần ghi nhớ
            </label>
            <textarea
              id="teach-lesson"
              required
              rows={4}
              maxLength={2000}
              value={lesson}
              onChange={(e) => setLesson(e.target.value)}
              placeholder="Mô tả dấu hiệu đặc trưng, từ khóa, cách phân biệt với nguồn chính thức và lời khuyên cho người dùng..."
              className="w-full rounded-md border border-zinc-300 bg-white px-3 py-2 text-xs text-zinc-900 placeholder:text-zinc-400 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-100"
            />
          </div>

          <div>
            <label htmlFor="teach-sample" className="mb-1 block text-xs font-medium text-zinc-700">
              Ví dụ mẫu (tùy chọn)
            </label>
            <textarea
              id="teach-sample"
              rows={2}
              maxLength={4000}
              value={sampleText}
              onChange={(e) => setSampleText(e.target.value)}
              placeholder="Đoạn tin nhắn mẫu hoặc mô tả URL cần đối chiếu (sẽ được tự động che thông tin nhạy cảm)..."
              className="w-full rounded-md border border-zinc-300 bg-white px-3 py-2 text-xs text-zinc-900 placeholder:text-zinc-400 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-100"
            />
          </div>

          {error && (
            <div
              role="alert"
              className="flex items-start gap-2 rounded-md border border-rose-200 bg-rose-50 px-3 py-2 text-xs text-rose-800 dark:border-rose-900/60 dark:bg-rose-950/40 dark:text-rose-200"
            >
              <AlertCircle className="mt-0.5 h-4 w-4 shrink-0" aria-hidden="true" />
              <span>{error}</span>
            </div>
          )}

          <div className="flex items-center justify-end gap-2 border-t border-zinc-200 pt-3 dark:border-zinc-700">
            <button
              type="button"
              onClick={onClose}
              disabled={submitting}
              className="cursor-pointer rounded-md border border-zinc-300 bg-white px-3.5 py-1.5 text-xs font-medium text-zinc-700 transition-colors hover:bg-zinc-50 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-200"
            >
              Hủy
            </button>
            <button
              type="submit"
              disabled={submitting || !title.trim() || !lesson.trim()}
              className="btn-accent inline-flex cursor-pointer items-center gap-1.5 rounded-md px-3.5 py-1.5 text-xs font-semibold transition-opacity disabled:cursor-not-allowed disabled:opacity-50"
            >
              {submitting ? (
                <>
                  <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden="true" />
                  <span>Đang chưng cất...</span>
                </>
              ) : (
                <>
                  <Sparkles className="h-3.5 w-3.5" aria-hidden="true" />
                  <span>Chưng cất &amp; Tạo đề xuất</span>
                </>
              )}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
