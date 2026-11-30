import type { z } from "zod";
import { VergilApiError } from "./errors.js";
import {
  ActiveBrowserSnapshotSchema,
  ApiErrorSchema,
  BrowserActivityEventSchema,
  CliLoginRequestSchema,
  CliLoginResponseSchema,
  ConnectCliProviderRequestSchema,
  ConnectCliProviderResponseSchema,
  FeedbackRequestSchema,
  FeedbackResponseSchema,
  HealthResponseSchema,
  MonthlyStatsSchema,
  ProtectionStatusSchema,
  ProviderSettingsResponseSchema,
  ScanReportPageSchema,
  ScanReportSchema,
  ScanRequestSchema,
  TestLayaResponseSchema,
  TestProviderRequestSchema,
  TestProviderResponseSchema,
  ThreatListPageSchema,
  TriageRequestSchema,
  TriageResponseSchema,
  UpdateProviderSettingsRequestSchema,
  type ActiveBrowserSnapshot,
  type AlertUserAction,
  type BrowserActivityEvent,
  type CliLoginRequest,
  type CliLoginResponse,
  type ConnectCliProviderRequest,
  type ConnectCliProviderResponse,
  type EntryPoint,
  type FeedbackRequestInput,
  type FeedbackResponse,
  type HealthResponse,
  type MonthlyStats,
  type ProtectionMode,
  type ProtectionStatus,
  type ProviderSettingsResponse,
  type ScanHistoryQuery,
  type ScanReport,
  type ScanReportPage,
  type ScanRequestInput,
  type TestLayaResponse,
  type TestProviderRequest,
  type TestProviderResponse,
  type ThreatListPage,
  type ThreatSyncQuery,
  type TriageRequest,
  type TriageResponse,
  type UpdateProviderSettingsRequest,
} from "./schemas.js";

export type RuntimeKind = "TAURI_DESKTOP" | "WEB_HTTP";

export interface VergilClient {
  readonly runtime: RuntimeKind;
  getHealth(signal?: AbortSignal): Promise<HealthResponse>;
  createScan(input: ScanRequestInput, signal?: AbortSignal): Promise<ScanReport>;
  listScans(query?: ScanHistoryQuery, signal?: AbortSignal): Promise<ScanReportPage>;
  submitFeedback(
    input: FeedbackRequestInput,
    idempotencyKey: string,
    signal?: AbortSignal,
  ): Promise<FeedbackResponse>;
  listThreats(query?: ThreatSyncQuery, signal?: AbortSignal): Promise<ThreatListPage>;
  getProviderSettings(
    signal?: AbortSignal,
    options?: { refresh?: boolean },
  ): Promise<ProviderSettingsResponse>;
  updateProviderSettings(
    input: UpdateProviderSettingsRequest,
    signal?: AbortSignal,
  ): Promise<ProviderSettingsResponse>;
  connectCliProvider(
    input: ConnectCliProviderRequest,
    signal?: AbortSignal,
  ): Promise<ConnectCliProviderResponse>;
  startCliLogin(
    input: CliLoginRequest,
    signal?: AbortSignal,
  ): Promise<CliLoginResponse>;
  testProviderConnection(
    input?: TestProviderRequest,
    signal?: AbortSignal,
  ): Promise<TestProviderResponse>;
  triageUrl(input: TriageRequest, signal?: AbortSignal): Promise<TriageResponse>;
  testLayaConnection(signal?: AbortSignal): Promise<TestLayaResponse>;
}

export interface DesktopControlClient extends VergilClient {
  getProtectionStatus(): Promise<ProtectionStatus>;
  setProtectionEnabled(enabled: boolean): Promise<ProtectionStatus>;
  setProtectionMode(mode: ProtectionMode): Promise<ProtectionStatus>;
  resolveAlert(scanId: string, action: AlertUserAction): Promise<void>;
  getMonthlyStats(): Promise<MonthlyStats>;
  getLocalScanImage(scanId: string): Promise<string | null>;
  getActiveBrowser(): Promise<ActiveBrowserSnapshot | null>;
  getRecentActivity(): Promise<BrowserActivityEvent[]>;
}

export interface HttpVergilClientOptions {
  baseUrl: string;
  entryPoint?: EntryPoint;
  apiKey?: string;
  timeoutMs?: number;
  maxRetries?: number;
  retryDelayMs?: number;
  fetchImpl?: typeof fetch;
}

const RETRYABLE_STATUSES = new Set([502, 503, 504]);

export class HttpVergilClient implements VergilClient {
  public readonly runtime: RuntimeKind = "WEB_HTTP";
  private readonly baseUrl: string;
  private readonly entryPoint: EntryPoint;
  private readonly apiKey: string | undefined;
  private readonly timeoutMs: number;
  private readonly maxRetries: number;
  private readonly retryDelayMs: number;
  private readonly fetchImpl: typeof fetch;

  constructor(options: HttpVergilClientOptions) {
    this.baseUrl = options.baseUrl.replace(/\/+$/, "");
    this.entryPoint = options.entryPoint ?? "WEB_DEMO";
    this.apiKey = options.apiKey;
    this.timeoutMs = options.timeoutMs ?? 10_000;
    this.maxRetries = options.maxRetries ?? 2;
    this.retryDelayMs = options.retryDelayMs ?? 150;
    this.fetchImpl = options.fetchImpl ?? globalThis.fetch.bind(globalThis);
  }

  public async getHealth(signal?: AbortSignal): Promise<HealthResponse> {
    return this.request({
      method: "GET",
      path: "/api/v1/health",
      schema: HealthResponseSchema,
      idempotent: true,
      signal,
    });
  }

  public async createScan(
    input: ScanRequestInput,
    signal?: AbortSignal,
  ): Promise<ScanReport> {
    const validated = ScanRequestSchema.parse(input);
    return this.request({
      method: "POST",
      path: "/api/v1/scans",
      body: validated,
      schema: ScanReportSchema,
      idempotent: false,
      timeoutMs: Math.max(this.timeoutMs, 48_000),
      signal,
    });
  }

  public async listScans(
    query: ScanHistoryQuery = {},
    signal?: AbortSignal,
  ): Promise<ScanReportPage> {
    const qs = buildQueryString(query);
    return this.request({
      method: "GET",
      path: `/api/v1/scans${qs}`,
      schema: ScanReportPageSchema,
      idempotent: true,
      signal,
    });
  }

  public async submitFeedback(
    input: FeedbackRequestInput,
    idempotencyKey: string,
    signal?: AbortSignal,
  ): Promise<FeedbackResponse> {
    if (idempotencyKey.trim().length === 0) {
      throw new VergilApiError({
        status: 422,
        code: "VALIDATION_ERROR",
        message: "idempotencyKey must not be empty",
      });
    }
    const validated = FeedbackRequestSchema.parse(input);
    return this.request({
      method: "POST",
      path: "/api/v1/feedback",
      body: validated,
      extraHeaders: { "Idempotency-Key": idempotencyKey },
      schema: FeedbackResponseSchema,
      idempotent: true,
      signal,
    });
  }

  public async listThreats(
    query: ThreatSyncQuery = {},
    signal?: AbortSignal,
  ): Promise<ThreatListPage> {
    const qs = buildQueryString(query);
    return this.request({
      method: "GET",
      path: `/api/v1/threats${qs}`,
      schema: ThreatListPageSchema,
      idempotent: true,
      signal,
    });
  }

  public async getProviderSettings(
    signal?: AbortSignal,
    options?: { refresh?: boolean },
  ): Promise<ProviderSettingsResponse> {
    const path = options?.refresh ? "/api/v1/providers?refresh=true" : "/api/v1/providers";
    return this.request({
      method: "GET",
      path,
      schema: ProviderSettingsResponseSchema,
      idempotent: true,
      timeoutMs: options?.refresh ? Math.max(this.timeoutMs, 15_000) : this.timeoutMs,
      signal,
    });
  }

  public async updateProviderSettings(
    input: UpdateProviderSettingsRequest,
    signal?: AbortSignal,
  ): Promise<ProviderSettingsResponse> {
    const validated = UpdateProviderSettingsRequestSchema.parse(input);
    return this.request({
      method: "PUT",
      path: "/api/v1/providers",
      body: validated,
      schema: ProviderSettingsResponseSchema,
      idempotent: true,
      signal,
    });
  }

  public async connectCliProvider(
    input: ConnectCliProviderRequest,
    signal?: AbortSignal,
  ): Promise<ConnectCliProviderResponse> {
    const validated = ConnectCliProviderRequestSchema.parse(input);
    return this.request({
      method: "POST",
      path: "/api/v1/providers/cli/connect",
      body: validated,
      schema: ConnectCliProviderResponseSchema,
      idempotent: false,
      timeoutMs: Math.max(this.timeoutMs, 25_000),
      signal,
    });
  }

  public async startCliLogin(
    input: CliLoginRequest,
    signal?: AbortSignal,
  ): Promise<CliLoginResponse> {
    const validated = CliLoginRequestSchema.parse(input);
    return this.request({
      method: "POST",
      path: "/api/v1/providers/cli/login",
      body: validated,
      schema: CliLoginResponseSchema,
      idempotent: false,
      timeoutMs: Math.max(this.timeoutMs, 15_000),
      signal,
    });
  }

  public async testProviderConnection(
    input: TestProviderRequest = {},
    signal?: AbortSignal,
  ): Promise<TestProviderResponse> {
    const validated = TestProviderRequestSchema.parse(input);
    return this.request({
      method: "POST",
      path: "/api/v1/providers/test",
      body: validated,
      schema: TestProviderResponseSchema,
      idempotent: false,
      timeoutMs: Math.max(this.timeoutMs, 25_000),
      signal,
    });
  }

  public async triageUrl(
    input: TriageRequest,
    signal?: AbortSignal,
  ): Promise<TriageResponse> {
    const validated = TriageRequestSchema.parse(input);
    return this.request({
      method: "POST",
      path: "/api/v1/triage",
      body: validated,
      schema: TriageResponseSchema,
      idempotent: true,
      signal,
    });
  }

  public async testLayaConnection(signal?: AbortSignal): Promise<TestLayaResponse> {
    return this.request({
      method: "POST",
      path: "/api/v1/triage/test",
      body: {},
      schema: TestLayaResponseSchema,
      idempotent: false,
      timeoutMs: Math.max(this.timeoutMs, 120_000),
      signal,
    });
  }

  private async request<TSchema extends z.ZodType>(params: {
    method: "GET" | "POST" | "PUT";
    path: string;
    body?: unknown;
    extraHeaders?: Record<string, string>;
    schema: TSchema;
    idempotent: boolean;
    timeoutMs?: number;
    signal?: AbortSignal | undefined;
  }): Promise<z.infer<TSchema>> {
    const maxAttempts = params.idempotent ? this.maxRetries + 1 : 1;
    const effectiveTimeoutMs = params.timeoutMs ?? this.timeoutMs;
    let attempt = 0;

    while (attempt < maxAttempts) {
      attempt += 1;
      const requestId = globalThis.crypto.randomUUID();
      const headers: Record<string, string> = {
        Accept: "application/json",
        "X-Request-Id": requestId,
        "X-Entry-Point": this.entryPoint,
        ...params.extraHeaders,
      };
      if (this.apiKey !== undefined && this.apiKey.length > 0) {
        headers["X-API-Key"] = this.apiKey;
      }
      if (params.body !== undefined) {
        headers["Content-Type"] = "application/json";
      }

      const controller = new AbortController();
      let timedOut = false;
      const timer = setTimeout(() => {
        timedOut = true;
        controller.abort(new Error(`Request timed out after ${effectiveTimeoutMs}ms`));
      }, effectiveTimeoutMs);
      const onExternalAbort = () => controller.abort(params.signal?.reason);
      params.signal?.addEventListener("abort", onExternalAbort, { once: true });

      try {
        const init: RequestInit = {
          method: params.method,
          headers,
          signal: controller.signal,
        };
        if (params.body !== undefined) {
          init.body = JSON.stringify(params.body);
        }

        const response = await this.fetchImpl(`${this.baseUrl}${params.path}`, init);

        if (response.ok) {
          const json: unknown = await response.json();
          const parsed = params.schema.safeParse(json);
          if (!parsed.success) {
            throw new VergilApiError({
              status: response.status,
              code: "INVALID_RESPONSE",
              message: "Backend response failed contract schema validation",
              requestId: response.headers.get("x-request-id") ?? requestId,
            });
          }
          return parsed.data;
        }

        if (params.idempotent && RETRYABLE_STATUSES.has(response.status) && attempt < maxAttempts) {
          await sleep(this.retryDelayMs * attempt);
          continue;
        }

        const errorBody: unknown = await response.json().catch(() => null);
        const parsedError = ApiErrorSchema.safeParse(errorBody);
        if (parsedError.success) {
          throw VergilApiError.fromEnvelope(response.status, parsedError.data);
        }

        throw new VergilApiError({
          status: response.status,
          code: "INTERNAL_ERROR",
          message: `HTTP request failed with status ${response.status}`,
          requestId: response.headers.get("x-request-id") ?? requestId,
        });
      } catch (err) {
        if (err instanceof VergilApiError) {
          throw err;
        }
        const externallyAborted = params.signal?.aborted === true;
        if (params.idempotent && !externallyAborted && attempt < maxAttempts) {
          await sleep(this.retryDelayMs * attempt);
          continue;
        }
        const timeoutSeconds = Math.max(1, Math.round(effectiveTimeoutMs / 1000));
        const fallbackMessage = timedOut
          ? `Hết thời gian chờ phản hồi (${timeoutSeconds}s). Nếu hệ thống đang tải mô hình lần đầu, hãy đợi thêm rồi thử lại.`
          : err instanceof Error && err.message.trim().length > 0
            ? err.message
            : "Network request failed";
        throw new VergilApiError({
          status: 0,
          code: "NETWORK_ERROR",
          message: fallbackMessage,
          requestId,
        });
      } finally {
        clearTimeout(timer);
        params.signal?.removeEventListener("abort", onExternalAbort);
      }
    }

    throw new VergilApiError({
      status: 0,
      code: "NETWORK_ERROR",
      message: "Request exhausted retry attempts",
    });
  }
}

export type TauriInvokeFn = <T>(
  cmd: string,
  args?: Record<string, unknown>,
) => Promise<T>;

export class TauriVergilClient implements DesktopControlClient {
  public readonly runtime: RuntimeKind = "TAURI_DESKTOP";
  private readonly invoke: TauriInvokeFn;
  private readonly httpFallback: HttpVergilClient;

  constructor(invoke: TauriInvokeFn, httpOptions: HttpVergilClientOptions) {
    this.invoke = invoke;
    this.httpFallback = new HttpVergilClient({
      ...httpOptions,
      entryPoint: "DESKTOP_APP",
    });
  }

  public getHealth(signal?: AbortSignal): Promise<HealthResponse> {
    return this.httpFallback.getHealth(signal);
  }

  public async createScan(input: ScanRequestInput): Promise<ScanReport> {
    const validated = ScanRequestSchema.parse(input);
    const raw = await this.invoke<unknown>("trigger_manual_scan", {
      request: validated,
    });
    return ScanReportSchema.parse(raw);
  }

  public async listScans(query: ScanHistoryQuery = {}): Promise<ScanReportPage> {
    const raw = await this.invoke<unknown>("list_local_history", { query });
    return ScanReportPageSchema.parse(raw);
  }

  public async submitFeedback(
    input: FeedbackRequestInput,
    idempotencyKey: string,
  ): Promise<FeedbackResponse> {
    const validated = FeedbackRequestSchema.parse(input);
    const raw = await this.invoke<unknown>("submit_feedback", {
      request: validated,
      idempotencyKey,
    });
    return FeedbackResponseSchema.parse(raw);
  }

  public listThreats(
    query?: ThreatSyncQuery,
    signal?: AbortSignal,
  ): Promise<ThreatListPage> {
    return this.httpFallback.listThreats(query, signal);
  }

  public getProviderSettings(
    signal?: AbortSignal,
    options?: { refresh?: boolean },
  ): Promise<ProviderSettingsResponse> {
    return this.httpFallback.getProviderSettings(signal, options);
  }

  public updateProviderSettings(
    input: UpdateProviderSettingsRequest,
    signal?: AbortSignal,
  ): Promise<ProviderSettingsResponse> {
    return this.httpFallback.updateProviderSettings(input, signal);
  }

  public connectCliProvider(
    input: ConnectCliProviderRequest,
    signal?: AbortSignal,
  ): Promise<ConnectCliProviderResponse> {
    return this.httpFallback.connectCliProvider(input, signal);
  }

  public startCliLogin(
    input: CliLoginRequest,
    signal?: AbortSignal,
  ): Promise<CliLoginResponse> {
    return this.httpFallback.startCliLogin(input, signal);
  }

  public testProviderConnection(
    input?: TestProviderRequest,
    signal?: AbortSignal,
  ): Promise<TestProviderResponse> {
    return this.httpFallback.testProviderConnection(input, signal);
  }

  public triageUrl(
    input: TriageRequest,
    signal?: AbortSignal,
  ): Promise<TriageResponse> {
    return this.httpFallback.triageUrl(input, signal);
  }

  public testLayaConnection(signal?: AbortSignal): Promise<TestLayaResponse> {
    return this.httpFallback.testLayaConnection(signal);
  }

  public async getProtectionStatus(): Promise<ProtectionStatus> {
    const raw = await this.invoke<unknown>("get_protection_status");
    return ProtectionStatusSchema.parse(raw);
  }

  public async setProtectionEnabled(enabled: boolean): Promise<ProtectionStatus> {
    const raw = await this.invoke<unknown>("set_protection_enabled", { enabled });
    return ProtectionStatusSchema.parse(raw);
  }

  public async setProtectionMode(mode: ProtectionMode): Promise<ProtectionStatus> {
    const raw = await this.invoke<unknown>("set_protection_mode", { mode });
    return ProtectionStatusSchema.parse(raw);
  }

  public async resolveAlert(
    scanId: string,
    action: AlertUserAction,
  ): Promise<void> {
    await this.invoke<void>("resolve_alert", { scanId, action });
  }

  public async getMonthlyStats(): Promise<MonthlyStats> {
    const raw = await this.invoke<unknown>("get_monthly_stats");
    return MonthlyStatsSchema.parse(raw);
  }

  public async getLocalScanImage(scanId: string): Promise<string | null> {
    const raw = await this.invoke<unknown>("get_local_scan_image", { scanId });
    if (raw === null || raw === undefined) return null;
    if (typeof raw === "string" && raw.startsWith("data:image/")) {
      return raw;
    }
    return null;
  }

  public async getActiveBrowser(): Promise<ActiveBrowserSnapshot | null> {
    const raw = await this.invoke<unknown>("get_active_browser");
    if (raw === null || raw === undefined) return null;
    return ActiveBrowserSnapshotSchema.parse(raw);
  }

  public async getRecentActivity(): Promise<BrowserActivityEvent[]> {
    const raw = await this.invoke<unknown>("get_recent_activity");
    return BrowserActivityEventSchema.array().parse(raw);
  }
}

export function isTauriRuntime(): boolean {
  return (
    typeof globalThis !== "undefined" &&
    "__TAURI_INTERNALS__" in (globalThis as Record<string, unknown>)
  );
}

export function createVergilClient(
  options: HttpVergilClientOptions & { tauriInvoke?: TauriInvokeFn },
): VergilClient {
  if (isTauriRuntime() && options.tauriInvoke !== undefined) {
    return new TauriVergilClient(options.tauriInvoke, options);
  }
  return new HttpVergilClient(options);
}

function buildQueryString(params: object): string {
  const search = new URLSearchParams();
  for (const [key, value] of Object.entries(params)) {
    if (value !== undefined && value !== null) {
      search.set(key, String(value));
    }
  }
  const encoded = search.toString();
  return encoded.length > 0 ? `?${encoded}` : "";
}

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}
