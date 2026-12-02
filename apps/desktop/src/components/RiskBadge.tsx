import { AlertTriangle, CheckCircle2, OctagonAlert, ShieldAlert } from "lucide-react";
import type { RiskLevel } from "@vergil/contracts";

const RISK_META: Record<
  RiskLevel,
  { className: string; Icon: typeof CheckCircle2 }
> = {
  LOW: {
    className:
      "border-emerald-200 bg-emerald-50 text-emerald-800 dark:border-emerald-800/70 dark:bg-emerald-950/55 dark:text-emerald-200",
    Icon: CheckCircle2,
  },
  MEDIUM: {
    className:
      "border-amber-200 bg-amber-50 text-amber-800 dark:border-amber-800/70 dark:bg-amber-950/55 dark:text-amber-200",
    Icon: AlertTriangle,
  },
  HIGH: {
    className:
      "border-orange-200 bg-orange-50 text-orange-800 dark:border-orange-800/70 dark:bg-orange-950/55 dark:text-orange-200",
    Icon: ShieldAlert,
  },
  CRITICAL: {
    className:
      "border-rose-200 bg-rose-50 text-rose-800 dark:border-rose-800/70 dark:bg-rose-950/55 dark:text-rose-200",
    Icon: OctagonAlert,
  },
};

const RISK_LABEL: Record<RiskLevel, string> = {
  LOW: "Thấp",
  MEDIUM: "Trung bình",
  HIGH: "Cao",
  CRITICAL: "Nguy hiểm",
};

interface Props {
  level: RiskLevel;
  score?: number;
}

export function RiskBadge({ level, score }: Props) {
  const { className, Icon } = RISK_META[level];
  const label = RISK_LABEL[level];
  return (
    <span
      className={`inline-flex shrink-0 items-center gap-1.5 rounded-md border px-2 py-0.5 text-xs font-medium whitespace-nowrap tabular-nums ${className}`}
    >
      <Icon className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
      <span>{label}</span>
      {score !== undefined && <span className="opacity-75">· {score}/100</span>}
    </span>
  );
}
