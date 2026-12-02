import type { ProviderKind, ProviderSettingsResponse } from "@vergil/contracts";

export type AiConnectionState =
  | { status: "loading" }
  | { status: "connected"; providerLabel: string; detail?: string }
  | { status: "disconnected"; reason: string }
  | { status: "unreachable"; reason: string };

const CLI_LABELS: Partial<Record<ProviderKind, string>> = {
  CLI_ANTIGRAVITY: "Antigravity CLI",
  CLI_CODEX: "Codex CLI",
  CLI_CLAUDE: "Claude CLI",
};

export function isLocalAiEndpoint(baseUrl: string): boolean {
  const trimmed = baseUrl.trim();
  if (!trimmed) return false;
  try {
    const parsed = new URL(trimmed);
    const host = parsed.hostname.toLowerCase().replace(/^\[|\]$/g, "");
    if (
      host === "localhost" ||
      host === "127.0.0.1" ||
      host === "::1" ||
      host === "0.0.0.0" ||
      host === "host.docker.internal" ||
      host.endsWith(".local")
    ) {
      return true;
    }
    if (/^10\.\d+\.\d+\.\d+$/.test(host) || /^192\.168\.\d+\.\d+$/.test(host)) {
      return true;
    }
    const m172 = /^172\.(\d+)\.\d+\.\d+$/.exec(host);
    if (m172) {
      const octet = Number.parseInt(m172[1] ?? "", 10);
      return octet >= 16 && octet <= 31;
    }
    return false;
  } catch {
    return false;
  }
}

export function evaluateAiConnection(
  settings: ProviderSettingsResponse,
): AiConnectionState {
  if (settings.defaultProvider === "OPENAI_COMPATIBLE") {
    const baseUrl = settings.openaiCompat.baseUrl.trim();
    const model = settings.openaiCompat.model.trim();
    if (!baseUrl || !model) {
      return {
        status: "disconnected",
        reason:
          "Chưa cấu hình AI provider. Hãy nhập API key hoặc kết nối CLI để bật phân tích AI.",
      };
    }
    if (!settings.openaiCompat.hasApiKey && !isLocalAiEndpoint(baseUrl)) {
      return {
        status: "disconnected",
        reason:
          "Chưa nhập API key cho nhà cung cấp AI hiện tại. Hãy thêm API key để bật phân tích sâu.",
      };
    }
    return {
      status: "connected",
      providerLabel: "API Key",
      detail: model,
    };
  }

  const label = CLI_LABELS[settings.defaultProvider] ?? settings.defaultProvider;
  const cli = settings.cliHarnesses.find(
    (item) => item.provider === settings.defaultProvider,
  );
  if (cli?.authStatus === "AUTHENTICATED") {
    if (cli.selectedModel) {
      return {
        status: "connected",
        providerLabel: label,
        detail: cli.selectedModel,
      };
    }
    return {
      status: "connected",
      providerLabel: label,
    };
  }

  return {
    status: "disconnected",
    reason: `${label} chưa sẵn sàng hoặc chưa đăng nhập. Hãy kiểm tra trong mục Kết nối AI.`,
  };
}
