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
    listProviderModels: vi.fn(),
    triageUrl: vi.fn(),
    testLayaConnection: vi.fn(),
    getLearningOverview: vi.fn(),
    updateLearningSettings: vi.fn(),
    listLearningSkills: vi.fn(),
    getLearningSkill: vi.fn(),
    updateLearningSkill: vi.fn(),
    deleteLearningSkill: vi.fn(),
    getLearningMemories: vi.fn(),
    updateLearningMemory: vi.fn(),
    listLearningProposals: vi.fn(),
    approveLearningProposal: vi.fn(),
    rejectLearningProposal: vi.fn(),
    rollbackLearningRevision: vi.fn(),
    teachVergil: vi.fn(),
    triggerLearningReview: vi.fn(),
    listLearningTimeline: vi.fn(),
    searchLearningEpisodes: vi.fn(),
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
    expect(screen.queryByRole("button", { name: "Vẫn tiếp tục" })).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Cảnh báo đúng" }));
    await waitFor(() => expect(onFeedback).toHaveBeenCalledWith(fileReport.scanId, "TRUE_POSITIVE"));

    fireEvent.click(screen.getByRole("button", { name: "Chuyển vào Thùng rác" }));
    expect(onMoveToTrash).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "Xác nhận chuyển vào Thùng rác" }));
    await waitFor(() => expect(onMoveToTrash).toHaveBeenCalledWith(fileReport.scanId));
  });

  it("renders transparent backdrop with red UIA shields and detailed agent reasoning", () => {
    const webReport = makeReport({
      channel: "WEB_URL",
      targetPreview: "https://momo-vn.com/qua",
      agentFindings: [
        {
          agent: "DOMAIN",
          score: 92,
          confidence: 0.95,
          signals: ["LOOKALIKE_BRAND_MOMO"],
          summaryVi: "Tên miền momo-vn.com giả mạo thương hiệu MoMo.",
          latencyMs: 12,
          timedOut: false,
        },
        {
          agent: "CONTENT_CHAT",
          score: 88,
          confidence: 0.9,
          signals: ["OTP_CARD_HARVEST"],
          summaryVi: "Nội dung trang dụ nhập OTP để nhận thưởng.",
          latencyMs: 420,
          timedOut: false,
        },
      ],
    });

    render(
      <OverlayView
        initialReport={webReport}
        highlightTargets={[
          {
            kind: "FORM",
            label: "Form lừa đảo bị chặn",
            leftPct: 0.1,
            topPct: 0.25,
            widthPct: 0.3,
            heightPct: 0.35,
          },
          {
            kind: "SUSPICIOUS_LINK",
            label: "Liên kết nghi ngờ bị chặn",
            leftPct: 0.15,
            topPct: 0.7,
            widthPct: 0.2,
            heightPct: 0.05,
          },
        ]}
      />,
    );

    const root = screen.getByTestId("overlay-root");
    expect(root.className).toContain("bg-transparent");
    expect(root.className).not.toContain("bg-zinc-950/55");
    expect(root.className).not.toContain("backdrop-blur");

    const shields = screen.getAllByTestId("uia-highlight-shield");
    expect(shields).toHaveLength(2);
    expect(shields[0]?.style.left).toBe("10%");
    expect(shields[0]?.style.top).toBe("25%");
    expect(screen.getByText("Form lừa đảo bị chặn")).toBeTruthy();
    expect(screen.getByText("Liên kết nghi ngờ bị chặn")).toBeTruthy();
    expect(screen.getByText("Đã khoanh 2 vùng nghi ngờ")).toBeTruthy();

    expect(screen.getByText("Chi tiết suy luận từng Agent (2)")).toBeTruthy();
    expect(screen.getByText("Đánh giá nội dung trang web")).toBeTruthy();
    expect(screen.getByText("Nội dung trang dụ nhập OTP để nhận thưởng.")).toBeTruthy();
    expect(screen.getByText("Thu thập OTP / thẻ")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Đóng trang" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Vẫn tiếp tục" })).toBeTruthy();
  });

  it("hides continue button on CHAT_IMAGE overlay and keeps primary close action", () => {
    render(<OverlayView initialReport={makeReport({ channel: "CHAT_IMAGE" })} />);
    expect(screen.getByRole("button", { name: "Đóng cảnh báo" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Vẫn tiếp tục" })).toBeNull();
  });

  it("supports native drag region when floating and moves the card when pinned to browser", () => {
    const { rerender } = render(<OverlayView initialReport={makeReport()} />);
    const floatingHeader = screen.getByTestId("overlay-drag-header");
    expect(floatingHeader.hasAttribute("data-tauri-drag-region")).toBe(true);

    rerender(<OverlayView initialReport={makeReport()} pinnedToBrowser />);
    const pinnedHeader = screen.getByTestId("overlay-drag-header");
    expect(pinnedHeader.hasAttribute("data-tauri-drag-region")).toBe(false);

    const dialog = screen.getByRole("alertdialog");
    expect(dialog.style.transform).toBe("");

    fireEvent.mouseDown(pinnedHeader, { button: 0, clientX: 100, clientY: 80 });
    fireEvent.mouseMove(window, { clientX: 165, clientY: 125 });
    fireEvent.mouseUp(window);

    expect(dialog.style.transform).toBe("translate3d(65px, 45px, 0px)");
  });
});

describe("ToastView", () => {
  it("displays evidence reasons, expandable agent reasoning, and verify question", () => {
    const toastReport = makeReport({
      riskLevel: "MEDIUM",
      riskScore: 52,
      recommendedAction: "TOAST_WARN",
      reasonsVi: [],
      agentFindings: [
        {
          agent: "CONTENT_CHAT",
          score: 52,
          confidence: 0.85,
          signals: ["GAMBLING_POPUP_ADS"],
          summaryVi: "Trang phim chèn nhiều banner dẫn về trang cá cược.",
          latencyMs: 310,
          timedOut: false,
        },
      ],
    });
    render(<ToastView initialReport={toastReport} />);

    expect(screen.getByText("Bằng chứng phát hiện")).toBeTruthy();
    expect(screen.getAllByText(/Trang phim chèn nhiều banner dẫn về trang cá cược\./).length).toBeGreaterThanOrEqual(1);
    expect(screen.getByText("Chi tiết suy luận từng Agent (1)")).toBeTruthy();
    expect(screen.getByText("Popup / quảng cáo cờ bạc")).toBeTruthy();
    expect(screen.getByText(/Kiểm chứng: Bạn có đang mở trang từ tin nhắn trúng thưởng lạ không\?/)).toBeTruthy();
  });

  it("shows channel-aware scan error titles in toast alerts", () => {
    render(
      <ToastView
        initialError={{
          channel: "WEB_URL",
          targetPreview: "https://example.invalid",
          message: "Máy chủ AI quá tải.",
        }}
      />,
    );

    expect(screen.getByText("Không thể kiểm tra trang web")).toBeTruthy();
    expect(screen.getByText("Máy chủ AI quá tải.")).toBeTruthy();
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
      deleteLocalScan: vi.fn(async () => true),
      clearLocalHistory: vi.fn(async () => 1),
      resetScannedWebsites: vi.fn(async () => {}),
      getActiveBrowser: vi.fn(),
      getRecentActivity: vi.fn(),
      scanLocalFilePath: vi.fn(),
      scanManualImage: vi.fn(),
      trashLocalFile: vi.fn(),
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

    fireEvent.click(screen.getByRole("button", { name: "Lọc theo mức độ rủi ro" }));
    fireEvent.click(screen.getByRole("button", { name: "Nguy hiểm" }));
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
      deleteLocalScan: vi.fn(async () => true),
      clearLocalHistory: vi.fn(async () => 1),
      resetScannedWebsites: vi.fn(async () => {}),
      getActiveBrowser: vi.fn(),
      getRecentActivity: vi.fn(),
      scanLocalFilePath: vi.fn(),
      scanManualImage: vi.fn(),
      trashLocalFile: vi.fn(),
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

  it("allows deleting a single history item and clearing all history with confirmation", async () => {
    const first = makeReport({
      scanId: "55555555-5555-4555-8555-555555555555" as ScanId,
      targetPreview: "https://first-scam.vn",
    });
    const second = makeReport({
      scanId: "66666666-6666-4666-8666-666666666666" as ScanId,
      targetPreview: "https://second-scam.vn",
    });
    let currentItems: ScanReport[] = [first, second];
    const deleteLocalScanMock = vi.fn(async (id: string) => {
      currentItems = currentItems.filter((item) => item.scanId !== id);
      return true;
    });
    const clearLocalHistoryMock = vi.fn(async () => {
      const count = currentItems.length;
      currentItems = [];
      return count;
    });
    const client = makeMockClient({
      listScans: vi.fn(async (): Promise<ScanReportPage> => ({
        data: currentItems,
        pagination: {
          page: 1,
          pageSize: 15,
          totalItems: currentItems.length,
          totalPages: 1,
        },
      })),
    });
    const desktopClient = {
      ...client,
      runtime: "TAURI_DESKTOP" as const,
      getProtectionStatus: vi.fn(),
      setProtectionEnabled: vi.fn(),
      setProtectionMode: vi.fn(),
      resolveAlert: vi.fn(),
      getMonthlyStats: vi.fn(async () => ({
        month: "2026-12",
        totalBlocked: currentItems.length,
        webBlocked: currentItems.length,
        chatBlocked: 0,
        fileBlocked: 0,
      })),
      getLocalScanImage: vi.fn(async () => null),
      deleteLocalScan: deleteLocalScanMock,
      clearLocalHistory: clearLocalHistoryMock,
      resetScannedWebsites: vi.fn(async () => {}),
      getActiveBrowser: vi.fn(),
      getRecentActivity: vi.fn(),
      scanLocalFilePath: vi.fn(),
      scanManualImage: vi.fn(),
      trashLocalFile: vi.fn(),
    } satisfies DesktopControlClient;

    render(<HistoryView client={client} desktopClient={desktopClient} />);
    await waitFor(() => expect(screen.getByText("https://first-scam.vn")).toBeTruthy());

    const deleteButtons = screen.getAllByRole("button", { name: "Xóa mục lịch sử" });
    const firstDeleteButton = deleteButtons[0];
    if (!firstDeleteButton) {
      throw new Error("Expected a delete history button");
    }
    fireEvent.click(firstDeleteButton);

    await waitFor(() => expect(deleteLocalScanMock).toHaveBeenCalledWith(first.scanId));
    expect(screen.queryByText("Cảnh báo trang giả mạo MoMo")).toBeNull();
    await waitFor(() => expect(screen.queryByText("https://first-scam.vn")).toBeNull());
    expect(screen.getByText("https://second-scam.vn")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Xóa tất cả" }));
    fireEvent.click(screen.getByRole("button", { name: "Hủy" }));
    expect(clearLocalHistoryMock).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "Xóa tất cả" }));
    fireEvent.click(screen.getByRole("button", { name: "Xác nhận xóa" }));

    await waitFor(() => expect(clearLocalHistoryMock).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(screen.getByText("Chưa có lịch sử phù hợp")).toBeTruthy());
  });
});

describe("MonitorView (fallback without desktop runtime)", () => {
  it("shows offline desktop status instead of hardcoded Đang bật and links to Kiểm tra tab", () => {
    const client = makeMockClient();
    const onOpenScanner = vi.fn();

    render(
      <MonitorView
        client={client}
        desktopClient={null}
        onOpenProviders={() => {}}
        onOpenScanner={onOpenScanner}
      />,
    );

    expect(screen.getByText("Chưa kết nối Desktop runtime")).toBeTruthy();
    expect(screen.getByText("Ngoại tuyến")).toBeTruthy();
    expect(screen.queryByText("Đang bật")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Mở Kiểm tra" }));
    expect(onOpenScanner).toHaveBeenCalledTimes(1);
  });

  it("resets scanned websites caches and clears monitor activity list", async () => {
    const client = makeMockClient();
    const resetScannedWebsitesMock = vi.fn(async () => {});
    const report = makeReport({
      targetPreview: "https://momo-vn.com/qua",
    });
    const desktopClient = {
      ...client,
      runtime: "TAURI_DESKTOP" as const,
      getProtectionStatus: vi.fn(async () => ({
        isEnabled: true,
        mode: "STRICT_GUARD" as const,
        backendConnected: true,
      })),
      setProtectionEnabled: vi.fn(),
      setProtectionMode: vi.fn(),
      resolveAlert: vi.fn(),
      getMonthlyStats: vi.fn(),
      getLocalScanImage: vi.fn(async () => null),
      deleteLocalScan: vi.fn(),
      clearLocalHistory: vi.fn(),
      resetScannedWebsites: resetScannedWebsitesMock,
      getActiveBrowser: vi.fn(async () => null),
      getRecentActivity: vi.fn(async () => [
        {
          id: "77777777-7777-4777-8777-777777777777",
          observedAt: "2026-12-03T10:00:00Z",
          browserName: "Microsoft Edge",
          windowTitle: "MoMo Demo",
          url: "https://momo-vn.com/qua",
          host: "momo-vn.com",
          triage: {
            shouldScan: true,
            decision: "SCAN_UNTRUSTED_UNKNOWN" as const,
            source: "LAYA_SYSTEM_ONE" as const,
            confidence: 0.95,
            reasonVi: "Giả mạo MoMo",
            latencyMs: 12,
          },
          scanReport: report,
        },
      ]),
      scanLocalFilePath: vi.fn(),
      scanManualImage: vi.fn(),
      trashLocalFile: vi.fn(),
    } satisfies DesktopControlClient;

    render(
      <MonitorView
        client={client}
        desktopClient={desktopClient}
        onOpenProviders={() => {}}
      />,
    );

    await waitFor(() => expect(screen.getByText("momo-vn.com")).toBeTruthy());

    fireEvent.click(screen.getByRole("button", { name: "Đặt lại trang đã quét" }));

    await waitFor(() => expect(resetScannedWebsitesMock).toHaveBeenCalledTimes(1));
    await waitFor(() =>
      expect(screen.getByText(/Đã đặt lại danh sách trang web đã quét/)).toBeTruthy(),
    );
    expect(screen.queryByText("momo-vn.com")).toBeNull();
  });
});
