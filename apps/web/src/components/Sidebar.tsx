import { useLayoutEffect, useRef, useState } from "react";
import {
  Activity,
  Clock,
  Menu,
  Settings,
  SlidersHorizontal,
} from "lucide-react";
import appIcon from "../assets/app-icon.png";

export type NavTab = "monitor" | "history" | "providers" | "settings";

interface Props {
  activeTab: NavTab;
  onSelectTab: (tab: NavTab) => void;
}

export function Sidebar({ activeTab, onSelectTab }: Props) {
  const [collapsed, setCollapsed] = useState(false);
  const navRef = useRef<HTMLElement>(null);
  const itemRefs = useRef<Partial<Record<NavTab, HTMLButtonElement | null>>>({});
  const [pill, setPill] = useState<{ top: number; height: number } | null>(null);

  const navItems = [
    { id: "monitor" as const, label: "Giám sát", Icon: Activity },
    { id: "history" as const, label: "Lịch sử", Icon: Clock },
    { id: "providers" as const, label: "Kết nối AI", Icon: SlidersHorizontal },
    { id: "settings" as const, label: "Cài đặt", Icon: Settings },
  ];

  useLayoutEffect(() => {
    const el = itemRefs.current[activeTab];
    if (!el) return;
    setPill({ top: el.offsetTop, height: el.offsetHeight });
  }, [activeTab, collapsed]);

  const renderItem = (id: NavTab, label: string, Icon: typeof Activity) => {
    const active = activeTab === id;
    return (
      <button
        key={id}
        ref={(node) => {
          itemRefs.current[id] = node;
        }}
        type="button"
        title={collapsed ? label : undefined}
        aria-current={active ? "page" : undefined}
        onClick={() => onSelectTab(id)}
        className={`relative z-10 flex w-full items-center gap-3.5 rounded-md px-3 py-2.5 text-[14px] font-medium transition-colors ${
          active ? "nav-item-text-active" : "nav-item-idle"
        } ${collapsed ? "justify-center px-0" : ""}`}
      >
        <Icon className="h-[18px] w-[18px] shrink-0" aria-hidden="true" />
        {!collapsed && <span className="truncate">{label}</span>}
      </button>
    );
  };

  return (
    <aside
      className={`flex shrink-0 select-none flex-col border-r border-zinc-200 bg-[#f7f8fa] transition-[width] duration-200 ${
        collapsed ? "w-14" : "w-56 md:w-64 xl:w-72"
      }`}
    >
      <div className="flex h-12 items-center gap-2.5 px-2.5 lg:h-14">
        <button
          type="button"
          onClick={() => setCollapsed((v) => !v)}
          aria-label={collapsed ? "Mở rộng menu" : "Thu gọn menu"}
          className="nav-item-idle flex h-9 w-9 shrink-0 items-center justify-center rounded-md transition-colors"
        >
          <Menu className="h-[18px] w-[18px]" aria-hidden="true" />
        </button>
        {!collapsed && (
          <div className="flex items-center gap-2">
            <img src={appIcon} alt="Vergil" className="h-6 w-6 rounded-md object-contain" />
            <span className="text-[14px] font-semibold tracking-tight text-zinc-900 lg:text-[15px]">
              Vergil
            </span>
          </div>
        )}
      </div>

      <nav
        ref={navRef}
        aria-label="Điều hướng chính"
        className="relative flex flex-1 flex-col gap-1 px-2 py-2"
      >
        {pill && (
          <span
            aria-hidden="true"
            style={{
              transform: `translateY(${pill.top}px)`,
              height: `${pill.height}px`,
            }}
            className="nav-item-active pointer-events-none absolute left-2 right-2 top-0 rounded-md transition-transform duration-200 ease-out"
          >
            <span className="nav-indicator absolute left-0 top-1/2 h-4 w-[3px] -translate-y-1/2 rounded-full" />
          </span>
        )}

        {navItems.map(({ id, label, Icon }) => renderItem(id, label, Icon))}
      </nav>
    </aside>
  );
}
