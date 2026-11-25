import { Keyboard, Moon, RotateCcw, Sun } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { isTauriRuntime } from "@vergil/contracts";

const DEFAULT_SNIP_SHORTCUT = "Alt+Q";

function formatKeyEventToShortcut(e: KeyboardEvent): string | null {
  if (["Control", "Alt", "Shift", "Meta", "OS"].includes(e.key)) {
    return null;
  }
  if (e.key === "Escape") return null;

  const hasModifier = e.ctrlKey || e.altKey || e.shiftKey || e.metaKey;
  if (!hasModifier) return null;

  let mainKey: string | null = null;
  if (/^Key([A-Z])$/.test(e.code)) {
    mainKey = e.code.slice(3);
  } else if (/^Digit([0-9])$/.test(e.code)) {
    mainKey = e.code.slice(5);
  } else if (/^F([1-9]|1[0-2])$/.test(e.code)) {
    mainKey = e.code;
  } else if (/^[a-zA-Z0-9]$/.test(e.key)) {
    mainKey = e.key.toUpperCase();
  }
  if (!mainKey) return null;

  const parts: string[] = [];
  if (e.ctrlKey) parts.push("Ctrl");
  if (e.altKey) parts.push("Alt");
  if (e.shiftKey) parts.push("Shift");
  if (e.metaKey) parts.push("Super");
  parts.push(mainKey);
  return parts.join("+");
}

interface Props {
  darkMode: boolean;
  onToggleDarkMode: (enabled: boolean) => void;
  uiOpacity: number;
  onChangeUiOpacity: (value: number) => void;
  closeToTray: boolean;
  onToggleCloseToTray: (enabled: boolean) => void;
}

export function SettingsView({
  darkMode,
  onToggleDarkMode,
  uiOpacity,
  onChangeUiOpacity,
  closeToTray,
  onToggleCloseToTray,
}: Props) {
  const inDesktop = isTauriRuntime();
  const [startWithWindows, setStartWithWindows] = useState<boolean>(
    () => localStorage.getItem("vergil:startWithWindows") === "true",
  );
  const [snipShortcut, setSnipShortcut] = useState<string>(
    () => localStorage.getItem("vergil:snipShortcut") || DEFAULT_SNIP_SHORTCUT,
  );
  const [recordingShortcut, setRecordingShortcut] = useState(false);
  const [shortcutError, setShortcutError] = useState<string | null>(null);
  const [savingShortcut, setSavingShortcut] = useState(false);

  useEffect(() => {
    if (!inDesktop) return;
    invoke<boolean>("get_start_with_windows")
      .then((enabled) => {
        setStartWithWindows(enabled);
        localStorage.setItem("vergil:startWithWindows", String(enabled));
      })
      .catch(() => {});
    invoke<string>("get_snip_shortcut")
      .then((shortcut) => {
        if (shortcut) {
          setSnipShortcut(shortcut);
          localStorage.setItem("vergil:snipShortcut", shortcut);
        }
      })
      .catch(() => {});
  }, [inDesktop]);

  const applySnipShortcut = useCallback(
    async (nextShortcut: string) => {
      setShortcutError(null);
      if (!inDesktop) {
        setSnipShortcut(nextShortcut);
        localStorage.setItem("vergil:snipShortcut", nextShortcut);
        return;
      }
      setSavingShortcut(true);
      try {
        const saved = await invoke<string>("set_snip_shortcut", {
          shortcut: nextShortcut,
        });
        setSnipShortcut(saved);
        localStorage.setItem("vergil:snipShortcut", saved);
      } catch (err) {
        setShortcutError(
          typeof err === "string"
            ? err
            : err instanceof Error
              ? err.message
              : "Không thể lưu phím tắt mới.",
        );
      } finally {
        setSavingShortcut(false);
      }
    },
    [inDesktop],
  );

  useEffect(() => {
    if (!recordingShortcut) return;
    const onKeyDown = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape") {
        setRecordingShortcut(false);
        return;
      }
      if (["Control", "Alt", "Shift", "Meta", "OS"].includes(e.key)) {
        return;
      }
      const formatted = formatKeyEventToShortcut(e);
      if (!formatted) {
        setShortcutError(
          "Vui lòng nhấn tổ hợp gồm Ctrl/Alt/Shift + phím chữ, số hoặc F1–F12.",
        );
        return;
      }
      setRecordingShortcut(false);
      void applySnipShortcut(formatted);
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [recordingShortcut, applySnipShortcut]);

  const handleToggleStartWithWindows = () => {
    const next = !startWithWindows;
    setStartWithWindows(next);
    localStorage.setItem("vergil:startWithWindows", String(next));
    if (inDesktop) {
      invoke("set_start_with_windows", { enabled: next }).catch(() => {});
    }
  };

  const setCloseToTray = (updater: (v: boolean) => boolean) => {
    onToggleCloseToTray(updater(closeToTray));
  };

  const clampedOpacity = Math.min(100, Math.max(50, uiOpacity));
  const sliderFillPercent = ((clampedOpacity - 50) / 50) * 100;

  return (
    <div className="space-y-6">
      {/* Category: Giao diện */}
      <section className="space-y-2.5">
        <h2 className="text-[13px] font-semibold text-zinc-900 dark:text-zinc-100">
          Giao diện
        </h2>
        <div className="space-y-2">
          {/* Chế độ tối */}
          <div className="flex items-center justify-between gap-4 rounded-lg border border-zinc-200 bg-white px-5 py-4 dark:border-zinc-800 dark:bg-zinc-900">
            <div>
              <h3 className="text-[14px] font-medium text-zinc-900 dark:text-zinc-100">
                Chế độ tối
              </h3>
              <p className="text-xs text-zinc-500">
                Chuyển đổi giao diện sáng và tối
              </p>
            </div>
            <div className="flex items-center gap-3">
              {darkMode ? (
                <Moon className="h-4 w-4 stroke-[1.75] text-zinc-300" aria-hidden="true" />
              ) : (
                <Sun className="h-4 w-4 stroke-[1.75] text-zinc-600" aria-hidden="true" />
              )}
              <button
                type="button"
                role="switch"
                aria-checked={darkMode}
                aria-label="Chế độ tối"
                onClick={() => onToggleDarkMode(!darkMode)}
                className={`win-toggle relative inline-flex h-6 w-11 shrink-0 cursor-pointer items-center rounded-full transition-colors ${
                  darkMode ? "bg-zinc-900" : "bg-zinc-300 dark:bg-zinc-700"
                }`}
              >
                <span
                  className={`inline-block h-4 w-4 transform rounded-full bg-white transition-transform ${
                    darkMode ? "translate-x-6" : "translate-x-1"
                  }`}
                />
              </button>
            </div>
          </div>

          {/* Độ trong suốt */}
          <div className="flex items-center justify-between gap-6 rounded-lg border border-zinc-200 bg-white px-5 py-4 dark:border-zinc-800 dark:bg-zinc-900">
            <div>
              <label
                htmlFor="ui-opacity-range"
                className="text-[14px] font-medium text-zinc-900 dark:text-zinc-100"
              >
                Độ trong suốt
              </label>
              <p className="text-xs text-zinc-500">
                Điều chỉnh độ mờ nền cửa sổ
              </p>
            </div>
            <div className="flex w-72 max-w-[50%] items-center gap-3">
              <span className="w-11 text-right font-mono text-xs font-medium text-zinc-700 tabular-nums dark:text-zinc-300">
                {clampedOpacity}%
              </span>
              <input
                id="ui-opacity-range"
                type="range"
                min={50}
                max={100}
                step={1}
                value={clampedOpacity}
                style={{
                  background: `linear-gradient(to right, var(--win-accent, #a855f7) 0%, var(--win-accent, #a855f7) ${sliderFillPercent}%, var(--slider-track-bg, #ffffff) ${sliderFillPercent}%, var(--slider-track-bg, #ffffff) 100%)`,
                }}
                onChange={(e) => onChangeUiOpacity(Number(e.target.value))}
                className="win-slider w-full cursor-pointer"
              />
            </div>
          </div>
        </div>
      </section>

      {/* Category: Hệ thống */}
      <section className="space-y-2.5">
        <h2 className="text-[13px] font-semibold text-zinc-900 dark:text-zinc-100">
          Hệ thống
        </h2>
        <div className="space-y-2">
          {/* Khởi động cùng Windows */}
          <div className="flex items-center justify-between gap-4 rounded-lg border border-zinc-200 bg-white px-5 py-4 dark:border-zinc-800 dark:bg-zinc-900">
            <div>
              <h3 className="text-[14px] font-medium text-zinc-900 dark:text-zinc-100">
                Khởi động cùng Windows
              </h3>
              <p className="text-xs text-zinc-500">
                Tự động chạy khi khởi động Windows
              </p>
            </div>
            <button
              type="button"
              role="switch"
              aria-checked={startWithWindows}
              onClick={handleToggleStartWithWindows}
              className={`win-toggle relative inline-flex h-6 w-11 shrink-0 cursor-pointer items-center rounded-full transition-colors ${
                startWithWindows ? "bg-zinc-900" : "bg-zinc-300 dark:bg-zinc-700"
              }`}
            >
              <span
                className={`inline-block h-4 w-4 transform rounded-full bg-white transition-transform ${
                  startWithWindows ? "translate-x-6" : "translate-x-1"
                }`}
              />
            </button>
          </div>

          {/* Thu nhỏ xuống khay hệ thống khi đóng */}
          <div className="flex items-center justify-between gap-4 rounded-lg border border-zinc-200 bg-white px-5 py-4 dark:border-zinc-800 dark:bg-zinc-900">
            <div>
              <h3 className="text-[14px] font-medium text-zinc-900 dark:text-zinc-100">
                Thu nhỏ xuống khay hệ thống
              </h3>
              <p className="text-xs text-zinc-500">
                Ẩn xuống khay hệ thống khi đóng cửa sổ
              </p>
            </div>
            <button
              type="button"
              role="switch"
              aria-checked={closeToTray}
              onClick={() => setCloseToTray((v) => !v)}
              className={`win-toggle relative inline-flex h-6 w-11 shrink-0 cursor-pointer items-center rounded-full transition-colors ${
                closeToTray ? "bg-zinc-900" : "bg-zinc-300 dark:bg-zinc-700"
              }`}
            >
              <span
                className={`inline-block h-4 w-4 transform rounded-full bg-white transition-transform ${
                  closeToTray ? "translate-x-6" : "translate-x-1"
                }`}
              />
            </button>
          </div>
        </div>
      </section>

      {/* Category: Phím tắt */}
      <section className="space-y-2.5">
        <h2 className="text-[13px] font-semibold text-zinc-900 dark:text-zinc-100">
          Phím tắt
        </h2>
        <div className="space-y-2">
          <div className="rounded-lg border border-zinc-200 bg-white px-5 py-4 dark:border-zinc-800 dark:bg-zinc-900">
            <div className="flex flex-wrap items-center justify-between gap-4">
              <div className="flex items-start gap-3">
                <Keyboard
                  className="mt-0.5 h-4 w-4 shrink-0 text-zinc-500 dark:text-zinc-400"
                  aria-hidden="true"
                />
                <div>
                  <h3 className="text-[14px] font-medium text-zinc-900 dark:text-zinc-100">
                    Chụp vùng kiểm tra (Snip)
                  </h3>
                  <p className="text-xs text-zinc-500">
                    Thay đổi phím tắt chụp màn hình
                  </p>
                </div>
              </div>

              <div className="flex items-center gap-2">
                <kbd className="rounded-md border border-zinc-200 bg-zinc-100 px-2.5 py-1 font-mono text-xs font-semibold text-zinc-800 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-200">
                  {recordingShortcut ? "Đang chờ phím..." : snipShortcut}
                </kbd>
                <button
                  type="button"
                  disabled={savingShortcut}
                  onClick={() => {
                    setShortcutError(null);
                    setRecordingShortcut((prev) => !prev);
                  }}
                  className={`cursor-pointer rounded-md border px-3 py-1.5 text-xs font-medium transition-colors disabled:opacity-50 ${
                    recordingShortcut
                      ? "border-sky-500 bg-sky-50 text-sky-700 dark:border-sky-400 dark:bg-sky-950/40 dark:text-sky-300"
                      : "border-zinc-200 bg-white text-zinc-700 hover:bg-zinc-50 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-200 dark:hover:bg-zinc-700"
                  }`}
                >
                  {recordingShortcut ? "Hủy (Esc)" : "Đổi phím tắt"}
                </button>
                <button
                  type="button"
                  disabled={
                    savingShortcut ||
                    recordingShortcut ||
                    snipShortcut === DEFAULT_SNIP_SHORTCUT
                  }
                  onClick={() => void applySnipShortcut(DEFAULT_SNIP_SHORTCUT)}
                  title="Khôi phục mặc định Alt+Q"
                  className="inline-flex cursor-pointer items-center gap-1 rounded-md border border-zinc-200 bg-white px-2.5 py-1.5 text-xs font-medium text-zinc-600 transition-colors hover:bg-zinc-50 disabled:cursor-not-allowed disabled:opacity-40 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-300 dark:hover:bg-zinc-700"
                >
                  <RotateCcw className="h-3.5 w-3.5" aria-hidden="true" />
                  Mặc định
                </button>
              </div>
            </div>

            {recordingShortcut && (
              <p className="mt-2.5 text-xs text-sky-600 dark:text-sky-400">
                Nhấn tổ hợp phím mới (Esc để hủy).
              </p>
            )}
            {shortcutError && (
              <p className="mt-2.5 text-xs font-medium text-red-600 dark:text-red-400">
                {shortcutError}
              </p>
            )}
          </div>
        </div>
      </section>
    </div>
  );
}
