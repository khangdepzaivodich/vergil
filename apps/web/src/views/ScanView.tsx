import { AlertCircle, ArrowRight, FileWarning, Globe, Search } from "lucide-react";
import { useState } from "react";
import {
  VergilApiError,
  type ScanReport,
  type ScanRequestInput,
  type VergilClient,
} from "@vergil/contracts";
import { ScanResultCard } from "../components/ScanResultCard.js";

interface Props {
  client: VergilClient;
  onOpenProviders: () => void;
}

type ScanMode = "URL" | "FILE";

export function ScanView({ client, onOpenProviders }: Props) {
  const [mode, setMode] = useState<ScanMode>("URL");
  const [url, setUrl] = useState("");
  const [pageText, setPageText] = useState("");
  const [fileName, setFileName] = useState("");
  const [pdfText, setPdfText] = useState("");
  const [scanning, setScanning] = useState(false);
  const [report, setReport] = useState<ScanReport | null>(null);
  const [error, setError] = useState<{ code: string; message: string } | null>(null);

  async function handleSubmit(e: React.FormEvent) {
    e.preventDefault();
    setScanning(true);
    setError(null);

    const payload: ScanRequestInput =
      mode === "URL"
        ? {
            channel: "WEB_URL",
            input: {
              type: "URL",
              url: url.trim(),
              ...(pageText.trim().length > 0 ? { extractedText: pageText.trim() } : {}),
            },
          }
        : {
            channel: "FILE_DOWNLOAD",
            input: {
              type: "FILE",
              fileName: fileName.trim(),
              isDoubleExtension: hasDoubleExtension(fileName.trim()),
              ...(pdfText.trim().length > 0 ? { extractedPdfText: pdfText.trim() } : {}),
            },
          };

    try {
      const result = await client.createScan(payload);
      setReport(result);
    } catch (err: unknown) {
      setReport(null);
      if (err instanceof VergilApiError) {
        setError({ code: err.code, message: err.message });
      } else {
        setError({
          code: "ERROR",
          message: err instanceof Error ? err.message : "Không thể thực hiện quét.",
        });
      }
    } finally {
      setScanning(false);
    }
  }

  return (
    <div className="space-y-6">
      <div className="inline-flex rounded-md border border-zinc-200 bg-zinc-100/80 p-0.5">
        <button
          type="button"
          onClick={() => setMode("URL")}
          className={`inline-flex items-center gap-1.5 rounded px-3 py-1 text-xs font-medium transition-colors ${
            mode === "URL"
              ? "bg-white text-zinc-900 shadow-2xs"
              : "text-zinc-600 hover:text-zinc-900"
          }`}
        >
          <Globe className="h-3.5 w-3.5" aria-hidden="true" />
          <span>Trang web (URL)</span>
        </button>
        <button
          type="button"
          onClick={() => setMode("FILE")}
          className={`inline-flex items-center gap-1.5 rounded px-3 py-1 text-xs font-medium transition-colors ${
            mode === "FILE"
              ? "bg-white text-zinc-900 shadow-2xs"
              : "text-zinc-600 hover:text-zinc-900"
          }`}
        >
          <FileWarning className="h-3.5 w-3.5" aria-hidden="true" />
          <span>Tệp tải về / PDF</span>
        </button>
      </div>

      <form
        onSubmit={handleSubmit}
        className="space-y-4 rounded-lg border border-zinc-200 bg-white p-5"
      >
        {mode === "URL" ? (
          <>
            <div className="space-y-1.5">
              <label htmlFor="scan-url" className="block text-xs font-medium text-zinc-700">
                Địa chỉ trang web cần kiểm tra
              </label>
              <input
                id="scan-url"
                type="url"
                required
                value={url}
                onChange={(e) => setUrl(e.target.value)}
                placeholder="https://example.com"
                className="w-full rounded-md border border-zinc-300 bg-white px-3 py-2 text-[13px] text-zinc-900 placeholder:text-zinc-400 focus:border-zinc-900 focus:ring-2 focus:ring-zinc-900/10 focus:outline-none"
              />
            </div>

            <div className="space-y-1.5">
              <label htmlFor="scan-text" className="block text-xs font-medium text-zinc-700">
                Nội dung văn bản trang web (tùy chọn)
              </label>
              <textarea
                id="scan-text"
                rows={3}
                value={pageText}
                onChange={(e) => setPageText(e.target.value)}
                placeholder="Dán nội dung hiển thị trên trang web để phân tích sâu hơn..."
                className="w-full rounded-md border border-zinc-300 bg-white px-3 py-2 text-[13px] text-zinc-900 placeholder:text-zinc-400 focus:border-zinc-900 focus:ring-2 focus:ring-zinc-900/10 focus:outline-none"
              />
            </div>
          </>
        ) : (
          <>
            <div className="space-y-1.5">
              <label htmlFor="scan-file" className="block text-xs font-medium text-zinc-700">
                Tên tệp
              </label>
              <input
                id="scan-file"
                type="text"
                required
                value={fileName}
                onChange={(e) => setFileName(e.target.value)}
                placeholder="TaiLieu.pdf"
                className="w-full rounded-md border border-zinc-300 bg-white px-3 py-2 text-[13px] text-zinc-900 placeholder:text-zinc-400 focus:border-zinc-900 focus:ring-2 focus:ring-zinc-900/10 focus:outline-none"
              />
            </div>

            <div className="space-y-1.5">
              <label htmlFor="scan-pdf-text" className="block text-xs font-medium text-zinc-700">
                Văn bản trích từ PDF (tùy chọn)
              </label>
              <textarea
                id="scan-pdf-text"
                rows={3}
                value={pdfText}
                onChange={(e) => setPdfText(e.target.value)}
                placeholder="Nội dung văn bản trích xuất từ tài liệu PDF..."
                className="w-full rounded-md border border-zinc-300 bg-white px-3 py-2 text-[13px] text-zinc-900 placeholder:text-zinc-400 focus:border-zinc-900 focus:ring-2 focus:ring-zinc-900/10 focus:outline-none"
              />
            </div>
          </>
        )}

        <div className="flex items-center justify-between gap-3 pt-1">
          <p className="text-xs text-zinc-500">
            Vergil không đọc hay phân tích nội dung đoạn chat cá nhân.
          </p>
          <button
            type="submit"
            disabled={scanning}
            className="inline-flex items-center gap-1.5 rounded-md bg-zinc-900 px-4 py-2 text-xs font-medium text-white transition-colors hover:bg-zinc-800 disabled:opacity-50"
          >
            <Search className="h-3.5 w-3.5" aria-hidden="true" />
            <span>{scanning ? "Đang phân tích..." : "Phân tích"}</span>
          </button>
        </div>
      </form>

      {error && (
        <div
          role="alert"
          className="flex flex-wrap items-start justify-between gap-3 rounded-lg border border-rose-200 bg-rose-50 px-4 py-3 text-[13px] text-rose-900"
        >
          <div className="flex items-start gap-2.5">
            <AlertCircle className="mt-0.5 h-4 w-4 shrink-0 text-rose-600" aria-hidden="true" />
            <div>
              <p className="font-medium">{error.code}</p>
              <p className="mt-0.5 text-xs text-rose-800">{error.message}</p>
            </div>
          </div>
          {error.code === "SERVICE_UNAVAILABLE" && (
            <button
              type="button"
              onClick={onOpenProviders}
              className="inline-flex items-center gap-1 rounded-md border border-rose-300 bg-white px-2.5 py-1 text-xs font-medium text-rose-900 hover:bg-rose-100/60"
            >
              <span>Cấu hình AI</span>
              <ArrowRight className="h-3 w-3" aria-hidden="true" />
            </button>
          )}
        </div>
      )}

      {report && <ScanResultCard report={report} client={client} />}
    </div>
  );
}

function hasDoubleExtension(name: string): boolean {
  const lower = name.toLowerCase();
  const dangerous = [".exe", ".scr", ".bat", ".cmd", ".vbs", ".lnk", ".msi", ".hta"];
  const dots = lower.split(".").length - 1;
  return dangerous.some((ext) => lower.endsWith(ext)) && (dots >= 2 || lower.endsWith(".lnk"));
}
