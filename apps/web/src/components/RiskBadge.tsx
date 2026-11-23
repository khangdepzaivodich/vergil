import { AlertTriangle, CheckCircle2, OctagonAlert, ShieldAlert } from "lucide-react";
import type { RiskLevel } from "@vergil/contracts";

const RISK_META: Record<
  RiskLevel,
  { label: string; className: string; Icon: typeof CheckCircle2 }
> = {
  LOW: {
    label: "Thấp",
    className: "border-emerald-200 bg-emerald-50 text-emerald-800",
    Icon: CheckCircle2,
  },
  MEDIUM: {
    label: "Trung bình",
    className: "border-amber-200 bg-amber-50 text-amber-800",
    Icon: AlertTriangle,
  },
  HIGH: {
    label: "Cao",
    className: "border-orange-200 bg-orange-50 text-orange-800",
    Icon: ShieldAlert,
  },
  CRITICAL: {
    label: "Nguy hiểm",
    className: "border-rose-200 bg-rose-50 text-rose-800",
    Icon: OctagonAlert,
  },
};

interface Props {
  level: RiskLevel;
  score?: number;
}

export function RiskBadge({ level, score }: Props) {
  const { label, className, Icon } = RISK_META[level];
  return (
    <span
      className={`inline-flex items-center gap-1.5 rounded-md border px-2 py-0.5 text-xs font-medium tabular-nums ${className}`}
    >
      <Icon className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
      <span>{label}</span>
      {score !== undefined && <span className="opacity-75">· {score}/100</span>}
    </span>
  );
}
