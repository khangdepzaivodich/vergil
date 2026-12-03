import {
  AlertCircle,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  Clock,
  RefreshCw,
  ShieldCheck,
  Trash2,
} from "lucide-react";
import { Fragment, useCallback, useEffect, useRef, useState } from "react";
import {
  VergilApiError,
  type DesktopControlClient,
  type MonthlyStats,
  type PaginationMeta,
  type RiskLevel,
  type ScanChannel,
  type ScanHistoryQuery,
  type ScanReport,
  type VergilClient,
} from "@vergil/contracts";
import { RiskBadge } from "../components/RiskBadge.js";
import { ScanResultCard } from "../components/ScanResultCard.js";
import { SelectDropdown, type DropdownOption } from "../components/SelectDropdown.js";

interface Props {
  client: VergilClient;
  desktopClient: DesktopControlClient | null;
}

type ChannelFilter = "ALL" | ScanChannel;
type RiskFilter = "ALL" | RiskLevel;

const PAGE_SIZE = 15;

const CHANNEL_FILTER_OPTIONS: ReadonlyArray<{ value: ChannelFilter; label: string }> = [
  { value: "ALL", label: "Tất cả" },
  { value: "WEB_URL", label: "Web" },
  { value: "CHAT_TEXT", label: "Tin nhắn" },
  { value: "CHAT_IMAGE", label: "Ảnh chat" },
  { value: "FILE_DOWNLOAD", label: "Tệp tin" },
  { value: "REMOTE_ACCESS", label: "Từ xa" },
];

const RISK_FILTER_OPTIONS: ReadonlyArray<DropdownOption<RiskFilter>> = [
  { value: "ALL", label: "Mọi mức độ" },
  { value: "CRITICAL", label: "Nguy hiểm" },
  { value: "HIGH", label: "Cao" },
  { value: "MEDIUM", label: "Trung bình" },
  { value: "LOW", label: "Thấp" },
];

export function HistoryView({ client, desktopClient }: Props) {
  const [items, setItems] = useState<ScanReport[]>([]);
  const [pagination, setPagination] = useState<PaginationMeta | null>(null);
  const [page, setPage] = useState<number>(1);
  const [channelFilter, setChannelFilter] = useState<ChannelFilter>("ALL");
  const [riskFilter, setRiskFilter] = useState<RiskFilter>("ALL");
  const [monthlyStats, setMonthlyStats] = useState<MonthlyStats | null>(null);
  const [selected, setSelected] = useState<ScanReport | null>(null);
  const [selectedImageSrc, setSelectedImageSrc] = useState<string | null>(null);
  const [selectedImageLoading, setSelectedImageLoading] = useState(false);
  const imageCacheRef = useRef<Map<string, string | null>>(new Map());
  const [loading, setLoading] = useState(true);
  const [deletingId, setDeletingId] = useState<string | null>(null);
  const [clearingAll, setClearingAll] = useState(false);
  const [confirmClearAll, setConfirmClearAll] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (
      !selected ||
      (selected.channel !== "CHAT_IMAGE" && selected.channel !== "WEB_URL") ||
      !desktopClient
    ) {
      setSelectedImageSrc(null);
      setSelectedImageLoading(false);
      return;
    }

    const cached = imageCacheRef.current.get(selected.scanId);
    if (cached !== undefined) {
      setSelectedImageSrc(cached);
      setSelectedImageLoading(false);
      return;
    }

    let cancelled = false;
    setSelectedImageSrc(null);
    setSelectedImageLoading(true);
    void desktopClient
      .getLocalScanImage(selected.scanId)
      .then((src) => {
        if (cancelled) return;
        imageCacheRef.current.set(selected.scanId, src);
        setSelectedImageSrc(src);
      })
      .catch(() => {
        if (cancelled) return;
        setSelectedImageSrc(null);
      })
      .finally(() => {
        if (!cancelled) setSelectedImageLoading(false);
      });

    return () => {
      cancelled = true;
    };
  }, [selected, desktopClient]);

  const loadHistory = useCallback(
    async (signal?: AbortSignal) => {
      setLoading(true);
      setError(null);
      if (desktopClient) {
        void desktopClient
          .getMonthlyStats()
          .then((stats) => {
            if (!signal?.aborted) setMonthlyStats(stats);
          })
          .catch(() => {
            if (!signal?.aborted) setMonthlyStats(null);
          });
      } else {
        setMonthlyStats(null);
      }

      const query: ScanHistoryQuery = {
        page,
        pageSize: PAGE_SIZE,
      };
      if (channelFilter !== "ALL") {
        query.channel = channelFilter;
      }
      if (riskFilter !== "ALL") {
        query.riskLevel = riskFilter;
      }

      try {
        const res = await client.listScans(query, signal);
        setItems(res.data);
        setPagination(res.pagination);
      } catch (err: unknown) {
        if (signal?.aborted) return;
        if (err instanceof VergilApiError) {
          setError(`${err.code}: ${err.message}`);
        } else {
          setError(err instanceof Error ? err.message : "Không thể tải lịch sử.");
        }
      } finally {
        if (!signal?.aborted) setLoading(false);
      }
    },
    [client, desktopClient, page, channelFilter, riskFilter],
  );

  useEffect(() => {
    const controller = new AbortController();
    void loadHistory(controller.signal);
    return () => controller.abort();
  }, [loadHistory]);

  function handleChannelChange(next: ChannelFilter) {
    setChannelFilter(next);
    setPage(1);
    setSelected(null);
  }

  function handleRiskChange(next: RiskFilter) {
    setRiskFilter(next);
    setPage(1);
    setSelected(null);
  }

  function handleResetFilters() {
    setChannelFilter("ALL");
    setRiskFilter("ALL");
    setPage(1);
    setSelected(null);
  }

  async function handleDeleteScan(scanId: string) {
    if (!desktopClient || deletingId !== null || clearingAll) return;
    setDeletingId(scanId);
    setError(null);
    try {
      await desktopClient.deleteLocalScan(scanId);
      imageCacheRef.current.delete(scanId);
      if (selected?.scanId === scanId) {
        setSelected(null);
      }
      if (items.length === 1 && page > 1) {
        setPage((p) => Math.max(1, p - 1));
      } else {
        await loadHistory();
      }
    } catch (err: unknown) {
      setError(err instanceof Error ? err.message : "Không thể xóa mục lịch sử.");
    } finally {
      setDeletingId(null);
    }
  }

  async function handleClearAllHistory() {
    if (!desktopClient || clearingAll) return;
    setClearingAll(true);
    setError(null);
    try {
      await desktopClient.clearLocalHistory();
      imageCacheRef.current.clear();
      setSelected(null);
      setConfirmClearAll(false);
      if (page !== 1) {
        setPage(1);
      } else {
        await loadHistory();
      }
    } catch (err: unknown) {
      setError(err instanceof Error ? err.message : "Không thể xóa toàn bộ lịch sử.");
    } finally {
      setClearingAll(false);
    }
  }

  const hasActiveFilters = channelFilter !== "ALL" || riskFilter !== "ALL";
  const hasAnyHistory = (pagination?.totalItems ?? items.length) > 0;
  const totalPages = Math.max(1, pagination?.totalPages ?? 1);

  return (
    <div className="space-y-4">
      {monthlyStats && (
        <section
          aria-label="Thống kê bảo vệ trong tháng"
          className="flex flex-wrap items-center justify-between gap-4 rounded-lg border border-zinc-200 bg-white px-4 py-3.5"
        >
          <div className="flex items-center gap-3">
            <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-emerald-50 text-emerald-600 dark:bg-emerald-950/60 dark:text-emerald-300">
              <ShieldCheck className="h-5 w-5" aria-hidden="true" />
            </div>
            <div>
              <p className="text-sm font-semibold text-zinc-900">
                Đã chặn {monthlyStats.totalBlocked} mối đe dọa tháng {monthlyStats.month}
              </p>
              <p className="text-xs text-zinc-500">
                Thống kê cục bộ trên thiết bị từ lịch sử bảo vệ
              </p>
            </div>
          </div>

          <div className="flex items-center gap-4 text-xs">
            <div>
              <span className="text-zinc-500 dark:text-zinc-400">Web</span>
              <p className="font-mono text-sm font-semibold text-zinc-900 tabular-nums">
                {monthlyStats.webBlocked}
              </p>
            </div>
            <div className="h-6 w-px bg-zinc-200 dark:bg-zinc-700" aria-hidden="true" />
            <div>
              <span className="text-zinc-500 dark:text-zinc-400">Tin nhắn</span>
              <p className="font-mono text-sm font-semibold text-zinc-900 tabular-nums">
                {monthlyStats.chatBlocked}
              </p>
            </div>
            <div className="h-6 w-px bg-zinc-200 dark:bg-zinc-700" aria-hidden="true" />
            <div>
              <span className="text-zinc-500 dark:text-zinc-400">Tệp tin</span>
              <p className="font-mono text-sm font-semibold text-zinc-900 tabular-nums">
                {monthlyStats.fileBlocked}
              </p>
            </div>
          </div>
        </section>
      )}

      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex flex-wrap items-center gap-1" role="group" aria-label="Lọc theo kênh">
          {CHANNEL_FILTER_OPTIONS.map((opt) => (
            <button
              key={opt.value}
              type="button"
              onClick={() => handleChannelChange(opt.value)}
              aria-pressed={channelFilter === opt.value}
              className={`cursor-pointer rounded-md px-2.5 py-1 text-xs font-medium transition-colors ${
                channelFilter === opt.value
                  ? "btn-accent"
                  : "border border-zinc-200 bg-white text-zinc-600 hover:bg-zinc-50 hover:text-zinc-900 dark:border-zinc-700 dark:text-zinc-300"
              }`}
            >
              {opt.label}
            </button>
          ))}
        </div>

        <div className="flex items-center gap-2">
          <SelectDropdown
            value={riskFilter}
            options={RISK_FILTER_OPTIONS}
            onChange={handleRiskChange}
            ariaLabel="Lọc theo mức độ rủi ro"
          />

          <button
            type="button"
            disabled={loading || clearingAll || deletingId !== null}
            onClick={() => void loadHistory()}
            className="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-zinc-300 bg-white px-2.5 py-1.5 text-xs font-medium text-zinc-700 transition-colors hover:bg-zinc-50 disabled:cursor-not-allowed disabled:opacity-60 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-200"
          >
            <RefreshCw className={`h-3.5 w-3.5 ${loading ? "animate-spin" : ""}`} aria-hidden="true" />
            <span>Tải lại</span>
          </button>

          {desktopClient && hasAnyHistory && !confirmClearAll && (
            <button
              type="button"
              disabled={loading || clearingAll || deletingId !== null}
              onClick={() => setConfirmClearAll(true)}
              className="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-rose-200 bg-white px-2.5 py-1.5 text-xs font-medium text-rose-600 transition-colors hover:bg-rose-50 disabled:cursor-not-allowed disabled:opacity-60 dark:border-rose-900/60 dark:bg-zinc-800 dark:text-rose-400 dark:hover:bg-rose-950/40"
            >
              <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
              <span>Xóa tất cả</span>
            </button>
          )}

          {desktopClient && confirmClearAll && (
            <div className="flex items-center gap-1.5">
              <button
                type="button"
                disabled={clearingAll}
                onClick={() => void handleClearAllHistory()}
                className="inline-flex cursor-pointer items-center gap-1.5 rounded-md bg-rose-600 px-2.5 py-1.5 text-xs font-medium text-white transition-colors hover:bg-rose-700 disabled:cursor-not-allowed disabled:opacity-60"
              >
                <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
                <span>{clearingAll ? "Đang xóa..." : "Xác nhận xóa"}</span>
              </button>
              <button
                type="button"
                disabled={clearingAll}
                onClick={() => setConfirmClearAll(false)}
                className="cursor-pointer rounded-md border border-zinc-300 bg-white px-2.5 py-1.5 text-xs font-medium text-zinc-700 transition-colors hover:bg-zinc-50 disabled:cursor-not-allowed disabled:opacity-60 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-200"
              >
                Hủy
              </button>
            </div>
          )}
        </div>
      </div>

      {loading && (
        <div
          role="status"
          aria-busy="true"
          className="space-y-2 rounded-lg border border-zinc-200 p-4"
        >
          {[0, 1, 2].map((i) => (
            <div key={i} className="h-10 animate-pulse rounded bg-zinc-100" />
          ))}
        </div>
      )}

      {!loading && error && (
        <div
          role="alert"
          className="flex items-start gap-2.5 rounded-lg border border-rose-200 bg-rose-50 px-4 py-3 text-xs text-rose-900 dark:border-rose-900/60 dark:bg-rose-950/40 dark:text-rose-200"
        >
          <AlertCircle className="mt-0.5 h-4 w-4 shrink-0 text-rose-600 dark:text-rose-400" aria-hidden="true" />
          <span>{error}</span>
        </div>
      )}

      {!loading && !error && items.length === 0 && (
        <div
          role="status"
          className="flex flex-col items-center justify-center rounded-lg border border-dashed border-zinc-300 py-14 text-center dark:border-zinc-700"
        >
          <Clock className="h-6 w-6 text-zinc-400" aria-hidden="true" />
          <p className="mt-2 text-xs font-medium text-zinc-600 dark:text-zinc-300">
            Chưa có lịch sử phù hợp
          </p>
          {hasActiveFilters && (
            <button
              type="button"
              onClick={handleResetFilters}
              className="mt-3 cursor-pointer rounded-md border border-zinc-300 bg-white px-3 py-1.5 text-xs font-medium text-zinc-700 transition-colors hover:bg-zinc-50 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-200"
            >
              Xóa bộ lọc
            </button>
          )}
        </div>
      )}

      {!loading && !error && items.length > 0 && (
        <div className="space-y-2.5">
          <div className="overflow-x-auto rounded-lg border border-zinc-200 bg-white">
            <table className="w-full table-fixed border-collapse text-left text-[13px]">
              <thead>
                <tr className="border-b border-zinc-200 bg-zinc-50 text-xs font-medium text-zinc-500">
                  <th className="w-[205px] px-3 py-2.5 whitespace-nowrap">Mức độ</th>
                  <th className="px-3 py-2.5">Đối tượng</th>
                  <th className="w-[175px] px-3 py-2.5 text-right whitespace-nowrap">Thời gian</th>
                  {desktopClient && (
                    <th className="w-[52px] px-2 py-2.5 text-right whitespace-nowrap">
                      <span className="sr-only">Thao tác</span>
                    </th>
                  )}
                </tr>
              </thead>
              <tbody className="divide-y divide-zinc-200">
                {items.map((item) => {
                  const isSelected = selected?.scanId === item.scanId;
                  return (
                    <Fragment key={item.scanId}>
                      <tr
                        tabIndex={0}
                        aria-selected={isSelected}
                        aria-expanded={isSelected}
                        onClick={() => setSelected(isSelected ? null : item)}
                        onKeyDown={(e) => {
                          if (e.key === "Enter" || e.key === " ") {
                            e.preventDefault();
                            setSelected(isSelected ? null : item);
                          }
                        }}
                        className={`cursor-pointer transition-colors focus-visible:ring-2 focus-visible:ring-zinc-900 focus-visible:ring-inset focus-visible:outline-none ${
                          isSelected ? "bg-zinc-100/80" : "hover:bg-zinc-50"
                        }`}
                      >
                        <td className="px-3 py-2.5 whitespace-nowrap">
                          <RiskBadge level={item.riskLevel} score={item.riskScore} />
                        </td>
                        <td
                          title={item.targetPreview}
                          className="truncate px-3 py-2.5 font-mono text-xs text-zinc-800"
                        >
                          {item.targetPreview}
                        </td>
                        <td className="px-3 py-2.5 text-right font-mono text-xs whitespace-nowrap text-zinc-500 tabular-nums">
                          <span className="inline-flex items-center gap-1.5">
                            <span>{new Date(item.createdAt).toLocaleString("vi-VN")}</span>
                            <ChevronDown
                              className={`h-3.5 w-3.5 text-zinc-400 transition-transform duration-150 ${
                                isSelected ? "rotate-180" : ""
                              }`}
                              aria-hidden="true"
                            />
                          </span>
                        </td>
                        {desktopClient && (
                          <td className="px-2 py-2 text-right whitespace-nowrap">
                            <button
                              type="button"
                              aria-label="Xóa mục lịch sử"
                              title="Xóa mục này"
                              disabled={deletingId === item.scanId || clearingAll}
                              onClick={(e) => {
                                e.stopPropagation();
                                void handleDeleteScan(item.scanId);
                              }}
                              className="inline-flex h-7 w-7 cursor-pointer items-center justify-center rounded-md text-zinc-400 transition-colors hover:bg-rose-50 hover:text-rose-600 disabled:cursor-not-allowed disabled:opacity-40 dark:hover:bg-rose-950/40 dark:hover:text-rose-400"
                            >
                              <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
                            </button>
                          </td>
                        )}
                      </tr>
                      {isSelected && (
                        <tr className="bg-zinc-50/70">
                          <td colSpan={desktopClient ? 4 : 3} className="max-w-0 p-3">
                            <ScanResultCard
                              report={item}
                              client={client}
                              previewImageSrc={selectedImageSrc}
                              previewImageLoading={selectedImageLoading}
                            />
                          </td>
                        </tr>
                      )}
                    </Fragment>
                  );
                })}
              </tbody>
            </table>
          </div>

          <div className="flex items-center justify-between text-xs text-zinc-600">
            <span className="font-mono tabular-nums">
              Trang {page} / {totalPages}
              {pagination ? ` · Tổng ${pagination.totalItems}` : ""}
            </span>
            <div className="flex items-center gap-1.5">
              <button
                type="button"
                disabled={page <= 1}
                onClick={() => {
                  setPage((p) => Math.max(1, p - 1));
                  setSelected(null);
                }}
                className="inline-flex cursor-pointer items-center gap-1 rounded-md border border-zinc-300 bg-white px-2.5 py-1 font-medium text-zinc-700 transition-colors hover:bg-zinc-50 disabled:cursor-not-allowed disabled:opacity-40 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-200"
              >
                <ChevronLeft className="h-3.5 w-3.5" aria-hidden="true" />
                <span>Trang trước</span>
              </button>
              <button
                type="button"
                disabled={page >= totalPages}
                onClick={() => {
                  setPage((p) => Math.min(totalPages, p + 1));
                  setSelected(null);
                }}
                className="inline-flex cursor-pointer items-center gap-1 rounded-md border border-zinc-300 bg-white px-2.5 py-1 font-medium text-zinc-700 transition-colors hover:bg-zinc-50 disabled:cursor-not-allowed disabled:opacity-40 dark:border-zinc-700 dark:bg-zinc-800 dark:text-zinc-200"
              >
                <span>Trang sau</span>
                <ChevronRight className="h-3.5 w-3.5" aria-hidden="true" />
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
