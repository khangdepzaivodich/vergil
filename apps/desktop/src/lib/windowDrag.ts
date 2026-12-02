import type { MouseEvent as ReactMouseEvent } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { isTauriRuntime } from "@vergil/contracts";

const NO_DRAG_SELECTOR = "button, a, input, select, textarea, [data-no-drag]";

export function isInteractiveDragTarget(target: EventTarget | null): boolean {
  return target instanceof Element && target.closest(NO_DRAG_SELECTOR) !== null;
}

export function startNativeWindowDrag(event: ReactMouseEvent<HTMLElement>): void {
  if (event.button !== 0) return;
  if (isInteractiveDragTarget(event.target)) return;
  if (!isTauriRuntime()) return;
  void getCurrentWindow().startDragging().catch(() => {});
}
