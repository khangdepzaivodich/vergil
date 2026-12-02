import { ChevronDown } from "lucide-react";
import { useEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from "react";

export interface DropdownOption<T extends string> {
  value: T;
  label: string;
}

interface Props<T extends string> {
  value: T;
  options: ReadonlyArray<DropdownOption<T>>;
  onChange: (value: T) => void;
  ariaLabel?: string;
}

export function SelectDropdown<T extends string>({
  value,
  options,
  onChange,
  ariaLabel,
}: Props<T>) {
  const [open, setOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const optionRefs = useRef<Array<HTMLButtonElement | null>>([]);

  useEffect(() => {
    if (!open) return;
    const onPointerDown = (e: MouseEvent) => {
      if (!rootRef.current?.contains(e.target as Node)) {
        setOpen(false);
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        setOpen(false);
        triggerRef.current?.focus();
      }
    };
    window.addEventListener("mousedown", onPointerDown);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("mousedown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [open]);

  const selectedIndex = Math.max(
    0,
    options.findIndex((o) => o.value === value),
  );
  const current = options[selectedIndex] ?? options[0];

  function focusOptionAt(idx: number) {
    if (options.length === 0) return;
    const wrapped = (idx + options.length) % options.length;
    optionRefs.current[wrapped]?.focus();
  }

  function handleTriggerKeyDown(e: ReactKeyboardEvent<HTMLButtonElement>) {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (!open) {
        setOpen(true);
        requestAnimationFrame(() => focusOptionAt(selectedIndex));
      } else {
        focusOptionAt(
          e.key === "ArrowDown" ? selectedIndex + 1 : selectedIndex - 1,
        );
      }
    }
  }

  function handleOptionKeyDown(
    e: ReactKeyboardEvent<HTMLButtonElement>,
    idx: number,
  ) {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      focusOptionAt(idx + 1);
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      focusOptionAt(idx - 1);
    } else if (e.key === "Home") {
      e.preventDefault();
      focusOptionAt(0);
    } else if (e.key === "End") {
      e.preventDefault();
      focusOptionAt(options.length - 1);
    }
  }

  return (
    <div ref={rootRef} className="relative inline-block min-w-[140px]">
      <button
        ref={triggerRef}
        type="button"
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-label={ariaLabel}
        onClick={() => setOpen((v) => !v)}
        onKeyDown={handleTriggerKeyDown}
        className="dropdown-trigger flex w-full cursor-pointer items-center justify-between gap-3 rounded-md px-3 py-1.5 text-[13px] font-medium transition-colors"
      >
        <span className="truncate">{current?.label}</span>
        <ChevronDown
          className={`h-3.5 w-3.5 shrink-0 text-zinc-400 transition-transform duration-150 ${
            open ? "rotate-180" : ""
          }`}
          aria-hidden="true"
        />
      </button>

      {open && (
        <ul
          role="listbox"
          aria-label={ariaLabel}
          className="dropdown-menu absolute left-0 right-0 z-50 mt-1.5 space-y-0.5 rounded-lg p-1 shadow-2xl"
        >
          {options.map((opt, idx) => {
            const active = opt.value === value;
            return (
              <li key={opt.value} role="option" aria-selected={active}>
                <button
                  ref={(node) => {
                    optionRefs.current[idx] = node;
                  }}
                  type="button"
                  onKeyDown={(e) => handleOptionKeyDown(e, idx)}
                  onClick={() => {
                    onChange(opt.value);
                    setOpen(false);
                    triggerRef.current?.focus();
                  }}
                  className={`dropdown-item relative flex w-full cursor-pointer items-center rounded-md px-3 py-1.5 text-left text-[13px] ${
                    active
                      ? "dropdown-item-active font-medium text-zinc-900"
                      : "dropdown-item-idle text-zinc-700"
                  }`}
                >
                  {active && (
                    <span
                      aria-hidden="true"
                      className="nav-indicator absolute left-0.5 top-1/2 h-3.5 w-[3px] -translate-y-1/2 rounded-full"
                    />
                  )}
                  <span className="truncate pl-1">{opt.label}</span>
                </button>
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}
