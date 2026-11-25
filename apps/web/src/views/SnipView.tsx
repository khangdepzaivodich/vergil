import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { Camera } from "lucide-react";
import { isTauriRuntime } from "@vergil/contracts";

interface Point {
  x: number;
  y: number;
}

interface SelectionRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

const MIN_SELECTION_PX = 8;

function computeRect(start: Point, current: Point): SelectionRect {
  const x = Math.min(start.x, current.x);
  const y = Math.min(start.y, current.y);
  const width = Math.abs(current.x - start.x);
  const height = Math.abs(current.y - start.y);
  return { x, y, width, height };
}

export function SnipView() {
  const inDesktop = isTauriRuntime();
  const [dragStart, setDragStart] = useState<Point | null>(null);
  const [dragCurrent, setDragCurrent] = useState<Point | null>(null);
  const [previewSrc, setPreviewSrc] = useState<string | null>(null);
  const [imageReady, setImageReady] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const rootRef = useRef<HTMLDivElement>(null);
  const loadingPreviewRef = useRef(false);

  const handleCancel = useCallback(async () => {
    setPreviewSrc(null);
    setImageReady(false);
    setDragStart(null);
    setDragCurrent(null);
    if (inDesktop) {
      await invoke("cancel_snip_capture").catch(() => {});
    }
  }, [inDesktop]);

  const loadPreview = useCallback(async () => {
    if (!inDesktop || loadingPreviewRef.current) return;
    loadingPreviewRef.current = true;
    setImageReady(false);
    try {
      const b64 = await invoke<string>("get_snip_preview");
      setPreviewSrc(`data:image/jpeg;base64,${b64}`);
    } catch {
      setPreviewSrc(null);
    } finally {
      loadingPreviewRef.current = false;
    }
  }, [inDesktop]);

  useEffect(() => {
    void loadPreview();
    if (!inDesktop) return;
    const unlistenPromise = listen<string | null>(
      "vergil://snip-started",
      (event) => {
        setSubmitting(false);
        setDragStart(null);
        setDragCurrent(null);
        setErrorMsg(null);
        setImageReady(false);
        if (typeof event.payload === "string" && event.payload.length > 0) {
          setPreviewSrc(`data:image/jpeg;base64,${event.payload}`);
        } else {
          void loadPreview();
        }
      },
    );
    return () => {
      void unlistenPromise.then((unlisten) => unlisten());
    };
  }, [inDesktop, loadPreview]);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        void handleCancel();
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [handleCancel]);

  const handleMouseDown = (e: React.MouseEvent<HTMLDivElement>) => {
    if (e.button !== 0 || submitting) return;
    setErrorMsg(null);
    const pt = { x: e.clientX, y: e.clientY };
    setDragStart(pt);
    setDragCurrent(pt);
  };

  const handleMouseMove = (e: React.MouseEvent<HTMLDivElement>) => {
    if (!dragStart || submitting) return;
    setDragCurrent({ x: e.clientX, y: e.clientY });
  };

  const handleMouseUp = async () => {
    if (!dragStart || !dragCurrent || submitting) return;
    const rect = computeRect(dragStart, dragCurrent);
    setDragStart(null);
    setDragCurrent(null);

    if (rect.width < MIN_SELECTION_PX || rect.height < MIN_SELECTION_PX) {
      setErrorMsg("Vùng chọn quá nhỏ, vui lòng kéo chọn vùng lớn hơn.");
      return;
    }

    if (!inDesktop) return;

    setSubmitting(true);
    setPreviewSrc(null);
    try {
      await invoke("complete_snip_capture", {
        x: rect.x,
        y: rect.y,
        width: rect.width,
        height: rect.height,
      });
    } catch (err) {
      setErrorMsg(
        err instanceof Error ? err.message : "Không thể chụp vùng màn hình.",
      );
    } finally {
      setSubmitting(false);
    }
  };

  const selection =
    dragStart && dragCurrent ? computeRect(dragStart, dragCurrent) : null;

  return (
    <div
      ref={rootRef}
      tabIndex={-1}
      className="fixed inset-0 select-none cursor-crosshair bg-transparent overflow-hidden outline-none"
      onMouseDown={handleMouseDown}
      onMouseMove={handleMouseMove}
      onMouseUp={() => void handleMouseUp()}
      onContextMenu={(e) => {
        e.preventDefault();
        void handleCancel();
      }}
    >
      {!imageReady && (
        <div className="pointer-events-none fixed inset-0 z-10 flex items-center justify-center bg-transparent">
          <div className="flex items-center gap-2.5 rounded-2xl border border-white/20 bg-zinc-950/94 px-4 py-2.5 shadow-2xl">
            <div className="flex h-7 w-7 items-center justify-center rounded-lg border border-white/25 bg-white/10 animate-pulse">
              <Camera className="h-3.5 w-3.5 text-white" />
            </div>
            <span className="text-xs font-semibold tracking-wide text-white">
              Vergil Snip
            </span>
          </div>
        </div>
      )}

      {previewSrc && (
        <img
          src={previewSrc}
          alt=""
          draggable={false}
          onLoad={(e) => {
            const imgEl = e.currentTarget;
            void (async () => {
              if (typeof imgEl.decode === "function") {
                await imgEl.decode().catch(() => {});
              }
              setImageReady(true);
              rootRef.current?.focus();
              if (inDesktop) {
                await invoke("show_snip_window").catch(() => {
                  void handleCancel();
                });
              }
            })();
          }}
          onError={() => {
            void handleCancel();
          }}
          className={`pointer-events-none fixed inset-0 h-full w-full object-fill brightness-60 ${
            imageReady ? "opacity-100" : "opacity-0"
          }`}
        />
      )}
      <div
        className="pointer-events-auto fixed top-4 left-1/2 -translate-x-1/2 z-20 flex items-center gap-3 rounded-full bg-slate-900/90 px-4 py-2 text-xs font-medium text-white shadow-lg border border-white/15"
        onMouseDown={(e) => e.stopPropagation()}
      >
        <span>
          {submitting
            ? "Đang phân tích ảnh chụp..."
            : "Kéo chọn vùng khung chat hoặc ảnh bill • Nhấn Esc hoặc chuột phải để hủy"}
        </span>
        <button
          type="button"
          onClick={() => void handleCancel()}
          className="rounded-full bg-white/15 px-2.5 py-0.5 text-xs hover:bg-white/25 transition-colors"
        >
          Hủy
        </button>
      </div>

      {errorMsg && (
        <div
          className="pointer-events-auto fixed top-16 left-1/2 -translate-x-1/2 z-20 rounded-lg bg-red-600/95 px-3.5 py-1.5 text-xs font-medium text-white shadow-md"
          onMouseDown={(e) => e.stopPropagation()}
        >
          {errorMsg}
        </div>
      )}

      {selection && selection.width > 0 && selection.height > 0 && (
        <>
          {previewSrc && (
            <img
              src={previewSrc}
              alt=""
              draggable={false}
              className="pointer-events-none fixed inset-0 h-full w-full object-fill"
              style={{
                clipPath: `inset(${selection.y}px ${window.innerWidth - (selection.x + selection.width)}px ${window.innerHeight - (selection.y + selection.height)}px ${selection.x}px)`,
              }}
            />
          )}
          <div
            className="pointer-events-none fixed z-10 border-2 border-sky-400"
            style={{
              left: selection.x,
              top: selection.y,
              width: selection.width,
              height: selection.height,
            }}
          >
            <span className="absolute -bottom-6 left-0 rounded bg-slate-900/90 px-1.5 py-0.5 text-[11px] font-mono text-white">
              {Math.round(selection.width)} × {Math.round(selection.height)}
            </span>
          </div>
        </>
      )}
    </div>
  );
}
