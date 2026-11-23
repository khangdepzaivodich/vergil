import type { ApiError, ApiErrorCode, FieldViolation } from "./schemas.js";

export class VergilApiError extends Error {
  public readonly status: number;
  public readonly code: ApiErrorCode | "NETWORK_ERROR" | "INVALID_RESPONSE";
  public readonly requestId: string | undefined;
  public readonly details: readonly FieldViolation[];

  constructor(params: {
    status: number;
    code: ApiErrorCode | "NETWORK_ERROR" | "INVALID_RESPONSE";
    message: string;
    requestId?: string | undefined;
    details?: readonly FieldViolation[] | undefined;
  }) {
    super(params.message);
    this.name = "VergilApiError";
    this.status = params.status;
    this.code = params.code;
    this.requestId = params.requestId;
    this.details = params.details ?? [];
  }

  public static fromEnvelope(status: number, envelope: ApiError): VergilApiError {
    return new VergilApiError({
      status,
      code: envelope.error.code,
      message: envelope.error.message,
      requestId: envelope.error.requestId,
      details: envelope.error.details,
    });
  }
}
