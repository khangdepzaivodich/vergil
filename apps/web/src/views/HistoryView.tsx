import { AlertCircle, Clock, RefreshCw, ShieldCheck } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import {
  VergilApiError,
  type DesktopControlClient,
  type MonthlyStats,
  type ScanReport,
  type VergilClient,
} from "@vergil/contracts";
import { RiskBadge } from "../components/RiskBadge.js";
import { ScanResultCard } from "../components/ScanResultCard.js";

interface Props {
  client: VergilClient;
  desktopClient: DesktopControlClient | null;
}

export function HistoryView({ client, desktopClient }: Props) {
  const [items, setItems] = useState<ScanReport[]>([]);
  const [monthlyStats, setMonthlyStats] = useState<MonthlyStats | null>(null);
  const [selected, setSelected] = useState<ScanReport | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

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

      try {
        const page = await client.listScans({ page: 1, pageSize: 25 }, signal);
        setItems(page.data);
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
    [client, desktopClient],
  );

  useEffect(() => {
    const controller = new AbortController();
    void loadHistory(controller.signal);
    return () => controller.abort();
  }, [loadHistory]);

  return (
    <div className="space-y-4">
      {monthlyStats && (
        <section
          aria-label="Thống kê bảo vệ trong tháng"
          className="flex flex-wrap items-center justify-between gap-4 rounded-lg border border-zinc-200 bg-white px-4 py-3.5"
        >
          <div className="flex items-center gap-3">
            <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-emerald-50 text-emerald-600">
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
              <span className="text-zinc-400">Web</span>
              <p className="font-mono text-sm font-semibold text-zinc-900 tabular-nums">
                {monthlyStats.webBlocked}
              </p>
            </div>
            <div className="h-6 w-px bg-zinc-200" aria-hidden="true" />
            <div>
              <span className="text-zinc-400">Tin nhắn</span>
              <p className="font-mono text-sm font-semibold text-zinc-900 tabular-nums">
                {monthlyStats.chatBlocked}
              </p>
            </div>
            <div className="h-6 w-px bg-zinc-200" aria-hidden="true" />
            <div>
              <span className="text-zinc-400">Tệp tin</span>
              <p className="font-mono text-sm font-semibold text-zinc-900 tabular-nums">
                {monthlyStats.fileBlocked}
              </p>
            </div>
          </div>
        </section>
      )}

      <div className="flex justify-end">
        <button
          type="button"
          onClick={() => void loadHistory()}
          className="inline-flex items-center gap-1.5 rounded-md border border-zinc-300 bg-white px-2.5 py-1.5 text-xs font-medium text-zinc-700 hover:bg-zinc-50"
        >
          <RefreshCw className="h-3.5 w-3.5" aria-hidden="true" />
          <span>Tải lại</span>
        </button>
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
          className="flex items-start gap-2.5 rounded-lg border border-rose-200 bg-rose-50 px-4 py-3 text-xs text-rose-900"
        >
          <AlertCircle className="mt-0.5 h-4 w-4 shrink-0 text-rose-600" aria-hidden="true" />
          <span>{error}</span>
        </div>
      )}

      {!loading && !error && items.length === 0 && (
        <div
          role="status"
          className="flex flex-col items-center justify-center rounded-lg border border-dashed border-zinc-300 py-14 text-center"
        >
          <Clock className="h-6 w-6 text-zinc-400" aria-hidden="true" />
          <p className="mt-2 text-xs font-medium text-zinc-600">Chưa có lịch sử</p>
        </div>
      )}

      {!loading && !error && items.length > 0 && (
        <div className="overflow-hidden rounded-lg border border-zinc-200 bg-white">
          <table className="w-full border-collapse text-left text-[13px]">
            <thead>
              <tr className="border-b border-zinc-200 bg-zinc-50 text-xs font-medium text-zinc-500">
                <th className="px-4 py-2.5">Mức độ</th>
                <th className="px-4 py-2.5">Đối tượng</th>
                <th className="px-4 py-2.5 text-right">Thời gian</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-zinc-200">
              {items.map((item) => {
                const isSelected = selected?.scanId === item.scanId;
                return (
                  <tr
                    key={item.scanId}
                    tabIndex={0}
                    aria-selected={isSelected}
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
                    <td className="px-4 py-2.5">
                      <RiskBadge level={item.riskLevel} score={item.riskScore} />
                    </td>
                    <td className="max-w-sm truncate px-4 py-2.5 font-mono text-xs text-zinc-800">
                      {item.targetPreview}
                    </td>
                    <td className="px-4 py-2.5 text-right font-mono text-xs text-zinc-500 tabular-nums">
                      {new Date(item.createdAt).toLocaleString("vi-VN")}
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}

      {selected && <ScanResultCard report={selected} client={client} />}
    </div>
  );
}
