import { Clock, Shield, ShieldCheck, SlidersHorizontal } from "lucide-react";

export type NavTab = "scan" | "history" | "providers";

interface Props {
  activeTab: NavTab;
  onSelectTab: (tab: NavTab) => void;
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

export function Sidebar({ activeTab, onSelectTab }: Props) {
  return (
    <aside className="flex w-56 shrink-0 select-none flex-col border-r border-zinc-200 bg-[#f7f8fa]">
      <div className="flex h-12 items-center gap-2.5 border-b border-zinc-200/80 px-4">
        <span className="flex h-6 w-6 items-center justify-center rounded-md bg-zinc-900 text-white">
          <Shield className="h-3.5 w-3.5" aria-hidden="true" />
        </span>
        <span className="text-[14px] font-semibold tracking-tight text-zinc-900">
          Vergil
        </span>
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
    </aside>
  );
}
