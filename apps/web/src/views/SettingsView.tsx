import { Moon, Sun } from "lucide-react";
import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { isTauriRuntime } from "@vergil/contracts";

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

  useEffect(() => {
    if (!inDesktop) return;
    invoke<boolean>("get_start_with_windows")
      .then((enabled) => {
        setStartWithWindows(enabled);
        localStorage.setItem("vergil:startWithWindows", String(enabled));
      })
      .catch(() => {});
  }, [inDesktop]);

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
                Chuyển đổi giữa giao diện sáng và tối của ứng dụng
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
                Điều chỉnh hiệu ứng nền mờ (Mica / Acrylic)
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
                Tự động chạy ngầm dưới khay hệ thống khi bạn bật máy tính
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
                Khi ấn nút đóng [X] hoặc thu nhỏ, ứng dụng sẽ ẩn xuống Taskbar Tray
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
    </div>
  );
}
