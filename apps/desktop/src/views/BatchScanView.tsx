import {
  AlertCircle,
  ArrowRight,
  ChevronDown,
  ClipboardPaste,
  FileText,
  FileWarning,
  Globe,
  Image as ImageIcon,
  Loader2,
  MessageSquare,
  Pause,
  Play,
  RotateCcw,
  ShieldAlert,
  ShieldCheck,
  Trash2,
  Upload,
  X,
} from "lucide-react";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ChangeEvent,
  type DragEvent,
  type FormEvent,
} from "react";
import {
  VergilApiError,
  isTauriRuntime,
  type DesktopControlClient,
  type ScanReport,
  type VergilClient,
} from "@vergil/contracts";
import { RiskBadge } from "../components/RiskBadge.js";
import { ScanResultCard } from "../components/ScanResultCard.js";
import {
  classifyFileKind,
  extractFileNameFromPath,
  formatFileSize,
  inspectBrowserFileForWebScan,
  MAX_CONCURRENT_SCANS,
  MAX_QUEUE_ITEMS,
  parsePastedText,
  prepareBrowserImage,
  type BatchFileKind,
} from "../lib/batchMedia.js";

interface Props {
  client: VergilClient;
  desktopClient: DesktopControlClient | null;
  onOpenProviders: () => void;
}

export type BatchItemSource =
  | {
      kind: "LOCAL_PATH";
      filePath: string;
      fileKind: BatchFileKind;
    }
  | {
      kind: "IMAGE_BLOB";
      blob: Blob;
      previewUrl: string;
      fileKind: "IMAGE";
    }
  | {
      kind: "BROWSER_FILE";
      file: File;
      fileKind: BatchFileKind;
    }
  | {
      kind: "URL";
      url: string;
    }
  | {
      kind: "CHAT_TEXT";
      text: string;
    };

export type BatchItemStatus = "QUEUED" | "SCANNING" | "DONE" | "ERROR";
export type BatchFilter = "ALL" | "FLAGGED" | "SAFE" | "PENDING_OR_ERROR";

export interface BatchQueueItem {
  id: string;
  label: string;
  sizeBytes?: number;
  source: BatchItemSource;
  status: BatchItemStatus;
  report?: ScanReport;
  previewImageDataUrl?: string | null;
  error?: string;
  trashed?: boolean;
  addedAt: number;
}

// Preserve queue state across tab switches inside the desktop/web session.
let cachedQueueItems: BatchQueueItem[] = [];
let cachedAutoScan = true;
let cachedSharedNote = "";
let itemSequence = 0;

export function resetBatchScanStore(): void {
  for (const item of cachedQueueItems) {
    if (
      item.source.kind === "IMAGE_BLOB" &&
      item.source.previewUrl.startsWith("blob:")
    ) {
      try {
        URL.revokeObjectURL(item.source.previewUrl);
      } catch {
        // Ignore cleanup failure in non-browser test envs.
      }
    }
  }
  cachedQueueItems = [];
  cachedAutoScan = true;
  cachedSharedNote = "";
  itemSequence = 0;
}

function nextItemId(): string {
  itemSequence += 1;
  return `batch-${Date.now()}-${itemSequence}`;
}

function formatErrorMessage(err: unknown): string {
  if (err instanceof VergilApiError) {
    return `${err.code}: ${err.message}`;
  }
  if (typeof err === "string" && err.trim().length > 0) {
    return err.trim();
  }
  if (err instanceof Error && err.message.trim().length > 0) {
    return err.message.trim();
  }
  return "Không thể phân tích mục này.";
}

function buildSourcePreviewUrl(blob: Blob): string {
  if (typeof URL !== "undefined" && typeof URL.createObjectURL === "function") {
    return URL.createObjectURL(blob);
  }
  return "";
}

function sourceTypeBadge(source: BatchItemSource): string {
  switch (source.kind) {
    case "LOCAL_PATH":
    case "BROWSER_FILE": {
      if (source.fileKind === "IMAGE") return "Ảnh";
      if (source.fileKind === "PDF") return "PDF";
      if (source.fileKind === "TEXT_SCRIPT") return "Văn bản / Script";
      if (source.fileKind === "EXECUTABLE") return "Tệp thực thi";
      return "Tệp";
    }
    case "IMAGE_BLOB":
      return "Ảnh dán";
    case "URL":
      return "URL";
    case "CHAT_TEXT":
      return "Tin nhắn";
  }
}

function withoutError(item: BatchQueueItem): BatchQueueItem {
  if (item.error === undefined) return item;
  const copy: BatchQueueItem = { ...item };
  delete copy.error;
  return copy;
}

function isRiskFlagged(report?: ScanReport): boolean {
  return (
    report !== undefined &&
    (report.riskLevel === "CRITICAL" ||
      report.riskLevel === "HIGH" ||
      report.riskLevel === "MEDIUM")
  );
}

export function BatchScanView({ client, desktopClient, onOpenProviders }: Props) {
  const [items, setItems] = useState<BatchQueueItem[]>(() => cachedQueueItems);
  const [autoScan, setAutoScan] = useState<boolean>(() => cachedAutoScan);
  const [paused, setPaused] = useState<boolean>(false);
  const [sharedNote, setSharedNote] = useState<string>(() => cachedSharedNote);
  const [quickInput, setQuickInput] = useState<string>("");
  const [filter, setFilter] = useState<BatchFilter>("ALL");
  const [expandedId, setExpandedId] = useState<string | null>(null);
  const [confirmTrashId, setConfirmTrashId] = useState<string | null>(null);
  const [trashingId, setTrashingId] = useState<string | null>(null);
  const [isDraggingOver, setIsDraggingOver] = useState<boolean>(false);
  const [notice, setNotice] = useState<string | null>(null);

  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const itemsRef = useRef<BatchQueueItem[]>(items);
  const inFlightIdsRef = useRef<Set<string>>(new Set());
  const cancelledIdsRef = useRef<Set<string>>(new Set());
  const sharedNoteRef = useRef<string>(sharedNote);
  const unmountedRef = useRef<boolean>(false);

  itemsRef.current = items;
  sharedNoteRef.current = sharedNote;

  useEffect(() => {
    unmountedRef.current = false;
    return () => {
      unmountedRef.current = true;
    };
  }, []);

  useEffect(() => {
    cachedQueueItems = items;
  }, [items]);

  useEffect(() => {
    cachedAutoScan = autoScan;
  }, [autoScan]);

  useEffect(() => {
    cachedSharedNote = sharedNote;
  }, [sharedNote]);

  const updateItems = useCallback(
    (updater: (prev: BatchQueueItem[]) => BatchQueueItem[]) => {
      setItems((prev) => {
        const next = updater(prev);
        cachedQueueItems = next;
        itemsRef.current = next;
        return next;
      });
    },
    [],
  );

  const appendQueueEntries = useCallback(
    (incoming: BatchQueueItem[], dedupePaths = false) => {
      if (incoming.length === 0) return;
      let droppedForCap = 0;
      let skippedDupes = 0;

      updateItems((prev) => {
        const next = [...prev];
        const existingPaths = new Set(
          prev
            .map((it) =>
              it.source.kind === "LOCAL_PATH" ? it.source.filePath : null,
            )
            .filter((p): p is string => p !== null),
        );

        for (const candidate of incoming) {
          if (
            dedupePaths &&
            candidate.source.kind === "LOCAL_PATH" &&
            existingPaths.has(candidate.source.filePath)
          ) {
            skippedDupes += 1;
            continue;
          }
          if (next.length >= MAX_QUEUE_ITEMS) {
            droppedForCap += 1;
            if (
              candidate.source.kind === "IMAGE_BLOB" &&
              candidate.source.previewUrl.startsWith("blob:")
            ) {
              try {
                URL.revokeObjectURL(candidate.source.previewUrl);
              } catch {
                // Ignore.
              }
            }
            continue;
          }
          if (candidate.source.kind === "LOCAL_PATH") {
            existingPaths.add(candidate.source.filePath);
          }
          next.push(candidate);
        }
        return next;
      });

      if (droppedForCap > 0) {
        setNotice(
          `Hàng đợi tối đa ${MAX_QUEUE_ITEMS} mục cùng lúc. Đã bỏ qua ${droppedForCap} mục vượt giới hạn.`,
        );
      } else if (skippedDupes > 0) {
        setNotice(`Đã bỏ qua ${skippedDupes} tệp trùng đang có trong danh sách.`);
      } else {
        setNotice(null);
      }
    },
    [updateItems],
  );

  const enqueueFiles = useCallback(
    (fileList: FileList | File[]) => {
      const files = Array.from(fileList);
      if (files.length === 0) return;

      const entries: BatchQueueItem[] = files.map((file) => {
        const fileName = file.name.trim() || "tep-khong-ten";
        const fileKind = classifyFileKind(fileName, file.type);
        if (fileKind === "IMAGE") {
          return {
            id: nextItemId(),
            label: fileName,
            sizeBytes: file.size,
            source: {
              kind: "IMAGE_BLOB",
              blob: file,
              previewUrl: buildSourcePreviewUrl(file),
              fileKind: "IMAGE",
            },
            status: "QUEUED",
            addedAt: Date.now(),
          };
        }
        return {
          id: nextItemId(),
          label: fileName,
          sizeBytes: file.size,
          source: {
            kind: "BROWSER_FILE",
            file,
            fileKind,
          },
          status: "QUEUED",
          addedAt: Date.now(),
        };
      });

      appendQueueEntries(entries);
    },
    [appendQueueEntries],
  );

  const enqueueLocalPaths = useCallback(
    (paths: string[]) => {
      const cleaned = paths.map((p) => p.trim()).filter((p) => p.length > 0);
      if (cleaned.length === 0) return;

      const entries: BatchQueueItem[] = cleaned.map((filePath) => {
        const name = extractFileNameFromPath(filePath);
        return {
          id: nextItemId(),
          label: name,
          source: {
            kind: "LOCAL_PATH",
            filePath,
            fileKind: classifyFileKind(name),
          },
          status: "QUEUED",
          addedAt: Date.now(),
        };
      });

      appendQueueEntries(entries, true);
    },
    [appendQueueEntries],
  );

  const enqueueTextPayload = useCallback(
    (raw: string): boolean => {
      const parsed = parsePastedText(raw);
      if (!parsed) return false;
      const now = Date.now();
      if (parsed.kind === "URLS") {
        const entries: BatchQueueItem[] = parsed.urls.map((url) => ({
          id: nextItemId(),
          label: url,
          source: { kind: "URL", url },
          status: "QUEUED",
          addedAt: now,
        }));
        appendQueueEntries(entries);
        return true;
      }

      const firstLine = parsed.text.split(/\r?\n/)[0]?.trim() || parsed.text;
      const preview =
        firstLine.length > 90 ? `${firstLine.slice(0, 90)}…` : firstLine;
      appendQueueEntries([
        {
          id: nextItemId(),
          label: preview,
          source: { kind: "CHAT_TEXT", text: parsed.text },
          status: "QUEUED",
          addedAt: now,
        },
      ]);
      return true;
    },
    [appendQueueEntries],
  );

  const executeItem = useCallback(
    async (item: BatchQueueItem) => {
      const note = sharedNoteRef.current.trim() || undefined;
      try {
        let report: ScanReport;
        let previewImageDataUrl: string | null | undefined;

        if (item.source.kind === "LOCAL_PATH") {
          if (!desktopClient) {
            throw new Error("Đường dẫn tệp cục bộ chỉ khả dụng trên Vergil Desktop.");
          }
          const result = await desktopClient.scanLocalFilePath(
            item.source.filePath,
            note,
          );
          report = result.report;
          previewImageDataUrl = result.previewImageDataUrl;
        } else if (item.source.kind === "IMAGE_BLOB") {
          const prepared = await prepareBrowserImage(item.source.blob);
          previewImageDataUrl = item.source.previewUrl || prepared.dataUrl;
          if (desktopClient) {
            report = await desktopClient.scanManualImage(
              prepared.base64,
              item.label,
              note,
            );
          } else {
            report = await client.createScan({
              channel: "CHAT_IMAGE",
              input: {
                type: "CHAT",
                imageBase64: prepared.base64,
                text: note,
                sourceApp: "ManualDropzone",
              },
            });
          }
        } else if (item.source.kind === "BROWSER_FILE") {
          const inspected = await inspectBrowserFileForWebScan(
            item.source.file,
            note,
          );
          report = await client.createScan({
            channel: "FILE_DOWNLOAD",
            input: {
              type: "FILE",
              fileName: inspected.fileName,
              sha256: inspected.sha256,
              extractedUrls: inspected.extractedUrls,
              extractedPdfText: inspected.extractedText,
              isDoubleExtension: inspected.isDoubleExtension,
            },
          });
        } else if (item.source.kind === "URL") {
          report = await client.createScan({
            channel: "WEB_URL",
            input: { type: "URL", url: item.source.url },
          });
        } else {
          report = await client.createScan({
            channel: "CHAT_TEXT",
            input: {
              type: "CHAT",
              text: note ? `${note}\n\n${item.source.text}` : item.source.text,
              sourceApp: "ManualDropzone",
            },
          });
        }

        if (unmountedRef.current || cancelledIdsRef.current.has(item.id)) {
          return;
        }

        updateItems((prev) =>
          prev.map((curr) => {
            if (curr.id !== item.id) return curr;
            const nextPreview =
              previewImageDataUrl ?? curr.previewImageDataUrl;
            return {
              ...withoutError(curr),
              status: "DONE",
              report,
              ...(nextPreview !== undefined
                ? { previewImageDataUrl: nextPreview }
                : {}),
            };
          }),
        );
        setExpandedId((curr) => curr ?? (isRiskFlagged(report) ? item.id : null));
      } catch (err: unknown) {
        if (unmountedRef.current || cancelledIdsRef.current.has(item.id)) {
          return;
        }
        updateItems((prev) =>
          prev.map((curr) =>
            curr.id === item.id
              ? {
                  ...curr,
                  status: "ERROR",
                  error: formatErrorMessage(err),
                }
              : curr,
          ),
        );
      } finally {
        inFlightIdsRef.current.delete(item.id);
      }
    },
    [client, desktopClient, updateItems],
  );

  // Dispatch queued items up to MAX_CONCURRENT_SCANS = 2 whenever queue changes.
  useEffect(() => {
    if (!autoScan || paused) return;

    const availableSlots = MAX_CONCURRENT_SCANS - inFlightIdsRef.current.size;
    if (availableSlots <= 0) return;

    const toLaunch = items
      .filter(
        (it) => it.status === "QUEUED" && !inFlightIdsRef.current.has(it.id),
      )
      .slice(0, availableSlots);

    if (toLaunch.length === 0) return;

    const launchIds = new Set(toLaunch.map((it) => it.id));
    for (const id of launchIds) {
      inFlightIdsRef.current.add(id);
      cancelledIdsRef.current.delete(id);
    }

    updateItems((prev) =>
      prev.map((curr) =>
        launchIds.has(curr.id)
          ? { ...withoutError(curr), status: "SCANNING" }
          : curr,
      ),
    );

    for (const item of toLaunch) {
      void executeItem(item);
    }
  }, [items, autoScan, paused, executeItem, updateItems]);

  // Listen for native Tauri drag-drop on Desktop.
  useEffect(() => {
    if (!desktopClient || !isTauriRuntime()) return;
    let active = true;
    let unlisten: (() => void) | undefined;

    try {
      void getCurrentWebview()
        .onDragDropEvent((event) => {
          if (!active) return;
          if (event.payload.type === "enter" || event.payload.type === "over") {
            setIsDraggingOver(true);
          } else if (event.payload.type === "leave") {
            setIsDraggingOver(false);
          } else if (event.payload.type === "drop") {
            setIsDraggingOver(false);
            enqueueLocalPaths(event.payload.paths);
          }
        })
        .then((fn) => {
          if (active) {
            unlisten = fn;
          } else {
            fn();
          }
        })
        .catch(() => {});
    } catch {
      // Safe fallback when Webview API is unavailable.
    }

    return () => {
      active = false;
      if (unlisten) unlisten();
    };
  }, [desktopClient, enqueueLocalPaths]);

  // Global Ctrl+V paste handler for cumulative images (and URLs/chat text outside inputs).
  useEffect(() => {
    const handlePaste = (event: ClipboardEvent) => {
      const clipboard = event.clipboardData;
      if (!clipboard) return;

      const pastedFiles: File[] = [];
      const itemsList = Array.from(clipboard.items ?? []);
      for (const item of itemsList) {
        if (item.kind === "file") {
          const file = item.getAsFile();
          if (file) pastedFiles.push(file);
        }
      }

      if (pastedFiles.length === 0 && clipboard.files && clipboard.files.length > 0) {
        pastedFiles.push(...Array.from(clipboard.files));
      }

      if (pastedFiles.length > 0) {
        event.preventDefault();
        enqueueFiles(pastedFiles);
        return;
      }

      const activeTag = document.activeElement?.tagName.toLowerCase();
      if (activeTag === "input" || activeTag === "textarea") {
        return;
      }

      const plainText = clipboard.getData("text/plain");
      if (plainText && enqueueTextPayload(plainText)) {
        event.preventDefault();
      }
    };

    window.addEventListener("paste", handlePaste);
    return () => window.removeEventListener("paste", handlePaste);
  }, [enqueueFiles, enqueueTextPayload]);

  function handleHtmlDragOver(event: DragEvent<HTMLDivElement>) {
    event.preventDefault();
    event.stopPropagation();
    setIsDraggingOver(true);
  }

  function handleHtmlDragLeave(event: DragEvent<HTMLDivElement>) {
    event.preventDefault();
    event.stopPropagation();
    setIsDraggingOver(false);
  }

  function handleHtmlDrop(event: DragEvent<HTMLDivElement>) {
    event.preventDefault();
    event.stopPropagation();
    setIsDraggingOver(false);
    if (event.dataTransfer.files && event.dataTransfer.files.length > 0) {
      enqueueFiles(event.dataTransfer.files);
      return;
    }
    const text = event.dataTransfer.getData("text/plain");
    if (text) {
      enqueueTextPayload(text);
    }
  }

  function handleFileInputChange(event: ChangeEvent<HTMLInputElement>) {
    if (event.target.files && event.target.files.length > 0) {
      enqueueFiles(event.target.files);
      event.target.value = "";
    }
  }

  function handleQuickInputSubmit(event: FormEvent) {
    event.preventDefault();
    if (!quickInput.trim()) return;
    if (enqueueTextPayload(quickInput)) {
      setQuickInput("");
    }
  }

  function handleRetryItem(item: BatchQueueItem) {
    cancelledIdsRef.current.delete(item.id);
    setPaused(false);
    setAutoScan(true);
    updateItems((prev) =>
      prev.map((curr) =>
        curr.id === item.id ? { ...withoutError(curr), status: "QUEUED" } : curr,
      ),
    );
  }

  function handleRemoveItem(item: BatchQueueItem) {
    cancelledIdsRef.current.add(item.id);
    inFlightIdsRef.current.delete(item.id);
    if (
      item.source.kind === "IMAGE_BLOB" &&
      item.source.previewUrl.startsWith("blob:")
    ) {
      try {
        URL.revokeObjectURL(item.source.previewUrl);
      } catch {
        // Ignore.
      }
    }
    updateItems((prev) => prev.filter((curr) => curr.id !== item.id));
    if (expandedId === item.id) setExpandedId(null);
    if (confirmTrashId === item.id) setConfirmTrashId(null);
  }

  function handleClearCompleted() {
    updateItems((prev) => {
      for (const curr of prev) {
        if (
          curr.status === "DONE" &&
          curr.source.kind === "IMAGE_BLOB" &&
          curr.source.previewUrl.startsWith("blob:")
        ) {
          try {
            URL.revokeObjectURL(curr.source.previewUrl);
          } catch {
            // Ignore.
          }
        }
      }
      return prev.filter((curr) => curr.status !== "DONE");
    });
    setConfirmTrashId(null);
  }

  function handleClearAll() {
    for (const curr of itemsRef.current) {
      cancelledIdsRef.current.add(curr.id);
    }
    inFlightIdsRef.current.clear();
    resetBatchScanStore();
    setItems([]);
    setExpandedId(null);
    setConfirmTrashId(null);
    setNotice(null);
  }

  async function handleTrashFile(item: BatchQueueItem) {
    if (!desktopClient || item.source.kind !== "LOCAL_PATH") return;
    setTrashingId(item.id);
    try {
      await desktopClient.trashLocalFile(item.source.filePath, true);
      setConfirmTrashId(null);
      updateItems((prev) =>
        prev.map((curr) =>
          curr.id === item.id ? { ...curr, trashed: true } : curr,
        ),
      );
      setNotice(`Đã chuyển tệp "${item.label}" vào Thùng rác.`);
    } catch (err: unknown) {
      setNotice(formatErrorMessage(err));
    } finally {
      setTrashingId(null);
    }
  }

  function handleStartAll() {
    setPaused(false);
    setAutoScan(true);
    // Effect will immediately start up to MAX_CONCURRENT_SCANS queued items.
  }

  const stats = useMemo(() => {
    let active = 0;
    let queued = 0;
    let highOrCritical = 0;
    let medium = 0;
    let safe = 0;
    let error = 0;

    for (const item of items) {
      if (item.status === "SCANNING") active += 1;
      else if (item.status === "QUEUED") queued += 1;
      else if (item.status === "ERROR") error += 1;
      else if (item.report) {
        if (item.report.riskLevel === "CRITICAL" || item.report.riskLevel === "HIGH") {
          highOrCritical += 1;
        } else if (item.report.riskLevel === "MEDIUM") {
          medium += 1;
        } else {
          safe += 1;
        }
      }
    }

    return {
      total: items.length,
      active,
      queued,
      highOrCritical,
      medium,
      safe,
      error,
    };
  }, [items]);

  const filteredItems = useMemo(() => {
    if (filter === "FLAGGED") {
      return items.filter((it) => it.status === "DONE" && isRiskFlagged(it.report));
    }
    if (filter === "SAFE") {
      return items.filter((it) => it.status === "DONE" && !isRiskFlagged(it.report));
    }
    if (filter === "PENDING_OR_ERROR") {
      return items.filter(
        (it) =>
          it.status === "QUEUED" ||
          it.status === "SCANNING" ||
          it.status === "ERROR",
      );
    }
    return items;
  }, [items, filter]);

  return (
    <div className="space-y-4">
      {/* 1. Batch Dropzone & Multi-Paste Card */}
      <section className="space-y-3 rounded-lg border border-zinc-200 bg-white p-5 dark:border-zinc-800 dark:bg-zinc-900">
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div className="space-y-0.5">
            <h2 className="text-sm font-semibold text-zinc-900">
              Dán nhiều ảnh &amp; Kéo thả tệp tự do
            </h2>
            <p className="text-xs text-zinc-500">
              Bấm <kbd className="rounded border border-zinc-300 bg-zinc-50 px-1.5 py-0.5 font-mono text-[10px] text-zinc-700">Ctrl+V</kbd> nhiều lần liên tiếp để thêm nhiều ảnh chụp, hóa đơn, mã QR — hoặc kéo thả hàng loạt tệp tin từ máy tính.
            </p>
          </div>

          <div className="flex items-center gap-2">
            <span className="text-xs text-zinc-600">Tự quét ngay</span>
            <button
              type="button"
              role="switch"
              aria-checked={autoScan}
              aria-label="Tự quét ngay khi thêm vào danh sách"
              onClick={() => {
                const next = !autoScan;
                setAutoScan(next);
                if (next) setPaused(false);
              }}
              className={`win-toggle relative inline-flex h-5 w-9 shrink-0 cursor-pointer items-center rounded-full transition-colors ${
                autoScan ? "bg-zinc-900" : "bg-zinc-300 dark:bg-zinc-700"
              }`}
            >
              <span
                className={`inline-block h-3.5 w-3.5 transform rounded-full bg-white transition-transform ${
                  autoScan ? "translate-x-4.5" : "translate-x-1"
                }`}
              />
            </button>
          </div>
        </div>

        <div
          role="region"
          aria-label="Vùng kéo thả tệp và dán ảnh hàng loạt"
          onDragEnter={handleHtmlDragOver}
          onDragOver={handleHtmlDragOver}
          onDragLeave={handleHtmlDragLeave}
          onDrop={handleHtmlDrop}
          className={`flex flex-col items-center justify-center rounded-lg border-2 border-dashed px-5 py-7 text-center transition-colors ${
            isDraggingOver
              ? "border-zinc-900 bg-zinc-100/80 dark:border-zinc-200 dark:bg-zinc-800/70"
              : "border-zinc-300 bg-zinc-50/60 hover:border-zinc-400 dark:border-zinc-700 dark:bg-zinc-950/30"
          }`}
        >
          <div className="flex items-center gap-2 text-zinc-700">
            <Upload className="h-5 w-5" aria-hidden="true" />
            <ClipboardPaste className="h-5 w-5" aria-hidden="true" />
          </div>
          <p className="mt-2.5 text-sm font-medium text-zinc-900">
            {isDraggingOver
              ? "Thả tệp hoặc ảnh vào đây để thêm vào hàng đợi"
              : "Kéo thả nhiều tệp / ảnh vào đây, hoặc bấm Ctrl+V để dán liên tiếp"}
          </p>
          <p className="mt-1 max-w-xl text-xs text-zinc-500">
            Hỗ trợ ảnh (PNG, JPG, WebP), PDF, văn bản/script (.txt, .html, .eml, .ps1, .bat, .js) và kiểm tra ngụy trang tệp thực thi (.exe, .lnk, .apk). Tối đa {MAX_QUEUE_ITEMS} mục mỗi đợt, chạy {MAX_CONCURRENT_SCANS} luồng song song.
          </p>

          <div className="mt-4 flex flex-wrap items-center justify-center gap-2">
            <input
              ref={fileInputRef}
              type="file"
              multiple
              aria-label="Chọn nhiều ảnh hoặc tệp tin"
              accept="image/png,image/jpeg,image/webp,.pdf,.txt,.csv,.md,.html,.htm,.eml,.json,.xml,.log,.bat,.cmd,.ps1,.vbs,.js,.exe,.lnk,.msi,.apk,.zip,.docx,.xlsx"
              onChange={handleFileInputChange}
              className="hidden"
            />
            <button
              type="button"
              onClick={() => fileInputRef.current?.click()}
              className="btn-accent inline-flex cursor-pointer items-center gap-1.5 rounded-md px-3.5 py-2 text-xs font-medium"
            >
              <Upload className="h-3.5 w-3.5" aria-hidden="true" />
              <span>Chọn nhiều ảnh / tệp</span>
            </button>
          </div>
        </div>

        {/* Shared context note + Quick URL / chat paste form */}
        <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
          <form onSubmit={handleQuickInputSubmit} className="space-y-1">
            <label
              htmlFor="batch-quick-text"
              className="block text-xs font-medium text-zinc-700"
            >
              Thêm nhanh URL hoặc đoạn tin nhắn (mỗi dòng 1 link để tách nhiều mục)
            </label>
            <div className="flex gap-2">
              <textarea
                id="batch-quick-text"
                rows={2}
                value={quickInput}
                onChange={(e) => setQuickInput(e.target.value)}
                placeholder="https://momo-vn.com/qua hoặc dán đoạn chat nghi ngờ..."
                className="min-w-0 flex-1 rounded-md border border-zinc-300 bg-white px-3 py-1.5 text-xs text-zinc-900 placeholder:text-zinc-400 focus:border-zinc-900 focus:ring-2 focus:ring-zinc-900/10 focus:outline-none"
              />
              <button
                type="submit"
                disabled={!quickInput.trim()}
                className="shrink-0 cursor-pointer self-end rounded-md border border-zinc-300 bg-white px-3 py-2 text-xs font-medium text-zinc-800 transition-colors hover:bg-zinc-50 disabled:cursor-not-allowed disabled:opacity-50"
              >
                Thêm
              </button>
            </div>
          </form>

          <div className="space-y-1">
            <label
              htmlFor="batch-shared-note"
              className="block text-xs font-medium text-zinc-700"
            >
              Ngữ cảnh kèm theo cho ảnh / tệp (tùy chọn)
            </label>
            <input
              id="batch-shared-note"
              type="text"
              value={sharedNote}
              onChange={(e) => setSharedNote(e.target.value)}
              placeholder="Ví dụ: Người lạ nhắn Zalo gửi hóa đơn và link xác minh..."
              className="w-full rounded-md border border-zinc-300 bg-white px-3 py-2 text-xs text-zinc-900 placeholder:text-zinc-400 focus:border-zinc-900 focus:ring-2 focus:ring-zinc-900/10 focus:outline-none"
            />
          </div>
        </div>

        {notice && (
          <div
            role="status"
            className="flex items-center justify-between gap-2 rounded-md border border-amber-200 bg-amber-50 px-3 py-2 text-xs text-amber-900"
          >
            <span>{notice}</span>
            <button
              type="button"
              onClick={() => setNotice(null)}
              aria-label="Đóng thông báo"
              className="cursor-pointer text-amber-700 hover:text-amber-950"
            >
              <X className="h-3.5 w-3.5" aria-hidden="true" />
            </button>
          </div>
        )}
      </section>

      {/* 2. Summary KPI Strip & Queue Controls */}
      {items.length > 0 && (
        <section className="space-y-3 rounded-lg border border-zinc-200 bg-white p-4 dark:border-zinc-800 dark:bg-zinc-900">
          <div className="grid grid-cols-2 gap-2.5 sm:grid-cols-3 lg:grid-cols-6">
            <div className="rounded-md border border-zinc-200 bg-zinc-50/70 px-3 py-2">
              <p className="text-[11px] font-medium text-zinc-500">Tổng mục</p>
              <p className="font-mono text-lg font-bold text-zinc-900 tabular-nums">
                {stats.total}
              </p>
            </div>
            <div className="rounded-md border border-zinc-200 bg-zinc-50/70 px-3 py-2">
              <p className="text-[11px] font-medium text-zinc-500">Đang quét / Chờ</p>
              <p className="font-mono text-lg font-bold text-zinc-900 tabular-nums">
                {stats.active + stats.queued}
              </p>
            </div>
            <div className="rounded-md border border-rose-200 bg-rose-50/60 px-3 py-2">
              <p className="text-[11px] font-medium text-rose-700">Nguy hiểm &amp; Cao</p>
              <p className="font-mono text-lg font-bold text-rose-700 tabular-nums">
                {stats.highOrCritical}
              </p>
            </div>
            <div className="rounded-md border border-amber-200 bg-amber-50/60 px-3 py-2">
              <p className="text-[11px] font-medium text-amber-800">Trung bình</p>
              <p className="font-mono text-lg font-bold text-amber-800 tabular-nums">
                {stats.medium}
              </p>
            </div>
            <div className="rounded-md border border-emerald-200 bg-emerald-50/60 px-3 py-2">
              <p className="text-[11px] font-medium text-emerald-700">An toàn</p>
              <p className="font-mono text-lg font-bold text-emerald-700 tabular-nums">
                {stats.safe}
              </p>
            </div>
            <div className="rounded-md border border-zinc-200 bg-zinc-50/70 px-3 py-2">
              <p className="text-[11px] font-medium text-zinc-500">Lỗi</p>
              <p className="font-mono text-lg font-bold text-zinc-700 tabular-nums">
                {stats.error}
              </p>
            </div>
          </div>

          <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
            <div className="flex flex-wrap items-center gap-1" role="group" aria-label="Lọc danh sách kiểm tra">
              {(
                [
                  { id: "ALL" as const, label: `Tất cả (${items.length})` },
                  {
                    id: "FLAGGED" as const,
                    label: `Cảnh báo (${stats.highOrCritical + stats.medium})`,
                  },
                  { id: "SAFE" as const, label: `An toàn (${stats.safe})` },
                  {
                    id: "PENDING_OR_ERROR" as const,
                    label: `Chờ & Lỗi (${stats.queued + stats.active + stats.error})`,
                  },
                ]
              ).map((tab) => (
                <button
                  key={tab.id}
                  type="button"
                  aria-pressed={filter === tab.id}
                  onClick={() => setFilter(tab.id)}
                  className={`cursor-pointer rounded-md px-2.5 py-1 text-xs font-medium transition-colors ${
                    filter === tab.id
                      ? "bg-zinc-200 text-zinc-900 dark:bg-zinc-700 dark:text-white"
                      : "text-zinc-500 hover:bg-zinc-100 hover:text-zinc-900"
                  }`}
                >
                  {tab.label}
                </button>
              ))}
            </div>

            <div className="flex flex-wrap items-center gap-2">
              {stats.queued > 0 && (!autoScan || paused) && (
                <button
                  type="button"
                  onClick={handleStartAll}
                  className="btn-accent inline-flex cursor-pointer items-center gap-1.5 rounded-md px-3 py-1.5 text-xs font-medium"
                >
                  <Play className="h-3.5 w-3.5" aria-hidden="true" />
                  <span>Quét tất cả ({stats.queued})</span>
                </button>
              )}
              {stats.queued > 0 && autoScan && !paused && (
                <button
                  type="button"
                  onClick={() => setPaused(true)}
                  className="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-zinc-300 bg-white px-2.5 py-1.5 text-xs font-medium text-zinc-700 hover:bg-zinc-50"
                >
                  <Pause className="h-3.5 w-3.5" aria-hidden="true" />
                  <span>Tạm dừng chờ</span>
                </button>
              )}
              {items.some((it) => it.status === "DONE") && (
                <button
                  type="button"
                  onClick={handleClearCompleted}
                  className="cursor-pointer rounded-md border border-zinc-300 bg-white px-2.5 py-1.5 text-xs font-medium text-zinc-700 hover:bg-zinc-50"
                >
                  Xóa đã xong
                </button>
              )}
              <button
                type="button"
                onClick={handleClearAll}
                className="cursor-pointer rounded-md border border-zinc-300 bg-white px-2.5 py-1.5 text-xs font-medium text-rose-700 hover:bg-rose-50"
              >
                Xóa tất cả
              </button>
            </div>
          </div>
        </section>
      )}

      {/* 3. Queue & Inline Results */}
      {items.length === 0 ? (
        <section
          role="status"
          className="flex flex-col items-center justify-center rounded-lg border border-dashed border-zinc-300 py-10 text-center dark:border-zinc-700"
        >
          <ShieldCheck className="h-6 w-6 text-zinc-400" aria-hidden="true" />
          <p className="mt-2 text-xs font-medium text-zinc-600">
            Chưa có ảnh hoặc tệp nào trong hàng đợi
          </p>
          <p className="mt-1 text-[11px] text-zinc-500">
            Dán ảnh chụp từ Zalo/trình duyệt hoặc kéo thả tệp đáng ngờ vào khung phía trên để bắt đầu.
          </p>
        </section>
      ) : (
        <ul className="space-y-2">
          {filteredItems.map((item) => {
            const isExpanded = expandedId === item.id;
            const thumbUrl =
              item.previewImageDataUrl ||
              (item.source.kind === "IMAGE_BLOB"
                ? item.source.previewUrl
                : null);
            const isDangerousDesktopFile =
              desktopClient !== null &&
              item.source.kind === "LOCAL_PATH" &&
              !item.trashed &&
              item.report !== undefined &&
              (item.report.riskLevel === "CRITICAL" ||
                item.report.riskLevel === "HIGH");

            return (
              <li
                key={item.id}
                className="min-w-0 overflow-hidden rounded-lg border border-zinc-200 bg-white dark:border-zinc-800 dark:bg-zinc-900"
              >
                <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3">
                  <button
                    type="button"
                    disabled={item.status !== "DONE" || !item.report}
                    aria-expanded={
                      item.status === "DONE" && item.report ? isExpanded : undefined
                    }
                    onClick={() => setExpandedId(isExpanded ? null : item.id)}
                    className={`flex min-w-0 flex-1 items-center gap-3 text-left ${
                      item.status === "DONE" && item.report
                        ? "cursor-pointer"
                        : "cursor-default"
                    }`}
                  >
                    <div className="flex h-11 w-11 shrink-0 items-center justify-center overflow-hidden rounded-md border border-zinc-200 bg-zinc-50">
                      {thumbUrl ? (
                        <img
                          src={thumbUrl}
                          alt={item.label}
                          className="h-full w-full object-cover"
                        />
                      ) : item.source.kind === "URL" ? (
                        <Globe className="h-5 w-5 text-zinc-500" aria-hidden="true" />
                      ) : item.source.kind === "CHAT_TEXT" ? (
                        <MessageSquare className="h-5 w-5 text-zinc-500" aria-hidden="true" />
                      ) : item.source.kind === "IMAGE_BLOB" ||
                        ((item.source.kind === "LOCAL_PATH" ||
                          item.source.kind === "BROWSER_FILE") &&
                          item.source.fileKind === "IMAGE") ? (
                        <ImageIcon className="h-5 w-5 text-zinc-500" aria-hidden="true" />
                      ) : item.report &&
                        (item.report.riskLevel === "CRITICAL" ||
                          item.report.riskLevel === "HIGH") ? (
                        <FileWarning className="h-5 w-5 text-rose-600" aria-hidden="true" />
                      ) : (
                        <FileText className="h-5 w-5 text-zinc-500" aria-hidden="true" />
                      )}
                    </div>

                    <div className="min-w-0 flex-1 space-y-0.5">
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="max-w-full truncate font-mono text-xs font-semibold text-zinc-900">
                          {item.label}
                        </span>
                        <span className="rounded bg-zinc-100 px-1.5 py-0.5 text-[10px] font-medium text-zinc-600 dark:bg-zinc-800 dark:text-zinc-300">
                          {sourceTypeBadge(item.source)}
                        </span>
                        {item.sizeBytes !== undefined && (
                          <span className="font-mono text-[10px] text-zinc-400 tabular-nums">
                            {formatFileSize(item.sizeBytes)}
                          </span>
                        )}
                        {item.trashed && (
                          <span className="rounded bg-zinc-200 px-1.5 py-0.5 text-[10px] font-medium text-zinc-700">
                            Đã đưa vào Thùng rác
                          </span>
                        )}
                      </div>
                      <p className="line-clamp-2 break-words text-xs text-zinc-500">
                        {item.status === "QUEUED" && "Đang chờ tới lượt phân tích..."}
                        {item.status === "SCANNING" &&
                          "Đang kiểm tra cục bộ và phân tích đa tác tử..."}
                        {item.status === "ERROR" && (item.error ?? "Lỗi phân tích.")}
                        {item.status === "DONE" && item.report?.headlineVi}
                      </p>
                    </div>
                  </button>

                  <div className="flex shrink-0 items-center gap-2">
                    {item.status === "QUEUED" && (
                      <span className="rounded-md border border-zinc-200 bg-zinc-50 px-2 py-0.5 text-xs text-zinc-600">
                        Chờ
                      </span>
                    )}
                    {item.status === "SCANNING" && (
                      <span className="inline-flex items-center gap-1 rounded-md border border-zinc-200 bg-zinc-50 px-2 py-0.5 text-xs text-zinc-700">
                        <Loader2 className="h-3 w-3 animate-spin" aria-hidden="true" />
                        <span>Đang quét</span>
                      </span>
                    )}
                    {item.status === "DONE" && item.report && (
                      <RiskBadge
                        level={item.report.riskLevel}
                        score={item.report.riskScore}
                      />
                    )}
                    {item.status === "ERROR" && (
                      <>
                        <span className="inline-flex items-center gap-1 rounded-md border border-rose-200 bg-rose-50 px-2 py-0.5 text-xs font-medium text-rose-800">
                          <AlertCircle className="h-3 w-3" aria-hidden="true" />
                          <span>Lỗi</span>
                        </span>
                        <button
                          type="button"
                          onClick={() => handleRetryItem(item)}
                          className="inline-flex cursor-pointer items-center gap-1 rounded-md border border-zinc-300 bg-white px-2 py-1 text-xs font-medium text-zinc-700 hover:bg-zinc-50"
                        >
                          <RotateCcw className="h-3 w-3" aria-hidden="true" />
                          <span>Thử lại</span>
                        </button>
                      </>
                    )}

                    {item.status === "DONE" && item.report && (
                      <button
                        type="button"
                        aria-label={isExpanded ? "Thu gọn chi tiết" : "Xem chi tiết"}
                        onClick={() => setExpandedId(isExpanded ? null : item.id)}
                        className="cursor-pointer rounded-md p-1 text-zinc-500 hover:bg-zinc-100 hover:text-zinc-900"
                      >
                        <ChevronDown
                          className={`h-4 w-4 transition-transform duration-150 ${
                            isExpanded ? "rotate-180" : ""
                          }`}
                          aria-hidden="true"
                        />
                      </button>
                    )}

                    <button
                      type="button"
                      aria-label={`Xóa ${item.label} khỏi danh sách`}
                      onClick={() => handleRemoveItem(item)}
                      className="cursor-pointer rounded-md p-1 text-zinc-400 hover:bg-zinc-100 hover:text-zinc-700"
                    >
                      <X className="h-4 w-4" aria-hidden="true" />
                    </button>
                  </div>
                </div>

                {item.status === "ERROR" &&
                  item.error &&
                  (item.error.includes("AI") ||
                    item.error.includes("SERVICE_UNAVAILABLE") ||
                    item.error.includes("503")) && (
                    <div className="flex flex-wrap items-center justify-between gap-2 border-t border-rose-200 bg-rose-50/70 px-4 py-2 text-xs text-rose-900">
                      <span>Chưa kết nối nhà cung cấp AI hoặc dịch vụ chưa sẵn sàng.</span>
                      <button
                        type="button"
                        onClick={onOpenProviders}
                        className="inline-flex cursor-pointer items-center gap-1 rounded-md border border-rose-300 bg-white px-2.5 py-1 font-medium text-rose-800 hover:bg-rose-100"
                      >
                        <span>Kết nối AI</span>
                        <ArrowRight className="h-3 w-3" aria-hidden="true" />
                      </button>
                    </div>
                  )}

                {isExpanded && item.report && (
                  <div className="space-y-3 border-t border-zinc-200 p-4 dark:border-zinc-800">
                    {isDangerousDesktopFile && (
                      <div className="flex flex-wrap items-center justify-between gap-2 rounded-md border border-rose-200 bg-rose-50 px-3.5 py-2.5 text-xs text-rose-900">
                        <div className="flex items-center gap-2">
                          <ShieldAlert className="h-4 w-4 shrink-0 text-rose-600" aria-hidden="true" />
                          <span>
                            Tệp này đang nằm trên máy tính của bạn và bị gắn cờ rủi ro cao.
                          </span>
                        </div>
                        {confirmTrashId === item.id ? (
                          <div className="flex items-center gap-2">
                            <button
                              type="button"
                              disabled={trashingId === item.id}
                              onClick={() => void handleTrashFile(item)}
                              className="inline-flex cursor-pointer items-center gap-1 rounded-md bg-rose-600 px-2.5 py-1 font-medium text-white hover:bg-rose-700 disabled:opacity-50"
                            >
                              <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
                              <span>Xác nhận đưa vào Thùng rác</span>
                            </button>
                            <button
                              type="button"
                              onClick={() => setConfirmTrashId(null)}
                              className="cursor-pointer rounded-md border border-rose-300 bg-white px-2.5 py-1 font-medium text-rose-800 hover:bg-rose-100"
                            >
                              Hủy
                            </button>
                          </div>
                        ) : (
                          <button
                            type="button"
                            onClick={() => setConfirmTrashId(item.id)}
                            className="inline-flex cursor-pointer items-center gap-1 rounded-md border border-rose-300 bg-white px-2.5 py-1 font-medium text-rose-800 hover:bg-rose-100"
                          >
                            <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
                            <span>Chuyển vào Thùng rác</span>
                          </button>
                        )}
                      </div>
                    )}

                    <ScanResultCard
                      report={item.report}
                      client={client}
                      previewImageSrc={thumbUrl}
                    />
                  </div>
                )}
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}
