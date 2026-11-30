import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type {
  DesktopControlClient,
  FeedbackResponse,
  ScanHistoryQuery,
  ScanId,
  ScanReport,
  ScanReportPage,
  VergilClient,
} from "@vergil/contracts";
import { afterEach, describe, expect, it, vi } from "vitest";
import { HistoryView } from "./HistoryView.js";
import { MonitorView } from "./MonitorView.js";
import { OverlayView } from "./OverlayView.js";
import { ToastView } from "./ToastView.js";

afterEach(() => {
  cleanup();
});

function makeReport(overrides: Partial<ScanReport> = {}): ScanReport {
  return {
    schemaVersion: "1.0",
    scanId: "11111111-1111-4111-8111-111111111111" as ScanId,
    createdAt: "2026-11-30T01:00:00Z",
    channel: "WEB_URL",
    targetPreview: "https://momo-vn.com/qua",
    riskLevel: "CRITICAL",
    riskScore: 95,
    recommendedAction: "OVERLAY_BLOCK",
    headlineVi: "Cảnh báo trang giả mạo MoMo",
    explanationVi: "Tên miền giả mạo ví MoMo yêu cầu nhập OTP.",
    reasonsVi: ["Tên miền tương đồng cao với momo.vn", "Có biểu mẫu nhập OTP"],
    verifyQuestions: [
      {
        questionVi: "Bạn có đang mở trang từ tin nhắn trúng thưởng lạ không?",
        safeAnswerHintVi: "MoMo không bao giờ yêu cầu nhập OTP qua link ngoài ứng dụng.",
      },
    ],
    shareableSummaryVi: "[Vergil] Cảnh báo nguy hiểm 95/100: https://momo-vn.com/qua",
    agentFindings: [],
    totalLatencyMs: 120,
    ...overrides,
  };
}

function makeMockClient(overrides: Partial<VergilClient> = {}): VergilClient {
  return {
    runtime: "WEB_HTTP",
    getHealth: vi.fn(),
    createScan: vi.fn(async () => makeReport()),
    listScans: vi.fn(async (): Promise<ScanReportPage> => ({
      data: [makeReport()],
      pagination: {
        page: 1,
        pageSize: 15,
        totalItems: 1,
        totalPages: 1,
      },
    })),
    submitFeedback: vi.fn(async (): Promise<FeedbackResponse> => ({
      feedbackId: "33333333-3333-4333-8333-333333333333" as FeedbackResponse["feedbackId"],
      scanId: "11111111-1111-4111-8111-111111111111" as ScanId,
      verdict: "TRUE_POSITIVE",
      createdAt: "2026-11-30T01:00:00Z",
      replayed: false,
    })),
    listThreats: vi.fn(),
    getProviderSettings: vi.fn(),
    updateProviderSettings: vi.fn(),
    connectCliProvider: vi.fn(),
    startCliLogin: vi.fn(),
    testProviderConnection: vi.fn(),
    triageUrl: vi.fn(),
    testLayaConnection: vi.fn(),
    ...overrides,
  };
}

describe("OverlayView", () => {
  it("renders channel-aware action button, queue badge, feedback buttons, and 2-step trash confirmation", async () => {
    const fileReport = makeReport({
      channel: "FILE_DOWNLOAD",
      targetPreview: "HoaDon.pdf.exe",
    });
    const onMoveToTrash = vi.fn(async () => {});
    const onFeedback = vi.fn(async () => {});

    render(
      <OverlayView
        initialReport={fileReport}
        pendingCount={3}
        canTrashFile={true}
        fileName="HoaDon.pdf.exe"
        onMoveToTrash={onMoveToTrash}
        onFeedback={onFeedback}
      />,
    );

    expect(screen.getByText("Cảnh báo 1/3")).toBeTruthy();
    expect(screen.getByRole("button", { name: /Đóng cảnh báo \(Không mở tệp\)/i })).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Cảnh báo đúng" }));
    await waitFor(() => expect(onFeedback).toHaveBeenCalledWith(fileReport.scanId, "TRUE_POSITIVE"));

    fireEvent.click(screen.getByRole("button", { name: "Chuyển vào Thùng rác" }));
    expect(onMoveToTrash).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "Xác nhận chuyển vào Thùng rác" }));
    await waitFor(() => expect(onMoveToTrash).toHaveBeenCalledWith(fileReport.scanId));
  });
});

describe("ToastView", () => {
  it("displays primary reason and compact verify question", () => {
    const toastReport = makeReport({
      riskLevel: "MEDIUM",
      riskScore: 52,
      recommendedAction: "TOAST_WARN",
    });
    render(<ToastView initialReport={toastReport} />);

    expect(screen.getByText(/Tên miền tương đồng cao với momo\.vn/)).toBeTruthy();
    expect(screen.getByText(/Kiểm chứng: Bạn có đang mở trang từ tin nhắn trúng thưởng lạ không\?/)).toBeTruthy();
  });
});

describe("HistoryView", () => {
  it("renders local monthly stats, applies channel/risk filters, and paginates", async () => {
    const listScansMock = vi.fn(async (q: ScanHistoryQuery = {}): Promise<ScanReportPage> => ({
      data: [makeReport()],
      pagination: {
        page: q.page ?? 1,
        pageSize: 15,
        totalItems: 30,
        totalPages: 2,
      },
    }));
    const client = makeMockClient({ listScans: listScansMock });
    const desktopClient = {
      ...client,
      runtime: "TAURI_DESKTOP" as const,
      getProtectionStatus: vi.fn(),
      setProtectionEnabled: vi.fn(),
      setProtectionMode: vi.fn(),
      resolveAlert: vi.fn(),
      getMonthlyStats: vi.fn(async () => ({
        month: "2026-11",
        totalBlocked: 7,
        webBlocked: 4,
        chatBlocked: 1,
        fileBlocked: 2,
      })),
      getLocalScanImage: vi.fn(async () => null),
      getActiveBrowser: vi.fn(),
      getRecentActivity: vi.fn(),
    } satisfies DesktopControlClient;

    render(<HistoryView client={client} desktopClient={desktopClient} />);

    await waitFor(() => expect(screen.getByText(/Đã chặn 7 mối đe dọa tháng 2026-11/)).toBeTruthy());

    fireEvent.click(screen.getByText("https://momo-vn.com/qua"));
    await waitFor(() => expect(screen.getByText("Cảnh báo trang giả mạo MoMo")).toBeTruthy());

    fireEvent.click(screen.getByRole("button", { name: "Tệp tin" }));
    await waitFor(() =>
      expect(listScansMock).toHaveBeenCalledWith(
        expect.objectContaining({ channel: "FILE_DOWNLOAD", page: 1 }),
        expect.any(AbortSignal),
      ),
    );

    fireEvent.change(screen.getByLabelText("Lọc theo mức độ rủi ro"), {
      target: { value: "CRITICAL" },
    });
    await waitFor(() =>
      expect(listScansMock).toHaveBeenCalledWith(
        expect.objectContaining({ channel: "FILE_DOWNLOAD", riskLevel: "CRITICAL", page: 1 }),
        expect.any(AbortSignal),
      ),
    );

    fireEvent.click(screen.getByRole("button", { name: "Trang sau" }));
    await waitFor(() =>
      expect(listScansMock).toHaveBeenCalledWith(
        expect.objectContaining({ page: 2 }),
        expect.any(AbortSignal),
      ),
    );
  });

  it("loads and renders local screenshot preview when expanding a CHAT_IMAGE history row", async () => {
    const chatImageReport = makeReport({
      scanId: "44444444-4444-4444-8444-444444444444" as ScanId,
      channel: "CHAT_IMAGE",
      targetPreview: "[Ảnh chụp đoạn chat]",
      riskLevel: "LOW",
      riskScore: 0,
      recommendedAction: "ALLOW",
      headlineVi: "Chưa phát hiện dấu hiệu lừa đảo rõ ràng",
    });
    const client = makeMockClient({
      listScans: vi.fn(async (): Promise<ScanReportPage> => ({
        data: [chatImageReport],
        pagination: { page: 1, pageSize: 15, totalItems: 1, totalPages: 1 },
      })),
    });
    const getLocalScanImageMock = vi.fn(
      async () => "data:image/png;base64,iVBORw0KGgo=",
    );
    const desktopClient = {
      ...client,
      runtime: "TAURI_DESKTOP" as const,
      getProtectionStatus: vi.fn(),
      setProtectionEnabled: vi.fn(),
      setProtectionMode: vi.fn(),
      resolveAlert: vi.fn(),
      getMonthlyStats: vi.fn(async () => ({
        month: "2026-11",
        totalBlocked: 0,
        webBlocked: 0,
        chatBlocked: 0,
        fileBlocked: 0,
      })),
      getLocalScanImage: getLocalScanImageMock,
      getActiveBrowser: vi.fn(),
      getRecentActivity: vi.fn(),
    } satisfies DesktopControlClient;

    render(<HistoryView client={client} desktopClient={desktopClient} />);

    await waitFor(() => expect(screen.getByText("[Ảnh chụp đoạn chat]")).toBeTruthy());
    fireEvent.click(screen.getByText("[Ảnh chụp đoạn chat]"));

    await waitFor(() =>
      expect(getLocalScanImageMock).toHaveBeenCalledWith(chatImageReport.scanId),
    );
    const img = await screen.findByAltText("Ảnh chụp màn hình đã quét");
    expect(img.getAttribute("src")).toBe("data:image/png;base64,iVBORw0KGgo=");
  });
});

describe("MonitorView (Web Demo)", () => {
  it("shows Web Demo badge instead of hardcoded Đang bật and scans a manual URL", async () => {
    const createScanMock = vi.fn(async () => makeReport());
    const client = makeMockClient({ createScan: createScanMock });

    render(<MonitorView client={client} desktopClient={null} onOpenProviders={() => {}} />);

    expect(screen.getByText("Chế độ Web Demo")).toBeTruthy();
    expect(screen.queryByText("Đang bật")).toBeNull();

    fireEvent.change(screen.getByLabelText("Đường dẫn trang web"), {
      target: { value: "https://momo-vn.com/qua" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Kiểm tra ngay" }));

    await waitFor(() =>
      expect(createScanMock).toHaveBeenCalledWith({
        channel: "WEB_URL",
        input: { type: "URL", url: "https://momo-vn.com/qua" },
      }),
    );
    await waitFor(() => expect(screen.getByText("Cảnh báo trang giả mạo MoMo")).toBeTruthy());
  });
});
