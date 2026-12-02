import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  isTauriRuntime,
  type AgentKind,
  type RiskLevel,
  type ScanChannel,
} from "@vergil/contracts";
import {
  AlertTriangle,
  CheckCircle2,
  Circle,
  GripHorizontal,
  Loader2,
  MinusCircle,
  ShieldCheck,
  XCircle,
} from "lucide-react";
import { RiskBadge } from "../components/RiskBadge.js";
import { startNativeWindowDrag } from "../lib/windowDrag.js";

export type StepState =
  | "PENDING"
  | "RUNNING"
  | "OK"
  | "FAILED"
  | "TIMED_OUT"
  | "SKIPPED";

export interface ProgressStep {
  agent: AgentKind;
  state: StepState;
  latencyMs: number | null;
  score: number | null;
  summaryVi: string | null;
}

/** Mirrors the desktop `ScanProgressSnapshot` sent on `vergil://scan-progress`. */
export interface ScanProgressSnapshot {
  progressId: string;
  channel: ScanChannel;
  targetPreview: string;
  startedAtMs: number;
  phase: "RUNNING" | "DONE" | "FAILED";
  steps: ProgressStep[];
  riskScore: number | null;
  riskLevel: RiskLevel | null;
  message: string | null;
}

const STEP_LABEL: Record<AgentKind, string> = {
  DOMAIN: "Kiểm tra tên miền và thương hiệu giả mạo",
  CONTENT_CHAT: "Phân tích nội dung và lời nhắn",
  FORM_VISUAL: "Phân tích biểu mẫu và hình ảnh",
  EXPLAINER: "Tổng hợp và giải thích kết quả",
};

const CHANNEL_LABEL: Record<ScanChannel, string> = {
  WEB_URL: "Trang web",
  CHAT_TEXT: "Tin nhắn",
  CHAT_IMAGE: "Ảnh chụp đoạn chat",
  FILE_DOWNLOAD: "Tệp tải xuống",
  REMOTE_ACCESS: "Điều khiển từ xa",
};

const STATE_NOTE: Partial<Record<StepState, string>> = {
  FAILED: "Lỗi, chưa kiểm tra được",
  TIMED_OUT: "Quá thời gian, chưa kiểm tra được",
  SKIPPED: "Bỏ qua, không cần thiết",
};

const FINISHED: ReadonlySet<StepState> = new Set([
  "OK",
  "FAILED",
  "TIMED_OUT",
  "SKIPPED",
]);

export function progressPercent(steps: ProgressStep[]): number {
  if (steps.length === 0) return 0;
  const done = steps.filter((s) => FINISHED.has(s.state)).length;
  const running = steps.filter((s) => s.state === "RUNNING").length;
  return Math.round(((done + running * 0.5) / steps.length) * 100);
}

function formatSeconds(ms: number): string {
  return `${(Math.max(0, ms) / 1000).toFixed(1)}s`;
}

function StepIcon({ state }: { state: StepState }) {
  switch (state) {
    case "RUNNING":
      return (
        <Loader2
          className="h-4 w-4 shrink-0 animate-spin text-sky-600"
          aria-hidden="true"
        />
      );
    case "OK":
      return (
        <CheckCircle2
          className="h-4 w-4 shrink-0 text-emerald-600"
          aria-hidden="true"
        />
      );
    case "FAILED":
    case "TIMED_OUT":
      return (
        <XCircle className="h-4 w-4 shrink-0 text-rose-600" aria-hidden="true" />
      );
    case "SKIPPED":
      return (
        <MinusCircle
          className="h-4 w-4 shrink-0 text-zinc-400"
          aria-hidden="true"
        />
      );
    default:
      return (
        <Circle className="h-4 w-4 shrink-0 text-zinc-300" aria-hidden="true" />
      );
  }
}

interface ProgressViewProps {
  initialSnapshot?: ScanProgressSnapshot | null;
}

export function ProgressView({ initialSnapshot = null }: ProgressViewProps) {
  const [snapshot, setSnapshot] = useState<ScanProgressSnapshot | null>(
    initialSnapshot,
  );
  const [now, setNow] = useState<number>(() => Date.now());

  useEffect(() => {
    if (initialSnapshot !== null) setSnapshot(initialSnapshot);
  }, [initialSnapshot]);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    let active = true;

    void invoke<ScanProgressSnapshot | null>("get_scan_progress")
      .then((current) => {
        if (active && current) setSnapshot(current);
      })
      .catch(() => {});

    const unlistenPromise = listen<ScanProgressSnapshot>(
      "vergil://scan-progress",
      (event) => {
        if (active) setSnapshot(event.payload);
      },
    );

    return () => {
      active = false;
      void unlistenPromise.then((unlisten) => unlisten());
    };
  }, []);

  const running = snapshot?.phase === "RUNNING";
  useEffect(() => {
    if (!running) return;
    const timer = window.setInterval(() => setNow(Date.now()), 200);
    return () => window.clearInterval(timer);
  }, [running]);

  if (!snapshot) {
    return (
      <div className="flex h-screen items-center justify-center bg-white p-4 text-xs text-zinc-500">
        Đang chuẩn bị quét...
      </div>
    );
  }

  const percent =
    snapshot.phase === "DONE" ? 100 : progressPercent(snapshot.steps);
  const elapsed = formatSeconds(now - snapshot.startedAtMs);
  const incomplete = snapshot.steps.some(
    (s) => s.state === "FAILED" || s.state === "TIMED_OUT",
  );

  return (
    <div
      role="status"
      aria-live="polite"
      className="flex h-screen flex-col gap-3 border border-zinc-200 bg-white p-4 text-zinc-900 shadow-lg select-none"
    >
      <div
        data-tauri-drag-region=""
        onMouseDown={startNativeWindowDrag}
        title="Kéo để di chuyển cửa sổ"
        className="flex cursor-grab items-center justify-between gap-2 active:cursor-grabbing"
      >
        <div className="flex items-center gap-2">
          <GripHorizontal className="h-3.5 w-3.5 shrink-0 text-zinc-400" aria-hidden="true" />
          <ShieldCheck className="h-4 w-4 text-sky-600" aria-hidden="true" />
          <h1 className="text-sm font-semibold">
            {snapshot.phase === "RUNNING" && "Vergil đang kiểm tra"}
            {snapshot.phase === "DONE" && "Đã kiểm tra xong"}
            {snapshot.phase === "FAILED" && "Không kiểm tra được"}
          </h1>
        </div>
        <span
          className="text-[11px] tabular-nums text-zinc-500"
          data-testid="elapsed"
        >
          {snapshot.phase === "RUNNING" ? elapsed : ""}
        </span>
      </div>

      <div className="min-w-0">
        <p className="text-[11px] font-medium text-zinc-500">
          {CHANNEL_LABEL[snapshot.channel]}
        </p>
        <p className="truncate text-xs text-zinc-800" title={snapshot.targetPreview}>
          {snapshot.targetPreview}
        </p>
      </div>

      <div
        role="progressbar"
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={percent}
        aria-label="Tiến độ kiểm tra"
        className="h-1.5 w-full overflow-hidden rounded-full bg-zinc-100"
      >
        <div
          className={`h-full rounded-full transition-all duration-300 ${
            snapshot.phase === "FAILED" ? "bg-rose-500" : "bg-sky-500"
          }`}
          style={{ width: `${percent}%` }}
        />
      </div>

      <ul className="flex flex-col gap-1.5">
        {snapshot.steps.map((step) => (
          <li
            key={step.agent}
            data-state={step.state}
            className="flex items-start gap-2 text-xs"
          >
            <span className="mt-0.5">
              <StepIcon state={step.state} />
            </span>
            <span className="min-w-0 flex-1">
              <span
                className={
                  step.state === "PENDING" ? "text-zinc-400" : "text-zinc-800"
                }
              >
                {STEP_LABEL[step.agent]}
              </span>
              {STATE_NOTE[step.state] && (
                <span className="block text-[11px] text-rose-700">
                  {STATE_NOTE[step.state]}
                </span>
              )}
            </span>
            {step.latencyMs !== null && step.state !== "SKIPPED" && (
              <span className="text-[11px] tabular-nums text-zinc-400">
                {formatSeconds(step.latencyMs)}
              </span>
            )}
          </li>
        ))}
      </ul>

      <div className="mt-auto flex min-h-6 items-center gap-2">
        {snapshot.riskLevel && snapshot.riskScore !== null && (
          <RiskBadge level={snapshot.riskLevel} score={snapshot.riskScore} />
        )}
        {snapshot.phase === "RUNNING" && snapshot.riskLevel && (
          <span className="text-[11px] text-zinc-500">Tạm tính</span>
        )}
        {snapshot.phase === "FAILED" && snapshot.message && (
          <p className="line-clamp-2 text-[11px] text-rose-700">
            {snapshot.message}
          </p>
        )}
        {snapshot.phase === "DONE" && incomplete && (
          <p className="inline-flex items-center gap-1 text-[11px] text-amber-800">
            <AlertTriangle className="h-3 w-3" aria-hidden="true" />
            Một số bước chưa chạy được nên kết quả chưa đầy đủ.
          </p>
        )}
      </div>
    </div>
  );
}
