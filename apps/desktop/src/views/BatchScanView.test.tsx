import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import type {
  DesktopControlClient,
  ScanId,
  ScanReport,
  VergilClient,
} from "@vergil/contracts";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { BatchScanView, resetBatchScanStore } from "./BatchScanView.js";

const dragDropHandlers: Array<(event: { payload: unknown }) => void> = [];

vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({
    onDragDropEvent: vi.fn(
      async (handler: (event: { payload: unknown }) => void) => {
        dragDropHandlers.push(handler);
        return () => {
          const idx = dragDropHandlers.indexOf(handler);
          if (idx >= 0) dragDropHandlers.splice(idx, 1);
        };
      },
    ),
  }),
}));

function makeReport(overrides: Partial<ScanReport> = {}): ScanReport {
  return {
    schemaVersion: "1.0",
    scanId: "11111111-1111-4111-8111-111111111111" as ScanId,
    createdAt: "2026-12-03T01:00:00Z",
    channel: "CHAT_IMAGE",
    targetPreview: "[Ảnh kiểm tra]",
    riskLevel: "LOW",
    riskScore: 5,
    recommendedAction: "ALLOW",
    headlineVi: "Chưa phát hiện dấu hiệu lừa đảo rõ ràng",
    explanationVi: "Nội dung kiểm tra không có dấu hiệu lừa đảo.",
    reasonsVi: ["Không phát hiện liên kết hay biểu mẫu nguy hiểm."],
    verifyQuestions: [],
    agentFindings: [],
    appliedSkills: [],
    totalLatencyMs: 120,
    ...overrides,
  };
}

function makeClient(overrides: Partial<VergilClient> = {}): VergilClient {
  return {
    runtime: "WEB_HTTP",
    getHealth: vi.fn(),
    createScan: vi.fn(async () => makeReport()),
    listScans: vi.fn(),
    submitFeedback: vi.fn(),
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

function dispatchPasteWithFile(file: File): void {
  const evt = new Event("paste", { bubbles: true, cancelable: true });
  Object.defineProperty(evt, "clipboardData", {
    value: {
      items: [
        {
          kind: "file",
          type: file.type,
          getAsFile: () => file,
        },
      ],
      files: [file],
      getData: () => "",
    },
  });
  window.dispatchEvent(evt);
}

beforeEach(() => {
  resetBatchScanStore();
  dragDropHandlers.length = 0;
});

afterEach(() => {
  cleanup();
  resetBatchScanStore();
  delete (globalThis as Record<string, unknown>).__TAURI_INTERNALS__;
  vi.restoreAllMocks();
});

describe("BatchScanView", () => {
  it("appends multiple pasted images cumulatively without overwriting previous ones", async () => {
    const createScanMock = vi.fn(async () => makeReport());
    const client = makeClient({ createScan: createScanMock });

    render(
      <BatchScanView
        client={client}
        desktopClient={null}
        onOpenProviders={() => {}}
      />,
    );

    const img1 = new File([new Uint8Array([1, 2, 3])], "bill-1.png", {
      type: "image/png",
    });
    const img2 = new File([new Uint8Array([4, 5, 6])], "bill-2.png", {
      type: "image/png",
    });
    const img3 = new File([new Uint8Array([7, 8, 9])], "qr-3.png", {
      type: "image/png",
    });

    await act(async () => {
      dispatchPasteWithFile(img1);
      dispatchPasteWithFile(img2);
      dispatchPasteWithFile(img3);
    });

    expect(screen.getByText("bill-1.png")).toBeTruthy();
    expect(screen.getByText("bill-2.png")).toBeTruthy();
    expect(screen.getByText("qr-3.png")).toBeTruthy();

    await waitFor(() => expect(createScanMock).toHaveBeenCalledTimes(3));
  });

  it("drops mixed files, classifies double extension, and limits concurrency to 2", async () => {
    let active = 0;
    let maxActive = 0;
    const resolvers: Array<() => void> = [];

    const createScanMock = vi.fn(
      () =>
        new Promise<ScanReport>((resolve) => {
          active += 1;
          maxActive = Math.max(maxActive, active);
          resolvers.push(() => {
            active -= 1;
            resolve(makeReport());
          });
        }),
    );
    const client = makeClient({ createScan: createScanMock });

    render(
      <BatchScanView
        client={client}
        desktopClient={null}
        onOpenProviders={() => {}}
      />,
    );

    const dropzone = screen.getByRole("region", {
      name: "Vùng kéo thả tệp và dán ảnh hàng loạt",
    });

    const f1 = new File([new Uint8Array([1, 2])], "anh.png", {
      type: "image/png",
    });
    const f2 = new File([new Uint8Array([0x4d, 0x5a])], "HoaDon.pdf.exe", {
      type: "application/octet-stream",
    });
    const f3 = new File(["Noi dung an toan"], "ghichu.txt", {
      type: "text/plain",
    });
    const f4 = new File(["https://example.org"], "links.txt", {
      type: "text/plain",
    });

    await act(async () => {
      fireEvent.drop(dropzone, {
        dataTransfer: {
          files: [f1, f2, f3, f4],
          getData: () => "",
        },
      });
    });

    await waitFor(() => expect(createScanMock).toHaveBeenCalledTimes(2));
    expect(maxActive).toBe(2);

    while (resolvers.length > 0 || active > 0) {
      await act(async () => {
        const next = resolvers.shift();
        if (next) next();
      });
      await waitFor(() => {
        // Allow next wave of queued items to dispatch.
      });
    }

    await waitFor(() => expect(createScanMock).toHaveBeenCalledTimes(4));
    expect(maxActive).toBeLessThanOrEqual(2);
    expect(createScanMock).toHaveBeenCalledWith(
      expect.objectContaining({
        channel: "FILE_DOWNLOAD",
        input: expect.objectContaining({
          fileName: "HoaDon.pdf.exe",
          isDoubleExtension: true,
        }),
      }),
    );
  });

  it("splits multi-line URLs from quick input into separate URL items", async () => {
    const createScanMock = vi.fn(async () =>
      makeReport({
        channel: "WEB_URL",
        targetPreview: "https://momo-vn.com/qua",
      }),
    );
    const client = makeClient({ createScan: createScanMock });

    render(
      <BatchScanView
        client={client}
        desktopClient={null}
        onOpenProviders={() => {}}
      />,
    );

    fireEvent.change(
      screen.getByLabelText(
        "Thêm nhanh URL hoặc đoạn tin nhắn (mỗi dòng 1 link để tách nhiều mục)",
      ),
      {
        target: {
          value: "https://momo-vn.com/qua\nhttps://evil-bank.xyz/otp",
        },
      },
    );
    fireEvent.click(screen.getByRole("button", { name: "Thêm" }));

    expect(screen.getByText("https://momo-vn.com/qua")).toBeTruthy();
    expect(screen.getByText("https://evil-bank.xyz/otp")).toBeTruthy();

    await waitFor(() => expect(createScanMock).toHaveBeenCalledTimes(2));
  });

  it("isolates per-item errors and succeeds on Retry without affecting other items", async () => {
    let urlCalls = 0;
    const createScanMock = vi.fn(async (req) => {
      if (req.channel === "WEB_URL") {
        urlCalls += 1;
        if (urlCalls === 1) {
          throw new Error("Mất kết nối tạm thời");
        }
      }
      return makeReport({ channel: req.channel });
    });
    const client = makeClient({ createScan: createScanMock });

    render(
      <BatchScanView
        client={client}
        desktopClient={null}
        onOpenProviders={() => {}}
      />,
    );

    fireEvent.change(
      screen.getByLabelText(
        "Thêm nhanh URL hoặc đoạn tin nhắn (mỗi dòng 1 link để tách nhiều mục)",
      ),
      {
        target: { value: "https://momo-vn.com/retry-test" },
      },
    );
    fireEvent.click(screen.getByRole("button", { name: "Thêm" }));

    await waitFor(() =>
      expect(screen.getByText("Mất kết nối tạm thời")).toBeTruthy(),
    );

    fireEvent.click(screen.getByRole("button", { name: "Thử lại" }));
    await waitFor(() =>
      expect(
        screen.getByText("Chưa phát hiện dấu hiệu lừa đảo rõ ràng"),
      ).toBeTruthy(),
    );
  });

  it("handles native Tauri file drop on Desktop and 2-step trash confirmation", async () => {
    (globalThis as Record<string, unknown>).__TAURI_INTERNALS__ = {};
    const criticalFileReport = makeReport({
      scanId: "22222222-2222-4222-8222-222222222222" as ScanId,
      channel: "FILE_DOWNLOAD",
      targetPreview: "HoaDon.pdf.exe",
      riskLevel: "CRITICAL",
      riskScore: 98,
      recommendedAction: "OVERLAY_BLOCK",
      headlineVi: "Cảnh báo nguy hiểm: Phát hiện tệp giả mạo thực thi",
    });

    const scanLocalFilePath = vi.fn(async () => ({
      report: criticalFileReport,
      previewImageDataUrl: null,
      filePath: "C:\\Users\\demo\\Downloads\\HoaDon.pdf.exe",
    }));
    const trashLocalFile = vi.fn(async () => ({
      moved: true,
      fileName: "HoaDon.pdf.exe",
      remainingAlerts: 0,
    }));

    const base = makeClient();
    const desktopClient: DesktopControlClient = {
      ...base,
      runtime: "TAURI_DESKTOP",
      getProtectionStatus: vi.fn(),
      setProtectionEnabled: vi.fn(),
      setProtectionMode: vi.fn(),
      resolveAlert: vi.fn(),
      getMonthlyStats: vi.fn(),
      getLocalScanImage: vi.fn(),
      deleteLocalScan: vi.fn(),
      clearLocalHistory: vi.fn(),
      resetScannedWebsites: vi.fn(async () => {}),
      getActiveBrowser: vi.fn(),
      getRecentActivity: vi.fn(),
      scanLocalFilePath,
      scanManualImage: vi.fn(),
      trashLocalFile,
    };

    render(
      <BatchScanView
        client={desktopClient}
        desktopClient={desktopClient}
        onOpenProviders={() => {}}
      />,
    );

    await waitFor(() => expect(dragDropHandlers).toHaveLength(1));

    await act(async () => {
      dragDropHandlers[0]?.({
        payload: {
          type: "drop",
          paths: ["C:\\Users\\demo\\Downloads\\HoaDon.pdf.exe"],
          position: { x: 100, y: 100 },
        },
      });
    });

    await waitFor(() =>
      expect(scanLocalFilePath).toHaveBeenCalledWith(
        "C:\\Users\\demo\\Downloads\\HoaDon.pdf.exe",
        undefined,
      ),
    );
    await waitFor(() =>
      expect(
        screen.getByRole("button", { name: "Chuyển vào Thùng rác" }),
      ).toBeTruthy(),
    );

    fireEvent.click(
      screen.getByRole("button", { name: "Chuyển vào Thùng rác" }),
    );
    fireEvent.click(
      screen.getByRole("button", { name: "Xác nhận đưa vào Thùng rác" }),
    );

    await waitFor(() =>
      expect(trashLocalFile).toHaveBeenCalledWith(
        "C:\\Users\\demo\\Downloads\\HoaDon.pdf.exe",
        true,
      ),
    );
    await waitFor(() =>
      expect(screen.getByText("Đã đưa vào Thùng rác")).toBeTruthy(),
    );
  });
});
