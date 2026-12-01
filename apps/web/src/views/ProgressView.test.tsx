import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import {
  ProgressView,
  progressPercent,
  type ProgressStep,
  type ScanProgressSnapshot,
} from "./ProgressView.js";

afterEach(() => {
  cleanup();
});

function step(
  agent: ProgressStep["agent"],
  state: ProgressStep["state"],
  extra: Partial<ProgressStep> = {},
): ProgressStep {
  return { agent, state, latencyMs: null, score: null, summaryVi: null, ...extra };
}

function makeSnapshot(
  overrides: Partial<ScanProgressSnapshot> = {},
): ScanProgressSnapshot {
  return {
    progressId: "33333333-3333-4333-8333-333333333333",
    channel: "WEB_URL",
    targetPreview: "https://momo-vn.com/nhan-qua",
    startedAtMs: Date.now(),
    phase: "RUNNING",
    steps: [
      step("DOMAIN", "OK", { latencyMs: 12, score: 94 }),
      step("CONTENT_CHAT", "RUNNING"),
      step("FORM_VISUAL", "PENDING"),
      step("EXPLAINER", "PENDING"),
    ],
    riskScore: null,
    riskLevel: null,
    message: null,
    ...overrides,
  };
}

function stateOf(label: RegExp): string | null {
  return screen.getByText(label).closest("li")?.getAttribute("data-state") ?? null;
}

describe("ProgressView", () => {
  it("shows each stage with its own state while a scan is running", () => {
    render(<ProgressView initialSnapshot={makeSnapshot()} />);

    expect(screen.getByText("Vergil đang kiểm tra")).toBeTruthy();
    expect(screen.getByText("https://momo-vn.com/nhan-qua")).toBeTruthy();
    expect(stateOf(/tên miền/)).toBe("OK");
    expect(stateOf(/nội dung/)).toBe("RUNNING");
    expect(stateOf(/biểu mẫu/)).toBe("PENDING");
    expect(stateOf(/Tổng hợp/)).toBe("PENDING");

    const bar = screen.getByRole("progressbar");
    // 1 finished + 1 running (half) of 4 stages.
    expect(bar.getAttribute("aria-valuenow")).toBe("38");
  });

  it("marks an unavailable agent as not checked instead of implying it passed", () => {
    render(
      <ProgressView
        initialSnapshot={makeSnapshot({
          steps: [
            step("DOMAIN", "OK", { latencyMs: 9 }),
            step("CONTENT_CHAT", "FAILED", { latencyMs: 3500 }),
            step("FORM_VISUAL", "TIMED_OUT", { latencyMs: 2200 }),
            step("EXPLAINER", "RUNNING"),
          ],
          riskScore: 35,
          riskLevel: "MEDIUM",
        })}
      />,
    );

    expect(stateOf(/nội dung/)).toBe("FAILED");
    expect(stateOf(/biểu mẫu/)).toBe("TIMED_OUT");
    expect(screen.getByText("Lỗi, chưa kiểm tra được")).toBeTruthy();
    expect(screen.getByText("Quá thời gian, chưa kiểm tra được")).toBeTruthy();
    expect(screen.getByText("Tạm tính")).toBeTruthy();
  });

  it("shows the final verdict and warns when the result is incomplete", () => {
    render(
      <ProgressView
        initialSnapshot={makeSnapshot({
          phase: "DONE",
          steps: [
            step("DOMAIN", "OK", { latencyMs: 9 }),
            step("CONTENT_CHAT", "FAILED", { latencyMs: 3500 }),
            step("FORM_VISUAL", "OK", { latencyMs: 4 }),
            step("EXPLAINER", "SKIPPED"),
          ],
          riskScore: 92,
          riskLevel: "CRITICAL",
        })}
      />,
    );

    expect(screen.getByText("Đã kiểm tra xong")).toBeTruthy();
    expect(screen.getByRole("progressbar").getAttribute("aria-valuenow")).toBe(
      "100",
    );
    expect(within(screen.getByRole("status")).getByText(/Nguy hiểm|Nguy hi/)).toBeTruthy();
    expect(screen.getByText(/chưa đầy đủ/)).toBeTruthy();
    expect(screen.queryByText("Tạm tính")).toBeNull();
  });

  it("shows the failure message when the scan could not run", () => {
    render(
      <ProgressView
        initialSnapshot={makeSnapshot({
          phase: "FAILED",
          message: "AI provider failed",
        })}
      />,
    );
    expect(screen.getByText("Không kiểm tra được")).toBeTruthy();
    expect(screen.getByText("AI provider failed")).toBeTruthy();
  });

  it("renders a placeholder until the first snapshot arrives", () => {
    render(<ProgressView />);
    expect(screen.getByText("Đang chuẩn bị quét...")).toBeTruthy();
  });

  it("computes percent from finished and running stages", () => {
    expect(progressPercent([])).toBe(0);
    expect(
      progressPercent([
        step("DOMAIN", "OK"),
        step("CONTENT_CHAT", "SKIPPED"),
        step("FORM_VISUAL", "FAILED"),
        step("EXPLAINER", "OK"),
      ]),
    ).toBe(100);
  });
});
