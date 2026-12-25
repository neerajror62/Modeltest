export type SelfImprovementRunStatus = 'idle' | 'running' | 'paused' | 'completed';

export type SelfImprovementBadgeKind = 'off' | 'paused' | 'running' | 'completed' | 'idle';

export interface SelfImprovementStage {
  stage: 1 | 2 | 3 | 4;
  percent: 25 | 50 | 75 | 100;
  label: string;
}

export const SELF_IMPROVEMENT_STAGES: readonly SelfImprovementStage[] = [
  { stage: 1, percent: 25, label: 'Understand Workflow: mapping entrypoints, modules & flow steps...' },
  { stage: 2, percent: 50, label: 'Check Internal Memory: matching ROM workflows & patterns...' },
  { stage: 3, percent: 75, label: 'Reason About Self-Transfer: evaluating routing, indexing & safety...' },
  { stage: 4, percent: 100, label: 'Synthesize Gated Action: proposals ready (gated behind Apply / Dismiss)' },
] as const;

export function stageForPercent(percent: number): SelfImprovementStage {
  if (percent >= 100) return SELF_IMPROVEMENT_STAGES[3];
  if (percent >= 75) return SELF_IMPROVEMENT_STAGES[2];
  if (percent >= 50) return SELF_IMPROVEMENT_STAGES[1];
  return SELF_IMPROVEMENT_STAGES[0];
}

export interface BadgeStatusResult {
  kind: SelfImprovementBadgeKind;
  label: string;
}

export function deriveSelfImprovementBadgeStatus(params: {
  enabled: boolean;
  engineState?: 'OFF' | 'RUNNING' | 'PAUSED';
  isRunning?: boolean;
  runStatus?: SelfImprovementRunStatus;
  lastAuditAtMs?: number | null;
}): BadgeStatusResult {
  const { enabled, engineState, isRunning = false, runStatus, lastAuditAtMs = null } = params;

  if (!enabled) {
    return { kind: 'off', label: 'Off' };
  }
  if (engineState === 'PAUSED' || runStatus === 'paused') {
    return { kind: 'paused', label: 'Paused' };
  }
  if (isRunning || runStatus === 'running') {
    return { kind: 'running', label: 'Running' };
  }
  if (runStatus === 'completed' || lastAuditAtMs !== null) {
    return { kind: 'completed', label: 'Completed' };
  }
  return { kind: 'idle', label: 'Idle (Ready)' };
}

export function formatLastRunTimestamp(
  lastAuditAtMs: number | null | undefined,
  nowMs: number = Date.now(),
): string | null {
  if (typeof lastAuditAtMs !== 'number' || !Number.isFinite(lastAuditAtMs) || lastAuditAtMs <= 0) {
    return null;
  }
  const diffMs = Math.max(0, nowMs - lastAuditAtMs);
  if (diffMs < 60_000) {
    return 'Last run: just now';
  }
  const mins = Math.floor(diffMs / 60_000);
  if (mins < 60) {
    return `Last run: ${mins}m ago`;
  }
  const hours = Math.floor(mins / 60);
  if (hours < 24) {
    return `Last run: ${hours}h ago`;
  }
  const days = Math.floor(hours / 24);
  return `Last run: ${days}d ago`;
}

export function formatSelfCheckSummary(params: {
  newProposals: number;
  reviewedCount: number;
}): string {
  const added = Math.max(0, Math.round(params.newProposals));
  const reviewed = Math.max(0, Math.round(params.reviewedCount));
  const base = `${added} new proposal${added === 1 ? '' : 's'}`;
  return reviewed > 0 ? `${base} · Reviewed: ${reviewed}` : base;
}
