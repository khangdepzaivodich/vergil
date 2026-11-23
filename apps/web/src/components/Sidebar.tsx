import { Clock, RefreshCw, Shield, ShieldCheck, SlidersHorizontal } from "lucide-react";
import type { HealthResponse, RuntimeKind } from "@vergil/contracts";

export type NavTab = "scan" | "history" | "providers";

interface Props {
  activeTab: NavTab;
  onSelectTab: (tab: NavTab) => void;
  runtime: RuntimeKind;
  health: HealthResponse | null;
  healthError: string | null;
  onRefreshHealth: () => void;
}

const NAV_ITEMS: ReadonlyArray<{
  id: NavTab;
  label: string;
  Icon: typeof ShieldCheck;
}> = [
  { id: "scan", label: "Kiểm tra", Icon: ShieldCheck },
  { id: "history", label: "Lịch sử", Icon: Clock },
  { id: "providers", label: "Kết nối AI", Icon: SlidersHorizontal },
];

export function Sidebar({
  activeTab,
  onSelectTab,
  runtime,
  health,
  healthError,
  onRefreshHealth,
}: Props) {
  const isOnline = health !== null && healthError === null;
  const dbConnected = health?.dbStatus === "CONNECTED";

  return (
    <aside className="flex w-60 shrink-0 select-none flex-col border-r border-zinc-200 bg-[#f7f8fa]">
      <div className="flex h-13 items-center gap-2.5 border-b border-zinc-200/80 px-4">
        <span className="flex h-7 w-7 items-center justify-center rounded-md bg-zinc-900 text-white">
          <Shield className="h-4 w-4" aria-hidden="true" />
        </span>
        <div className="min-w-0">
          <p className="truncate text-[14px] font-semibold leading-tight tracking-tight text-zinc-900">
            Vergil
          </p>
          <p className="truncate text-[11px] text-zinc-500">
            {runtime === "TAURI_DESKTOP" ? "Desktop" : "Web"}
          </p>
        </div>
      </div>

      <nav aria-label="Điều hướng chính" className="flex-1 space-y-0.5 px-2.5 py-3">
        {NAV_ITEMS.map(({ id, label, Icon }) => {
          const active = activeTab === id;
          return (
            <button
              key={id}
              type="button"
              aria-current={active ? "page" : undefined}
              onClick={() => onSelectTab(id)}
              className={`flex w-full items-center gap-2.5 rounded-md px-2.5 py-1.5 text-[13px] font-medium transition-colors ${
                active
                  ? "bg-white text-zinc-900 shadow-2xs ring-1 ring-zinc-200/90"
                  : "text-zinc-600 hover:bg-zinc-200/50 hover:text-zinc-900"
              }`}
            >
              <Icon
                className={`h-4 w-4 shrink-0 ${active ? "text-zinc-900" : "text-zinc-500"}`}
                aria-hidden="true"
              />
              <span>{label}</span>
            </button>
          );
        })}
      </nav>

      <div className="border-t border-zinc-200/80 px-3.5 py-3 text-xs">
        <div className="flex items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <span
              className={`h-2 w-2 rounded-full ${isOnline ? "bg-emerald-500" : "bg-rose-500"}`}
              aria-hidden="true"
            />
            <span className="font-medium text-zinc-800">
              {isOnline ? "Máy chủ hoạt động" : "Mất kết nối"}
            </span>
          </div>
          <button
            type="button"
            onClick={onRefreshHealth}
            aria-label="Làm mới trạng thái máy chủ"
            className="rounded p-1 text-zinc-500 hover:bg-zinc-200/70 hover:text-zinc-900"
          >
            <RefreshCw className="h-3.5 w-3.5" aria-hidden="true" />
          </button>
        </div>

        <div className="mt-2 flex items-center justify-between text-[11px] text-zinc-500">
          <span>PostgreSQL</span>
          <span className={dbConnected ? "font-medium text-emerald-700" : "text-zinc-500"}>
            {dbConnected ? "Đã kết nối" : health?.dbStatus ?? "—"}
          </span>
        </div>
        {health && (
          <div className="mt-1 flex items-center justify-between text-[11px] text-zinc-500">
            <span>AI Backend</span>
            <span className="truncate pl-2 font-mono text-zinc-700">
              {health.activeLlmBackend}
            </span>
          </div>
        )}
      </div>
    </aside>
  );
}
