import { z } from "zod";

export const SCHEMA_VERSION = "1.0" as const;

export const MAX_URL_LEN = 2048;
export const MAX_TEXT_LEN = 20_000;
export const MAX_HTML_SNIPPET_LEN = 30_000;
export const MAX_BASE64_LEN = 7_000_000;
export const MAX_EXTRACTED_URLS = 20;
export const MAX_NOTE_LEN = 1000;
export const DEFAULT_PAGE_SIZE = 20;
export const MAX_PAGE_SIZE = 100;

export type ScanId = string & { readonly __brand: "ScanId" };
export type ClientId = string & { readonly __brand: "ClientId" };
export type FeedbackId = string & { readonly __brand: "FeedbackId" };
export type ThreatId = string & { readonly __brand: "ThreatId" };

const uuidString = z.uuid();

export const ScanIdSchema = uuidString.transform((v) => v as ScanId);
export const ClientIdSchema = uuidString.transform((v) => v as ClientId);
export const FeedbackIdSchema = uuidString.transform((v) => v as FeedbackId);
export const ThreatIdSchema = uuidString.transform((v) => v as ThreatId);

export const HttpUrlSchema = z
  .string()
  .min(1)
  .max(MAX_URL_LEN)
  .superRefine((raw, ctx) => {
    let parsed: URL;
    try {
      parsed = new URL(raw);
    } catch {
      ctx.addIssue({
        code: "custom",
        message: "URL could not be parsed",
      });
      return;
    }
    if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
      ctx.addIssue({
        code: "custom",
        message: "URL must use http or https scheme",
      });
    }
    if (parsed.username !== "" || parsed.password !== "") {
      ctx.addIssue({
        code: "custom",
        message: "URL must not embed username or password credentials",
      });
    }
  });

export const ApiErrorCodeSchema = z.enum([
  "MALFORMED_JSON",
  "UNAUTHORIZED",
  "NOT_FOUND",
  "CONFLICT",
  "IDEMPOTENCY_IN_FLIGHT",
  "PAYLOAD_TOO_LARGE",
  "VALIDATION_ERROR",
  "IDEMPOTENCY_KEY_REUSED",
  "RATE_LIMITED",
  "INTERNAL_ERROR",
  "NOT_IMPLEMENTED",
  "SERVICE_UNAVAILABLE",
  "AGENT_TIMEOUT",
]);
export type ApiErrorCode = z.infer<typeof ApiErrorCodeSchema>;

export const FieldViolationSchema = z.object({
  field: z.string().min(1),
  code: z.string().min(1),
  message: z.string().min(1),
});
export type FieldViolation = z.infer<typeof FieldViolationSchema>;

export const ApiErrorSchema = z.object({
  error: z.object({
    code: ApiErrorCodeSchema,
    message: z.string().min(1),
    requestId: z.uuid(),
    details: z.array(FieldViolationSchema).optional().default([]),
  }),
});
export type ApiError = z.infer<typeof ApiErrorSchema>;

export const RiskLevelSchema = z.enum(["LOW", "MEDIUM", "HIGH", "CRITICAL"]);
export type RiskLevel = z.infer<typeof RiskLevelSchema>;

export const RecommendedActionSchema = z.enum([
  "ALLOW",
  "TOAST_WARN",
  "OVERLAY_BLOCK",
]);
export type RecommendedAction = z.infer<typeof RecommendedActionSchema>;

export const ScanChannelSchema = z.enum([
  "WEB_URL",
  "CHAT_TEXT",
  "CHAT_IMAGE",
  "FILE_DOWNLOAD",
  "REMOTE_ACCESS",
]);
export type ScanChannel = z.infer<typeof ScanChannelSchema>;

export const AgentKindSchema = z.enum([
  "DOMAIN",
  "CONTENT_CHAT",
  "FORM_VISUAL",
  "EXPLAINER",
]);
export type AgentKind = z.infer<typeof AgentKindSchema>;

export const EntryPointSchema = z.enum([
  "DESKTOP_APP",
  "WEB_DEMO",
  "API_CLIENT",
  "CLI",
]);
export type EntryPoint = z.infer<typeof EntryPointSchema>;

export const FeedbackVerdictSchema = z.enum([
  "TRUE_POSITIVE",
  "FALSE_POSITIVE",
]);
export type FeedbackVerdict = z.infer<typeof FeedbackVerdictSchema>;

export const ThreatListKindSchema = z.enum(["BLACKLIST", "WHITELIST"]);
export type ThreatListKind = z.infer<typeof ThreatListKindSchema>;

export const ThreatIndicatorTypeSchema = z.enum([
  "DOMAIN",
  "URL",
  "FILE_HASH",
  "PHONE_OR_ACCOUNT",
]);
export type ThreatIndicatorType = z.infer<typeof ThreatIndicatorTypeSchema>;

export const DbStatusSchema = z.enum([
  "CONNECTED",
  "DISCONNECTED",
  "NOT_CONFIGURED",
]);
export type DbStatus = z.infer<typeof DbStatusSchema>;

const ScanInputUrlSchema = z.object({
  type: z.literal("URL"),
  url: HttpUrlSchema,
  pageTitle: z.string().max(512).optional(),
  htmlSnippet: z.string().max(MAX_HTML_SNIPPET_LEN).optional(),
  extractedText: z.string().max(MAX_TEXT_LEN).optional(),
  screenshotBase64: z.string().max(MAX_BASE64_LEN).optional(),
  activeRemoteTools: z.array(z.string()).max(20).optional().default([]),
});

const ScanInputChatSchema = z.object({
  type: z.literal("CHAT"),
  text: z.string().max(MAX_TEXT_LEN).optional(),
  extractedUrls: z
    .array(HttpUrlSchema)
    .max(MAX_EXTRACTED_URLS)
    .optional()
    .default([]),
  imageBase64: z.string().max(MAX_BASE64_LEN).optional(),
  sourceApp: z.string().max(128).optional(),
});

const ScanInputFileSchema = z.object({
  type: z.literal("FILE"),
  fileName: z.string().trim().min(1).max(255),
  sha256: z
    .string()
    .regex(/^[0-9a-fA-F]{64}$/, "sha256 must be a 64-character hex string")
    .optional(),
  extractedUrls: z
    .array(HttpUrlSchema)
    .max(MAX_EXTRACTED_URLS)
    .optional()
    .default([]),
  extractedPdfText: z.string().max(MAX_TEXT_LEN).optional(),
  isDoubleExtension: z.boolean(),
});

export const ScanInputSchema = z
  .discriminatedUnion("type", [
    ScanInputUrlSchema,
    ScanInputChatSchema,
    ScanInputFileSchema,
  ])
  .superRefine((val, ctx) => {
    if (val.type === "CHAT") {
      const hasText = val.text !== undefined && val.text.trim().length > 0;
      const hasImage =
        val.imageBase64 !== undefined && val.imageBase64.trim().length > 0;
      const hasUrls = val.extractedUrls.length > 0;
      if (!hasText && !hasImage && !hasUrls) {
        ctx.addIssue({
          code: "custom",
          message:
            "Chat scan requires at least one of text, extractedUrls, or imageBase64",
        });
      }
    }
  });
export type ScanInput = z.infer<typeof ScanInputSchema>;

export const ScanRequestSchema = z.object({
  clientId: ClientIdSchema.optional(),
  channel: ScanChannelSchema,
  input: ScanInputSchema,
  clientLatencyMs: z.number().int().nonnegative().optional(),
});
export type ScanRequest = z.infer<typeof ScanRequestSchema>;
export type ScanRequestInput = z.input<typeof ScanRequestSchema>;

export const AgentFindingSchema = z.object({
  agent: AgentKindSchema,
  score: z.number().int().min(0).max(100),
  confidence: z.number().min(0).max(1),
  signals: z.array(z.string()).default([]),
  summaryVi: z.string(),
  latencyMs: z.number().int().nonnegative(),
  timedOut: z.boolean().default(false),
});
export type AgentFinding = z.infer<typeof AgentFindingSchema>;

export const VerifyQuestionSchema = z.object({
  questionVi: z.string().min(1),
  safeAnswerHintVi: z.string().min(1),
});
export type VerifyQuestion = z.infer<typeof VerifyQuestionSchema>;

export const AppliedSkillRefSchema = z.object({
  skillId: z.string().min(1),
  name: z.string().min(1),
  version: z.number().int().min(1),
});
export type AppliedSkillRef = z.infer<typeof AppliedSkillRefSchema>;

export const ScanReportSchema = z.object({
  schemaVersion: z.string().min(1),
  scanId: ScanIdSchema,
  createdAt: z.iso.datetime(),
  channel: ScanChannelSchema,
  targetPreview: z.string(),
  riskLevel: RiskLevelSchema,
  riskScore: z.number().int().min(0).max(100),
  recommendedAction: RecommendedActionSchema,
  headlineVi: z.string(),
  explanationVi: z.string(),
  reasonsVi: z.array(z.string()),
  verifyQuestions: z.array(VerifyQuestionSchema),
  agentFindings: z.array(AgentFindingSchema),
  appliedSkills: z.array(AppliedSkillRefSchema).optional(),
  totalLatencyMs: z.number().int().nonnegative(),
});
export type ScanReport = z.infer<typeof ScanReportSchema>;

export const FeedbackRequestSchema = z.object({
  scanId: ScanIdSchema,
  verdict: FeedbackVerdictSchema,
  note: z.string().max(MAX_NOTE_LEN).optional(),
  clientId: ClientIdSchema.optional(),
});
export type FeedbackRequest = z.infer<typeof FeedbackRequestSchema>;
export type FeedbackRequestInput = z.input<typeof FeedbackRequestSchema>;

export const FeedbackResponseSchema = z.object({
  feedbackId: FeedbackIdSchema,
  scanId: ScanIdSchema,
  verdict: FeedbackVerdictSchema,
  createdAt: z.iso.datetime(),
  replayed: z.boolean(),
});
export type FeedbackResponse = z.infer<typeof FeedbackResponseSchema>;

export const ThreatEntrySchema = z.object({
  threatId: ThreatIdSchema,
  listKind: ThreatListKindSchema,
  indicatorType: ThreatIndicatorTypeSchema,
  indicatorValue: z.string().min(1),
  reasonVi: z.string().optional(),
  confidence: z.number().min(0).max(1),
  updatedAt: z.iso.datetime(),
  isActive: z.boolean(),
});
export type ThreatEntry = z.infer<typeof ThreatEntrySchema>;

export const PaginationMetaSchema = z.object({
  page: z.number().int().min(1),
  pageSize: z.number().int().min(1).max(MAX_PAGE_SIZE),
  totalItems: z.number().int().nonnegative(),
  totalPages: z.number().int().nonnegative(),
});
export type PaginationMeta = z.infer<typeof PaginationMetaSchema>;

export function createPaginatedSchema<T extends z.ZodType>(itemSchema: T) {
  return z.object({
    data: z.array(itemSchema),
    pagination: PaginationMetaSchema,
  });
}

export const ThreatListPageSchema = createPaginatedSchema(ThreatEntrySchema);
export type ThreatListPage = z.infer<typeof ThreatListPageSchema>;

export const ScanReportPageSchema = createPaginatedSchema(ScanReportSchema);
export type ScanReportPage = z.infer<typeof ScanReportPageSchema>;

export const LivenessResponseSchema = z.object({
  status: z.string().min(1),
});
export type LivenessResponse = z.infer<typeof LivenessResponseSchema>;

export const ReadinessResponseSchema = z.object({
  status: z.string().min(1),
  dbStatus: DbStatusSchema,
});
export type ReadinessResponse = z.infer<typeof ReadinessResponseSchema>;

export const HealthResponseSchema = z.object({
  schemaVersion: z.string().min(1),
  status: z.string().min(1),
  service: z.string().min(1),
  version: z.string().min(1),
  dbStatus: DbStatusSchema,
  activeLlmBackend: z.string().min(1),
  uptimeSeconds: z.number().int().nonnegative(),
});
export type HealthResponse = z.infer<typeof HealthResponseSchema>;

export const ProtectionModeSchema = z.enum(["WARN_ONLY", "STRICT_GUARD"]);
export type ProtectionMode = z.infer<typeof ProtectionModeSchema>;

export const ProtectionStatusSchema = z.object({
  isEnabled: z.boolean(),
  mode: ProtectionModeSchema,
  backendConnected: z.boolean(),
});
export type ProtectionStatus = z.infer<typeof ProtectionStatusSchema>;

export const AlertUserActionSchema = z.enum([
  "CLOSE_AND_BLOCK",
  "CONTINUE_ANYWAY",
  "DISMISS",
]);
export type AlertUserAction = z.infer<typeof AlertUserActionSchema>;

export const MonthlyStatsSchema = z.object({
  month: z.string().regex(/^\d{4}-\d{2}$/),
  totalBlocked: z.number().int().nonnegative(),
  webBlocked: z.number().int().nonnegative(),
  chatBlocked: z.number().int().nonnegative(),
  fileBlocked: z.number().int().nonnegative(),
});
export type MonthlyStats = z.infer<typeof MonthlyStatsSchema>;

export const DesktopIpcStateSchema = z.object({
  status: ProtectionStatusSchema,
  monthlyStats: MonthlyStatsSchema,
});
export type DesktopIpcState = z.infer<typeof DesktopIpcStateSchema>;

export const ScanStartedEventSchema = z.object({
  scanId: ScanIdSchema,
  channel: ScanChannelSchema,
  targetPreview: z.string(),
});
export type ScanStartedEvent = z.infer<typeof ScanStartedEventSchema>;

export const AgentRunStatusSchema = z.enum(["OK", "FAILED", "TIMED_OUT", "SKIPPED"]);
export type AgentRunStatus = z.infer<typeof AgentRunStatusSchema>;

/** One NDJSON line of `POST /api/v1/scans/stream`; mirrors Rust `ScanProgressEvent`. */
export const ScanProgressEventSchema = z.discriminatedUnion("type", [
  z.object({
    type: z.literal("STARTED"),
    channel: ScanChannelSchema,
    targetPreview: z.string(),
  }),
  z.object({ type: z.literal("AGENT_STARTED"), agent: AgentKindSchema }),
  z.object({
    type: z.literal("AGENT_FINISHED"),
    agent: AgentKindSchema,
    status: AgentRunStatusSchema,
    score: z.number().int().min(0).max(100),
    confidence: z.number().min(0).max(1),
    latencyMs: z.number().int().nonnegative(),
    summaryVi: z.string(),
  }),
  z.object({
    type: z.literal("FUSED"),
    riskScore: z.number().int().min(0).max(100),
    riskLevel: RiskLevelSchema,
  }),
  z.object({ type: z.literal("COMPLETED"), report: ScanReportSchema }),
  z.object({
    type: z.literal("FAILED"),
    code: ApiErrorCodeSchema,
    message: z.string(),
  }),
]);
export type ScanProgressEvent = z.infer<typeof ScanProgressEventSchema>;

export const ProviderKindSchema = z.enum([
  "OPENAI_COMPATIBLE",
  "CLI_CLAUDE",
  "CLI_CODEX",
  "CLI_ANTIGRAVITY",
]);
export type ProviderKind = z.infer<typeof ProviderKindSchema>;

export const ApiFormatSchema = z.enum([
  "AUTO",
  "OPENAI_CHAT",
  "OPENAI_RESPONSES",
  "ANTHROPIC_MESSAGES",
  "GOOGLE_GEMINI",
  "AZURE_OPENAI",
  "BEDROCK_CONVERSE",
]);
export type ApiFormat = z.infer<typeof ApiFormatSchema>;

export const OpenAiCompatSettingsViewSchema = z.object({
  baseUrl: z.string(),
  model: z.string(),
  visionModel: z.string().optional(),
  apiFormat: ApiFormatSchema.optional(),
  hasApiKey: z.boolean(),
  apiKeyHint: z.string().optional(),
});
export type OpenAiCompatSettingsView = z.infer<
  typeof OpenAiCompatSettingsViewSchema
>;

export const CliAuthStatusSchema = z.enum([
  "AUTHENTICATED",
  "NEEDS_LOGIN",
  "NOT_INSTALLED",
  "UNAVAILABLE",
]);
export type CliAuthStatus = z.infer<typeof CliAuthStatusSchema>;

export const CliHarnessStatusSchema = z.object({
  provider: ProviderKindSchema,
  binary: z.string(),
  isAvailable: z.boolean(),
  authStatus: CliAuthStatusSchema.default("NOT_INSTALLED"),
  accountLabel: z.string().optional(),
  selectedModel: z.string().optional(),
  availableModels: z.array(z.string()).default([]),
  statusMessage: z.string().optional(),
});
export type CliHarnessStatus = z.infer<typeof CliHarnessStatusSchema>;

export const LayaModeSchema = z.enum(["LOCAL_EMBEDDED", "REMOTE_HTTP"]);
export type LayaMode = z.infer<typeof LayaModeSchema>;

export const LayaTriageSettingsViewSchema = z.object({
  enabled: z.boolean(),
  mode: LayaModeSchema.default("LOCAL_EMBEDDED"),
  variant: z.string().default("multilingual"),
  modelReady: z.boolean().default(false),
  baseUrl: z.string(),
  model: z.string().optional(),
  threshold: z.number().min(0.05).max(0.95),
  hasApiKey: z.boolean(),
  apiKeyHint: z.string().optional(),
});
export type LayaTriageSettingsView = z.infer<
  typeof LayaTriageSettingsViewSchema
>;

export const ProviderSettingsResponseSchema = z.object({
  defaultProvider: ProviderKindSchema,
  agentOverrides: z
    .partialRecord(AgentKindSchema, ProviderKindSchema)
    .default({}),
  openaiCompat: OpenAiCompatSettingsViewSchema,
  cliHarnesses: z.array(CliHarnessStatusSchema),
  layaTriage: LayaTriageSettingsViewSchema.default({
    enabled: false,
    mode: "LOCAL_EMBEDDED",
    variant: "multilingual",
    modelReady: false,
    baseUrl: "",
    threshold: 0.45,
    hasApiKey: false,
  }),
});
export type ProviderSettingsResponse = z.infer<
  typeof ProviderSettingsResponseSchema
>;

export const OpenAiCompatSettingsUpdateSchema = z.object({
  baseUrl: z.string().max(MAX_URL_LEN).optional(),
  apiKey: z.string().max(4096).optional(),
  model: z.string().max(200).optional(),
  visionModel: z.string().max(200).optional(),
  apiFormat: ApiFormatSchema.optional(),
});
export type OpenAiCompatSettingsUpdate = z.infer<
  typeof OpenAiCompatSettingsUpdateSchema
>;

export const LayaTriageSettingsUpdateSchema = z.object({
  enabled: z.boolean().optional(),
  mode: LayaModeSchema.optional(),
  variant: z.string().max(64).optional(),
  baseUrl: z.string().max(MAX_URL_LEN).optional(),
  apiKey: z.string().max(4096).optional(),
  model: z.string().max(200).optional(),
  threshold: z.number().min(0.05).max(0.95).optional(),
});
export type LayaTriageSettingsUpdate = z.infer<
  typeof LayaTriageSettingsUpdateSchema
>;

export const UpdateProviderSettingsRequestSchema = z.object({
  defaultProvider: ProviderKindSchema.optional(),
  agentOverrides: z
    .partialRecord(AgentKindSchema, ProviderKindSchema)
    .optional(),
  openaiCompat: OpenAiCompatSettingsUpdateSchema.optional(),
  layaTriage: LayaTriageSettingsUpdateSchema.optional(),
  cliModels: z.partialRecord(ProviderKindSchema, z.string().max(200)).optional(),
});
export type UpdateProviderSettingsRequest = z.infer<
  typeof UpdateProviderSettingsRequestSchema
>;

export const ConnectCliProviderRequestSchema = z.object({
  provider: ProviderKindSchema,
  model: z.string().max(200).optional(),
});
export type ConnectCliProviderRequest = z.infer<
  typeof ConnectCliProviderRequestSchema
>;

export const ConnectCliProviderResponseSchema = z.object({
  ok: z.boolean(),
  provider: ProviderKindSchema,
  authStatus: CliAuthStatusSchema,
  message: z.string(),
  settings: ProviderSettingsResponseSchema.optional(),
});
export type ConnectCliProviderResponse = z.infer<
  typeof ConnectCliProviderResponseSchema
>;

export const CliLoginRequestSchema = z.object({
  provider: ProviderKindSchema,
});
export type CliLoginRequest = z.infer<typeof CliLoginRequestSchema>;

export const CliLoginResponseSchema = z.object({
  started: z.boolean(),
  provider: ProviderKindSchema,
  authStatus: CliAuthStatusSchema,
  message: z.string(),
});
export type CliLoginResponse = z.infer<typeof CliLoginResponseSchema>;

export const TestProviderRequestSchema = z.object({
  provider: ProviderKindSchema.optional(),
});
export type TestProviderRequest = z.infer<typeof TestProviderRequestSchema>;

export const TestProviderResponseSchema = z.object({
  ok: z.boolean(),
  provider: ProviderKindSchema,
  model: z.string().optional(),
  latencyMs: z.number().int().nonnegative(),
  message: z.string(),
});
export type TestProviderResponse = z.infer<typeof TestProviderResponseSchema>;

export const ListProviderModelsRequestSchema = z.object({
  baseUrl: z.string().min(1).max(MAX_URL_LEN),
  apiKey: z.string().max(4096).optional(),
  apiFormat: ApiFormatSchema.optional(),
});
export type ListProviderModelsRequest = z.infer<
  typeof ListProviderModelsRequestSchema
>;

export const ProviderModelOptionSchema = z.object({
  id: z.string().min(1),
  label: z.string().optional(),
  ownedBy: z.string().optional(),
});
export type ProviderModelOption = z.infer<typeof ProviderModelOptionSchema>;

export const ListProviderModelsResponseSchema = z.object({
  ok: z.boolean(),
  protocol: z.string(),
  models: z.array(ProviderModelOptionSchema).default([]),
  message: z.string().optional(),
});
export type ListProviderModelsResponse = z.infer<
  typeof ListProviderModelsResponseSchema
>;

export const TriageSourceSchema = z.enum([
  "LOCAL_GATE",
  "THREAT_LIST",
  "LAYA_SYSTEM_ONE",
]);
export type TriageSource = z.infer<typeof TriageSourceSchema>;

export const TriageDecisionSchema = z.enum([
  "SKIP_INTERNAL",
  "SKIP_OFFICIAL_WHITELIST",
  "SKIP_THREAT_WHITELIST",
  "SKIP_LAYA_BENIGN",
  "SCAN_LOOKALIKE",
  "SCAN_THREAT_BLACKLIST",
  "SCAN_LAYA_SUSPICIOUS",
  "SCAN_UNTRUSTED_UNKNOWN",
]);
export type TriageDecision = z.infer<typeof TriageDecisionSchema>;

export const TriageRequestSchema = z.object({
  url: z.string().min(1).max(MAX_URL_LEN),
  windowTitle: z.string().max(512).optional(),
  browserName: z.string().max(128).optional(),
  pageExcerpt: z.string().max(2000).optional(),
});
export type TriageRequest = z.infer<typeof TriageRequestSchema>;

/** `POST /api/v1/triage/chat`; mirrors Rust `ChatTriageRequest`. */
export const ChatTriageRequestSchema = z.object({
  text: z.string().trim().min(1).max(2000),
  sourceApp: z.string().max(128).optional(),
});
export type ChatTriageRequest = z.infer<typeof ChatTriageRequestSchema>;

export const TriageResponseSchema = z.object({
  shouldScan: z.boolean(),
  decision: TriageDecisionSchema,
  source: TriageSourceSchema,
  confidence: z.number().min(0).max(1),
  reasonVi: z.string(),
  latencyMs: z.number().int().nonnegative(),
});
export type TriageResponse = z.infer<typeof TriageResponseSchema>;

export const TestLayaResponseSchema = z.object({
  ok: z.boolean(),
  model: z.string().optional(),
  latencyMs: z.number().int().nonnegative(),
  message: z.string(),
});
export type TestLayaResponse = z.infer<typeof TestLayaResponseSchema>;

export const ActiveBrowserSnapshotSchema = z.object({
  browserName: z.string(),
  windowTitle: z.string(),
  url: z.string().optional(),
  host: z.string().optional(),
  observedAt: z.iso.datetime(),
});
export type ActiveBrowserSnapshot = z.infer<typeof ActiveBrowserSnapshotSchema>;

export const BrowserActivityEventSchema = z.object({
  id: z.uuid(),
  observedAt: z.iso.datetime(),
  browserName: z.string(),
  windowTitle: z.string(),
  url: z.string(),
  host: z.string(),
  triage: TriageResponseSchema,
  scanReport: ScanReportSchema.optional(),
  scanError: z.string().optional(),
});
export type BrowserActivityEvent = z.infer<typeof BrowserActivityEventSchema>;

export interface ScanHistoryQuery {
  page?: number;
  pageSize?: number;
  channel?: ScanChannel;
  riskLevel?: RiskLevel;
  clientId?: string;
}

export interface ThreatSyncQuery {
  page?: number;
  pageSize?: number;
  listKind?: ThreatListKind;
  updatedAfter?: string;
}

// ---------------------------------------------------------------------------
// Self-Learning Loop Contracts (Hermes-inspired)
// ---------------------------------------------------------------------------

export const MAX_GLOBAL_MEMORY_CHARS = 2400;
export const MAX_USER_PROFILE_CHARS = 1400;
export const MAX_SKILL_BODY_CHARS = 3000;
export const MAX_TEACH_LESSON_CHARS = 2000;

export const LearningApprovalModeSchema = z.enum([
  "STAGED_APPROVAL",
  "AUTO_APPLY_SAFE",
  "STRICT_APPROVAL",
]);
export type LearningApprovalMode = z.infer<typeof LearningApprovalModeSchema>;

export const LearningStorageModeSchema = z.enum([
  "HYBRID_POSTGRES_AND_FILES",
  "LOCAL_FILES_ONLY",
]);
export type LearningStorageMode = z.infer<typeof LearningStorageModeSchema>;

export const SkillScopeSchema = z.enum(["GLOBAL", "PERSONAL"]);
export type SkillScope = z.infer<typeof SkillScopeSchema>;

export const SkillOriginSchema = z.enum([
  "SEED",
  "LEARNED_FEEDBACK",
  "LEARNED_REVIEW",
  "MANUAL_TEACH",
]);
export type SkillOrigin = z.infer<typeof SkillOriginSchema>;

export const SkillStatusSchema = z.enum(["ACTIVE", "DISABLED", "DEPRECATED"]);
export type SkillStatus = z.infer<typeof SkillStatusSchema>;

export const MemoryKindSchema = z.enum(["GLOBAL_MEMORY", "USER_PROFILE"]);
export type MemoryKind = z.infer<typeof MemoryKindSchema>;

export const ProposalKindSchema = z.enum([
  "CREATE_SKILL",
  "PATCH_SKILL",
  "DEPRECATE_SKILL",
  "UPSERT_MEMORY",
  "PRUNE_MEMORY",
]);
export type ProposalKind = z.infer<typeof ProposalKindSchema>;

export const ProposalStatusSchema = z.enum([
  "PENDING_REVIEW",
  "AUTO_APPLIED",
  "APPROVED",
  "REJECTED",
  "BLOCKED_SECURITY",
  "ROLLED_BACK",
]);
export type ProposalStatus = z.infer<typeof ProposalStatusSchema>;

export const ProposalImpactSchema = z.enum(["LOW", "HIGH"]);
export type ProposalImpact = z.infer<typeof ProposalImpactSchema>;

export const LearningTriggerSourceSchema = z.enum([
  "FEEDBACK",
  "PERIODIC_REVIEW",
  "MANUAL_TEACH",
]);
export type LearningTriggerSource = z.infer<typeof LearningTriggerSourceSchema>;

export const SecurityRiskGradeSchema = z.enum(["LOW", "MEDIUM", "HIGH"]);
export type SecurityRiskGrade = z.infer<typeof SecurityRiskGradeSchema>;

export const TeachTargetKindSchema = z.enum([
  "AUTO",
  "SKILL",
  "GLOBAL_MEMORY",
  "USER_PROFILE",
]);
export type TeachTargetKind = z.infer<typeof TeachTargetKindSchema>;

export const RevisionTargetKindSchema = z.enum(["SKILL", "MEMORY"]);
export type RevisionTargetKind = z.infer<typeof RevisionTargetKindSchema>;

export const LearningSettingsSchema = z.object({
  enabled: z.boolean(),
  approvalMode: LearningApprovalModeSchema,
  nudgeIntervalScans: z.number().int().min(1).max(100),
  maxDistillCallsPerHour: z.number().int().min(1).max(200),
  injectEpisodicPrecedent: z.boolean(),
});
export type LearningSettings = z.infer<typeof LearningSettingsSchema>;

export const UpdateLearningSettingsRequestSchema = z.object({
  enabled: z.boolean().optional(),
  approvalMode: LearningApprovalModeSchema.optional(),
  nudgeIntervalScans: z.number().int().min(1).max(100).optional(),
  maxDistillCallsPerHour: z.number().int().min(1).max(200).optional(),
  injectEpisodicPrecedent: z.boolean().optional(),
});
export type UpdateLearningSettingsRequest = z.infer<
  typeof UpdateLearningSettingsRequestSchema
>;

export const LearningOverviewResponseSchema = z.object({
  storageMode: LearningStorageModeSchema,
  learningDir: z.string(),
  settings: LearningSettingsSchema,
  activeSkills: z.number().int().nonnegative(),
  totalSkills: z.number().int().nonnegative(),
  pendingProposals: z.number().int().nonnegative(),
  blockedProposals: z.number().int().nonnegative(),
  totalEpisodes: z.number().int().nonnegative(),
  totalSkillHits: z.number().int().nonnegative(),
  globalMemoryChars: z.number().int().nonnegative(),
  globalMemoryLimit: z.number().int().positive(),
  userProfileChars: z.number().int().nonnegative(),
  userProfileLimit: z.number().int().positive(),
  lastReviewAt: z.iso.datetime().optional(),
  distillCallsLastHour: z.number().int().nonnegative(),
});
export type LearningOverviewResponse = z.infer<
  typeof LearningOverviewResponseSchema
>;

export const LearningSkillSummarySchema = z.object({
  skillId: z.string().min(2).max(63),
  name: z.string().min(1),
  description: z.string().min(1),
  targetAgents: z.array(AgentKindSchema).default([]),
  channels: z.array(ScanChannelSchema).default([]),
  triggerKeywords: z.array(z.string()).default([]),
  triggerSignals: z.array(z.string()).default([]),
  domainPatterns: z.array(z.string()).default([]),
  scope: SkillScopeSchema,
  origin: SkillOriginSchema,
  status: SkillStatusSchema,
  version: z.number().int().min(1),
  confidence: z.number().min(0).max(1),
  hitCount: z.number().int().nonnegative(),
  lastHitAt: z.iso.datetime().optional(),
  updatedAt: z.iso.datetime(),
});
export type LearningSkillSummary = z.infer<typeof LearningSkillSummarySchema>;

export const LearningRevisionViewSchema = z.object({
  revisionId: z.uuid(),
  targetKind: RevisionTargetKindSchema,
  targetKey: z.string().min(1),
  version: z.number().int().min(1),
  proposalId: z.uuid().optional(),
  summaryVi: z.string(),
  createdAt: z.iso.datetime(),
});
export type LearningRevisionView = z.infer<typeof LearningRevisionViewSchema>;

export const LearningSkillDetailSchema = z.object({
  summary: LearningSkillSummarySchema,
  bodyMd: z.string(),
  revisions: z.array(LearningRevisionViewSchema).default([]),
});
export type LearningSkillDetail = z.infer<typeof LearningSkillDetailSchema>;

export const UpdateSkillRequestSchema = z.object({
  name: z.string().trim().min(1).max(120).optional(),
  description: z.string().trim().min(1).max(300).optional(),
  status: SkillStatusSchema.optional(),
  targetAgents: z.array(AgentKindSchema).optional(),
  channels: z.array(ScanChannelSchema).optional(),
  triggerKeywords: z.array(z.string()).max(24).optional(),
  triggerSignals: z.array(z.string()).max(24).optional(),
  domainPatterns: z.array(z.string()).max(24).optional(),
  bodyMd: z.string().trim().min(1).max(MAX_SKILL_BODY_CHARS).optional(),
});
export type UpdateSkillRequest = z.infer<typeof UpdateSkillRequestSchema>;

export const DeleteSkillResponseSchema = z.object({
  deleted: z.boolean(),
  skillId: z.string().min(1),
});
export type DeleteSkillResponse = z.infer<typeof DeleteSkillResponseSchema>;

export const LearningMemoryViewSchema = z.object({
  kind: MemoryKindSchema,
  contentMd: z.string(),
  charCount: z.number().int().nonnegative(),
  charLimit: z.number().int().positive(),
  version: z.number().int().min(1),
  updatedAt: z.iso.datetime(),
  revisions: z.array(LearningRevisionViewSchema).default([]),
});
export type LearningMemoryView = z.infer<typeof LearningMemoryViewSchema>;

export const LearningMemoriesResponseSchema = z.object({
  globalMemory: LearningMemoryViewSchema,
  userProfile: LearningMemoryViewSchema,
});
export type LearningMemoriesResponse = z.infer<
  typeof LearningMemoriesResponseSchema
>;

export const UpdateMemoryRequestSchema = z.object({
  contentMd: z.string().max(MAX_GLOBAL_MEMORY_CHARS),
});
export type UpdateMemoryRequest = z.infer<typeof UpdateMemoryRequestSchema>;

export const SecurityScanFindingSchema = z.object({
  code: z.string().min(1),
  severity: SecurityRiskGradeSchema,
  messageVi: z.string(),
});
export type SecurityScanFinding = z.infer<typeof SecurityScanFindingSchema>;

export const SecurityScanReportSchema = z.object({
  passed: z.boolean(),
  riskGrade: SecurityRiskGradeSchema,
  findings: z.array(SecurityScanFindingSchema).default([]),
});
export type SecurityScanReport = z.infer<typeof SecurityScanReportSchema>;

export const LearningProposalViewSchema = z.object({
  proposalId: z.uuid(),
  triggerSource: LearningTriggerSourceSchema,
  kind: ProposalKindSchema,
  status: ProposalStatusSchema,
  impactLevel: ProposalImpactSchema,
  scope: SkillScopeSchema,
  targetKey: z.string().min(1),
  titleVi: z.string(),
  rationaleVi: z.string(),
  diffPreview: z.string(),
  securityReport: SecurityScanReportSchema,
  sourceScanId: z.uuid().optional(),
  sourceFeedbackId: z.uuid().optional(),
  appliedRevisionId: z.uuid().optional(),
  decisionReason: z.string().optional(),
  createdAt: z.iso.datetime(),
  decidedAt: z.iso.datetime().optional(),
});
export type LearningProposalView = z.infer<typeof LearningProposalViewSchema>;

export const ProposalDecisionRequestSchema = z.object({
  reason: z.string().max(500).optional(),
});
export type ProposalDecisionRequest = z.infer<
  typeof ProposalDecisionRequestSchema
>;

export const RollbackResponseSchema = z.object({
  revisionId: z.uuid(),
  targetKind: RevisionTargetKindSchema,
  targetKey: z.string().min(1),
  restoredVersion: z.number().int().min(1),
  messageVi: z.string(),
});
export type RollbackResponse = z.infer<typeof RollbackResponseSchema>;

export const ManualTeachRequestSchema = z.object({
  title: z.string().trim().min(1).max(140),
  lesson: z.string().trim().min(1).max(MAX_TEACH_LESSON_CHARS),
  channel: ScanChannelSchema.optional(),
  sampleText: z.string().max(4000).optional(),
  targetKind: TeachTargetKindSchema.optional(),
});
export type ManualTeachRequest = z.infer<typeof ManualTeachRequestSchema>;

export const ManualTeachResponseSchema = z.object({
  proposals: z.array(LearningProposalViewSchema),
  summaryVi: z.string(),
});
export type ManualTeachResponse = z.infer<typeof ManualTeachResponseSchema>;

export const TriggerReviewResponseSchema = z.object({
  reviewedEpisodes: z.number().int().nonnegative(),
  createdProposals: z.number().int().nonnegative(),
  proposals: z.array(LearningProposalViewSchema),
  messageVi: z.string(),
});
export type TriggerReviewResponse = z.infer<typeof TriggerReviewResponseSchema>;

export const LearningTimelineEventSchema = z.object({
  eventId: z.uuid(),
  eventType: z.string().min(1),
  titleVi: z.string(),
  detailVi: z.string(),
  targetKey: z.string().optional(),
  proposalId: z.uuid().optional(),
  revisionId: z.uuid().optional(),
  createdAt: z.iso.datetime(),
});
export type LearningTimelineEvent = z.infer<typeof LearningTimelineEventSchema>;

export const EpisodeSearchHitSchema = z.object({
  scanId: ScanIdSchema,
  channel: ScanChannelSchema,
  targetPreview: z.string(),
  riskLevel: RiskLevelSchema,
  riskScore: z.number().int().min(0).max(100),
  signals: z.array(z.string()).default([]),
  summaryVi: z.string(),
  feedbackVerdict: FeedbackVerdictSchema.optional(),
  feedbackNote: z.string().optional(),
  appliedSkillIds: z.array(z.string()).default([]),
  createdAt: z.iso.datetime(),
});
export type EpisodeSearchHit = z.infer<typeof EpisodeSearchHitSchema>;

export const EpisodeSearchResponseSchema = z.object({
  query: z.string(),
  hits: z.array(EpisodeSearchHitSchema),
});
export type EpisodeSearchResponse = z.infer<typeof EpisodeSearchResponseSchema>;

export const TrashFileResultSchema = z.object({
  moved: z.boolean(),
  fileName: z.string(),
  remainingAlerts: z.number().int().nonnegative(),
});
export type TrashFileResult = z.infer<typeof TrashFileResultSchema>;

export const ManualFileScanResultSchema = z.object({
  report: ScanReportSchema,
  previewImageDataUrl: z.string().nullable().optional(),
  filePath: z.string().nullable().optional(),
});
export type ManualFileScanResult = z.infer<typeof ManualFileScanResultSchema>;
