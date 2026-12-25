import { useEffect, useRef, useState } from 'react';
import { Check, ChevronDown, ChevronRight, RefreshCw, Sparkles, X } from 'lucide-react';
import {
  hostBridge,
  type MemoryMatchClassification,
  type ProposedImprovement,
  type SelfImprovementsState,
} from '../../host/bridge';
import {
  deriveSelfImprovementBadgeStatus,
  formatLastRunTimestamp,
  formatSelfCheckSummary,
  SELF_IMPROVEMENT_STAGES,
  type SelfImprovementBadgeKind,
} from '../state/selfImprovementProgress';

const SELF_IMPROVEMENT_STORAGE_KEY = 'winengine_self_improvement_enabled_v1';

const BADGE_CLASSES: Record<SelfImprovementBadgeKind, string> = {
  off: 'border-zinc-700 bg-zinc-800/80 text-zinc-400',
  paused: 'border-amber-600/60 bg-amber-950/60 text-amber-200',
  running: 'border-sky-500/70 bg-sky-950/70 text-sky-200',
  completed: 'border-emerald-600/60 bg-emerald-950/60 text-emerald-200',
  idle: 'border-zinc-600 bg-zinc-800 text-zinc-200',
};

const MATCH_CLASS_META: Record<
  MemoryMatchClassification,
  { label: string; badgeClass: string }
> = {
  matched_existing: {
    label: 'Matched Existing',
    badgeClass: 'border-emerald-600/60 bg-emerald-950/60 text-emerald-200',
  },
  cross_domain_transfer: {
    label: 'Cross-Domain Transfer',
    badgeClass: 'border-sky-600/60 bg-sky-950/60 text-sky-200',
  },
  unseen_gap: {
    label: 'Unseen Gap',
    badgeClass: 'border-amber-600/60 bg-amber-950/60 text-amber-200',
  },
};

function sleepMs(ms: number): Promise<void> {
  return new Promise((resolve) => window.setTimeout(resolve, ms));
}

export function SelfImprovementPanel({
  open = true,
  engineState = 'OFF',
  onFeedback,
}: {
  open?: boolean;
  engineState?: 'OFF' | 'RUNNING' | 'PAUSED';
  onFeedback: (message: string) => void;
}) {
  const [state, setState] = useState<SelfImprovementsState>(() => {
    let enabled = false;
    try {
      enabled =
        typeof window !== 'undefined' &&
        window.localStorage.getItem(SELF_IMPROVEMENT_STORAGE_KEY) === 'true';
    } catch {
      enabled = false;
    }
    return {
      schema_version: 1,
      weights_frozen: true,
      self_improvement_enabled: enabled,
      last_audit_at_ms: null,
      run_status: enabled ? 'idle' : 'paused',
      progress_percent: 0,
      stage_label: '',
      last_run_summary: null,
      target_workflow: null,
      workflow_match_summary: null,
      workflow_graph: null,
      workflow_graphs: [],
      memory_matches: [],
      thinking_trace: null,
      corrections: [],
      proposals: [],
    };
  });
  const [busy, setBusy] = useState(false);
  const [localRunning, setLocalRunning] = useState(false);
  const [localPercent, setLocalPercent] = useState<number | null>(null);
  const [localStageLabel, setLocalStageLabel] = useState<string | null>(null);
  const [thinkingOpen, setThinkingOpen] = useState(false);
  const [nowMs, setNowMs] = useState(() => Date.now());
  const auditInFlightRef = useRef(false);
  const mountedRef = useRef(true);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  useEffect(() => {
    if (!open) return;
    setNowMs(Date.now());
    let active = true;
    void hostBridge
      .getSelfImprovementsState()
      .then((next) => {
        if (active) setState(next);
      })
      .catch(() => undefined);
    const interval = window.setInterval(() => {
      setNowMs(Date.now());
    }, 30_000);
    return () => {
      active = false;
      window.clearInterval(interval);
    };
  }, [open]);

  useEffect(() => {
    const onChanged = (ev: Event) => {
      const detail = (ev as CustomEvent<{ enabled?: boolean; state?: SelfImprovementsState }>).detail;
      if (detail?.state) {
        setState(detail.state);
        setNowMs(Date.now());
      } else if (typeof detail?.enabled === 'boolean') {
        setState((prev) => ({
          ...prev,
          self_improvement_enabled: detail.enabled!,
          run_status: detail.enabled! ? (prev.last_audit_at_ms ? 'completed' : 'idle') : 'paused',
        }));
      }
    };
    const onStorage = (ev: StorageEvent) => {
      if (ev.key === SELF_IMPROVEMENT_STORAGE_KEY) {
        const enabled = ev.newValue === 'true';
        setState((prev) => ({
          ...prev,
          self_improvement_enabled: enabled,
          run_status: enabled ? (prev.last_audit_at_ms ? 'completed' : 'idle') : 'paused',
        }));
      }
    };
    window.addEventListener('winengine:self-improvement-changed', onChanged);
    window.addEventListener('storage', onStorage);
    return () => {
      window.removeEventListener('winengine:self-improvement-changed', onChanged);
      window.removeEventListener('storage', onStorage);
    };
  }, []);

  async function handleToggle() {
    if (busy || auditInFlightRef.current) return;
    const next = !state.self_improvement_enabled;
    setBusy(true);
    try {
      const saved = await hostBridge.setSelfImprovementEnabled(next);
      if (!mountedRef.current) return;
      setState(saved);
      setLocalPercent(null);
      setLocalStageLabel(null);
      if (!saved.self_improvement_enabled) {
        setThinkingOpen(false);
      }
      onFeedback(
        saved.self_improvement_enabled
          ? 'Self-Improvement turned ON. Changes still require your approval.'
          : 'Self-Improvement turned OFF. Background passes and proposals stopped.',
      );
    } catch {
      if (mountedRef.current) onFeedback('Could not update Self-Improvement setting.');
    } finally {
      if (mountedRef.current) setBusy(false);
    }
  }

  async function handleRunAudit() {
    if (!state.self_improvement_enabled || engineState === 'PAUSED' || auditInFlightRef.current || busy) {
      return;
    }
    auditInFlightRef.current = true;
    setBusy(true);
    setLocalRunning(true);

    try {
      for (let i = 0; i < 3; i++) {
        if (!mountedRef.current) return;
        const stage = SELF_IMPROVEMENT_STAGES[i];
        setLocalPercent(stage.percent);
        setLocalStageLabel(stage.label);
        await sleepMs(180);
      }

      const updated = await hostBridge.runSelfImprovementCheck();
      if (!mountedRef.current) return;

      const stage4 = SELF_IMPROVEMENT_STAGES[3];
      setLocalPercent(stage4.percent);
      setLocalStageLabel(stage4.label);
      setState({
        ...updated,
        run_status: 'completed',
        progress_percent: stage4.percent,
        stage_label: stage4.label,
      });
      setNowMs(Date.now());

      const count = updated.proposals.filter((p) => p.status === 'pending').length;
      const targetInfo = updated.target_workflow ? ` (${updated.target_workflow})` : '';
      onFeedback(
        count > 0
          ? `Self-check complete${targetInfo}: ${count} pending proposal${count === 1 ? '' : 's'} ready for review.`
          : `Self-check complete${targetInfo}: workflow match summary updated.`,
      );
    } catch {
      if (mountedRef.current) {
        setLocalPercent(null);
        setLocalStageLabel(null);
        onFeedback('Could not run self-check.');
      }
    } finally {
      auditInFlightRef.current = false;
      if (mountedRef.current) {
        setLocalRunning(false);
        setBusy(false);
      }
    }
  }

  async function handleProposalAction(proposal: ProposedImprovement, action: 'apply' | 'dismiss') {
    if (busy || auditInFlightRef.current) return;
    setBusy(true);
    try {
      const updated =
        action === 'apply'
          ? await hostBridge.applySelfImprovementProposal(proposal.id)
          : await hostBridge.dismissSelfImprovementProposal(proposal.id);
      if (!mountedRef.current) return;
      setState(updated);
      onFeedback(
        action === 'apply'
          ? `Approved proposal: ${proposal.title}`
          : `Dismissed proposal: ${proposal.title}`,
      );
    } catch {
      if (mountedRef.current) onFeedback(`Could not ${action} proposal.`);
    } finally {
      if (mountedRef.current) setBusy(false);
    }
  }

  const pendingProposals = state.proposals.filter((p) => p.status === 'pending');
  const resolvedCount = state.proposals.filter((p) => p.status !== 'pending').length;
  const isRemoteRunning = state.run_status === 'running';
  const isRunning = localRunning || isRemoteRunning;

  const badge = deriveSelfImprovementBadgeStatus({
    enabled: state.self_improvement_enabled,
    engineState,
    isRunning,
    runStatus: state.run_status,
    lastAuditAtMs: state.last_audit_at_ms,
  });

  const lastRunText =
    badge.kind === 'completed' ? formatLastRunTimestamp(state.last_audit_at_ms, nowMs) : null;

  const progressPercent = !state.self_improvement_enabled
    ? 0
    : localRunning && localPercent !== null
      ? localPercent
      : isRemoteRunning && typeof state.progress_percent === 'number'
        ? state.progress_percent
        : badge.kind === 'completed'
          ? 100
          : 0;

  const activeStageLabel = !state.self_improvement_enabled
    ? 'Self-improvement is off.'
    : badge.kind === 'paused'
      ? 'Engine paused — resume to run self-checks.'
      : localRunning && localStageLabel
        ? localStageLabel
        : isRemoteRunning && state.stage_label
          ? state.stage_label
          : badge.kind === 'completed'
            ? (state.stage_label || SELF_IMPROVEMENT_STAGES[3].label)
            : 'Ready to evaluate the latest learned workflow and workspace code.';

  const summaryLine =
    state.last_run_summary ||
    (state.last_audit_at_ms !== null || resolvedCount > 0
      ? formatSelfCheckSummary({ newProposals: 0, reviewedCount: resolvedCount })
      : null);

  const matchSummary = state.workflow_match_summary ?? null;
  const targetWorkflowText =
    state.target_workflow || matchSummary?.target_workflow || null;
  const memoryMatches = state.memory_matches ?? [];
  const thinkingTrace = state.thinking_trace ?? null;
  const workflowGraph = state.workflow_graph ?? null;
  const hasThinkingContent =
    state.self_improvement_enabled &&
    (Boolean(thinkingTrace?.steps?.length) ||
      Boolean(workflowGraph) ||
      memoryMatches.length > 0);

  return (
    <section
      aria-labelledby="self-improve-heading"
      className="rounded-lg border border-zinc-800 bg-[#1f2024] p-4 space-y-3"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2 min-w-0">
          <Sparkles className="h-4 w-4 shrink-0 text-zinc-300" aria-hidden="true" />
          <h2 id="self-improve-heading" className="text-xs font-semibold uppercase tracking-wider text-zinc-200">
            Self-Improvement
          </h2>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <span
            role="status"
            aria-label={`Self-improvement status: ${badge.label}`}
            className={`inline-flex items-center gap-1.5 rounded border px-2 py-0.5 text-[11px] font-medium whitespace-nowrap ${BADGE_CLASSES[badge.kind]}`}
          >
            <span
              className={`h-1.5 w-1.5 rounded-full ${
                badge.kind === 'running'
                  ? 'animate-pulse bg-sky-400'
                  : badge.kind === 'completed'
                    ? 'bg-emerald-400'
                    : badge.kind === 'paused'
                      ? 'bg-amber-400'
                      : badge.kind === 'idle'
                        ? 'bg-zinc-300'
                        : 'bg-zinc-500'
              }`}
              aria-hidden="true"
            />
            <span>{badge.label}</span>
            {lastRunText && (
              <span className="text-[10px] text-emerald-300/90 tabular-nums">· {lastRunText}</span>
            )}
          </span>
          <button
            type="button"
            role="switch"
            aria-checked={state.self_improvement_enabled}
            disabled={busy || isRunning}
            onClick={() => void handleToggle()}
            className={`rounded border px-2.5 py-1 text-[11px] font-medium transition-colors whitespace-nowrap disabled:opacity-50 ${
              state.self_improvement_enabled
                ? 'border-emerald-600/60 bg-emerald-950/60 text-emerald-200 hover:bg-emerald-900/60'
                : 'border-zinc-700 bg-zinc-800 text-zinc-300 hover:bg-zinc-700'
            }`}
          >
            {state.self_improvement_enabled ? 'Self-Improve: ON' : 'Self-Improve: OFF'}
          </button>
        </div>
      </div>

      <p className="text-[11px] leading-relaxed text-zinc-400">
        {state.self_improvement_enabled
          ? 'Extracts workflow graphs, compares against your latest indexed repos and local cache, and reasons before proposing changes. Base weights stay frozen and all edits require Apply.'
          : 'Off by default. All background and post-task self-improvement passes are stopped, and no proposals or auto-edits are generated.'}
      </p>

      <div className="grid grid-cols-1 gap-1.5 rounded border border-zinc-800/80 bg-[#18181b] p-2.5 text-[11px] text-zinc-300 sm:grid-cols-2">
        <span>1. Understand Workflow (entrypoints &amp; edges)</span>
        <span>2. Check Internal Memory (ROM cache check)</span>
        <span>3. Reason About Self-Transfer (safe gains)</span>
        <span>4. Synthesize Gated Action (Apply / Dismiss)</span>
      </div>

      <div className="space-y-1.5 rounded border border-zinc-800/80 bg-[#18181b] p-2.5">
        <div className="flex items-center justify-between gap-2 text-[11px]">
          <span className={isRunning ? 'text-sky-200 font-medium' : 'text-zinc-300'}>
            {activeStageLabel}
          </span>
          <span className="shrink-0 font-mono text-[10px] text-zinc-400 tabular-nums">
            {progressPercent}%
          </span>
        </div>
        <div
          role="progressbar"
          aria-label="Self-improvement audit progress"
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={progressPercent}
          className="h-1.5 w-full overflow-hidden rounded-full bg-zinc-800"
        >
          <div
            className={`h-full rounded-full transition-all duration-200 ${
              isRunning
                ? 'animate-pulse bg-sky-500'
                : badge.kind === 'completed'
                  ? 'bg-emerald-500'
                  : badge.kind === 'paused'
                    ? 'bg-amber-500/70'
                    : 'bg-zinc-600'
            }`}
            style={{ width: `${progressPercent}%` }}
          />
        </div>
        {state.self_improvement_enabled && (
          <p className="text-[11px] text-zinc-300">
            <span className="text-zinc-400">Target workflow: </span>
            <span className="font-medium text-zinc-100">
              {targetWorkflowText || 'Run Self-Check to check latest learned repo or workspace'}
            </span>
          </p>
        )}
        {summaryLine && state.self_improvement_enabled && (
          <p className="text-[11px] text-zinc-400">{summaryLine}</p>
        )}
      </div>

      {state.self_improvement_enabled && matchSummary && (
        <div className="rounded border border-zinc-800 bg-[#18181b] p-3 space-y-2">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="text-[11px] font-semibold text-zinc-200">
              Workflow Match Summary
            </span>
            <span
              className={`rounded border px-1.5 py-0.5 text-[10px] font-medium ${MATCH_CLASS_META[matchSummary.classification].badgeClass}`}
            >
              {MATCH_CLASS_META[matchSummary.classification].label}
            </span>
          </div>
          {matchSummary.observed_modules.length > 0 && (
            <p className="text-[11px] text-zinc-400">
              <span className="text-zinc-300">Key modules observed: </span>
              <span className="font-mono text-[10px] text-zinc-300">
                {matchSummary.observed_modules.join(', ')}
              </span>
            </p>
          )}
          {matchSummary.observed_steps.length > 0 && (
            <p className="text-[11px] text-zinc-400">
              <span className="text-zinc-300">Observed steps: </span>
              <span>{matchSummary.observed_steps.join(' -> ')}</span>
            </p>
          )}
          <p className="text-[11px] leading-relaxed text-zinc-300">
            {matchSummary.reason}
          </p>
        </div>
      )}

      <div className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-zinc-400">
        <span>
          Corrections recorded: {state.corrections.length} · Pending proposals: {pendingProposals.length}
          {resolvedCount > 0 ? ` · Reviewed: ${resolvedCount}` : ''}
        </span>
        <button
          type="button"
          disabled={!state.self_improvement_enabled || engineState === 'PAUSED' || isRunning || busy}
          onClick={() => void handleRunAudit()}
          className="inline-flex items-center gap-1.5 rounded border border-zinc-700 bg-zinc-800 px-2.5 py-1 text-[11px] font-medium text-zinc-200 hover:bg-zinc-700 disabled:opacity-40 whitespace-nowrap"
        >
          <RefreshCw className={`h-3 w-3 ${isRunning ? 'animate-spin' : ''}`} aria-hidden="true" />
          {isRunning ? 'Running…' : 'Run Self-Check'}
        </button>
      </div>

      {hasThinkingContent && (
        <div className="rounded border border-zinc-800 bg-[#18181b]">
          <button
            type="button"
            aria-expanded={thinkingOpen}
            onClick={() => setThinkingOpen((prev) => !prev)}
            className="flex w-full items-center justify-between gap-2 px-3 py-2 text-left text-[11px] font-medium text-zinc-200 hover:bg-zinc-800/50"
          >
            <span className="inline-flex items-center gap-1.5">
              {thinkingOpen ? (
                <ChevronDown className="h-3.5 w-3.5 text-zinc-400" aria-hidden="true" />
              ) : (
                <ChevronRight className="h-3.5 w-3.5 text-zinc-400" aria-hidden="true" />
              )}
              <span>Thinking</span>
            </span>
            <span className="text-[10px] text-zinc-400 tabular-nums">
              {thinkingTrace?.completed_steps ?? 0}/4 steps · {memoryMatches.length} memory check
              {memoryMatches.length === 1 ? '' : 's'}
            </span>
          </button>

          {thinkingOpen && (
            <div className="border-t border-zinc-800 px-3 py-2.5 space-y-3 text-[11px]">
              {workflowGraph && (
                <div className="space-y-1">
                  <p className="text-[10px] font-semibold uppercase tracking-wider text-zinc-400">
                    Workspace Workflow Graph
                  </p>
                  <p className="text-zinc-300">
                    <span className="text-zinc-400">Entrypoint: </span>
                    <span className="font-mono text-[10px] text-zinc-200">
                      {workflowGraph.entrypoint || 'workspace root'}
                    </span>
                  </p>
                  {workflowGraph.key_modules.length > 0 && (
                    <p className="text-zinc-300">
                      <span className="text-zinc-400">Key modules: </span>
                      <span className="font-mono text-[10px]">
                        {workflowGraph.key_modules.join(', ')}
                      </span>
                    </p>
                  )}
                  {workflowGraph.edges.length > 0 && (
                    <p className="text-zinc-300">
                      <span className="text-zinc-400">Edges: </span>
                      <span className="font-mono text-[10px]">
                        {workflowGraph.edges.slice(0, 4).join(' · ')}
                      </span>
                    </p>
                  )}
                  {workflowGraph.flow_steps.length > 0 && (
                    <p className="text-zinc-300">
                      <span className="text-zinc-400">Flow steps: </span>
                      <span>{workflowGraph.flow_steps.join(' -> ')}</span>
                    </p>
                  )}
                </div>
              )}

              {memoryMatches.length > 0 && (
                <div className="space-y-1.5">
                  <p className="text-[10px] font-semibold uppercase tracking-wider text-zinc-400">
                    Internal Memory Check
                  </p>
                  <ul className="space-y-1.5">
                    {memoryMatches.map((m) => {
                      const meta = MATCH_CLASS_META[m.classification];
                      return (
                        <li
                          key={`${m.source_store}:${m.entry_id}`}
                          className="rounded border border-zinc-800 bg-[#1f2024] p-2 space-y-1"
                        >
                          <div className="flex flex-wrap items-center justify-between gap-1.5">
                            <span className="font-medium text-zinc-100">{m.title}</span>
                            <span
                              className={`rounded border px-1.5 py-0.5 text-[10px] ${meta.badgeClass}`}
                            >
                              {meta.label}
                              {m.overlap_score > 0 ? ` (${m.overlap_score}%)` : ''}
                            </span>
                          </div>
                          <p className="text-[11px] leading-relaxed text-zinc-400">
                            {m.comparison_note}
                          </p>
                        </li>
                      );
                    })}
                  </ul>
                </div>
              )}

              {thinkingTrace && thinkingTrace.steps.length > 0 && (
                <div className="space-y-1.5">
                  <p className="text-[10px] font-semibold uppercase tracking-wider text-zinc-400">
                    4-Step Thinking Trace
                  </p>
                  <ol className="space-y-1.5">
                    {thinkingTrace.steps.map((step) => (
                      <li
                        key={step.key}
                        className="rounded border border-zinc-800 bg-[#1f2024] p-2 space-y-1"
                      >
                        <p className="font-medium text-zinc-100">
                          {step.step}. {step.title}
                        </p>
                        <p className="text-[11px] leading-relaxed text-zinc-300">
                          {step.summary}
                        </p>
                        {step.highlights.length > 0 && (
                          <ul className="list-disc pl-4 space-y-0.5 text-[10px] text-zinc-400">
                            {step.highlights.slice(0, 3).map((hl, idx) => (
                              <li key={idx}>{hl}</li>
                            ))}
                          </ul>
                        )}
                      </li>
                    ))}
                  </ol>
                </div>
              )}
            </div>
          )}
        </div>
      )}

      {pendingProposals.length > 0 && (
        <div className="space-y-2 pt-1">
          <h3 className="text-[11px] font-semibold text-zinc-300">Proposed Improvements</h3>
          <ul className="space-y-2">
            {pendingProposals.map((prop) => {
              const clsMeta = prop.memory_classification
                ? MATCH_CLASS_META[prop.memory_classification]
                : null;
              return (
                <li
                  key={prop.id}
                  className="rounded border border-zinc-700/80 bg-[#18181b] p-3 space-y-1.5"
                >
                  <div className="flex items-start justify-between gap-2">
                    <div className="min-w-0">
                      <p className="text-xs font-medium text-zinc-100 break-words">{prop.title}</p>
                      <p className="text-[10px] font-mono text-zinc-400 truncate">
                        {prop.target_path}
                        {prop.line ? `:${prop.line}` : ''}
                      </p>
                    </div>
                    <div className="flex shrink-0 flex-wrap items-center gap-1">
                      {clsMeta && (
                        <span
                          className={`rounded border px-1.5 py-0.5 text-[10px] ${clsMeta.badgeClass}`}
                        >
                          {clsMeta.label}
                        </span>
                      )}
                      <span className="rounded border border-zinc-700 bg-zinc-800 px-1.5 py-0.5 text-[10px] text-zinc-300">
                        {prop.source === 'correction_loop' ? 'Correction' : 'Audit'}
                      </span>
                    </div>
                  </div>
                  <p className="text-[11px] leading-relaxed text-zinc-400">{prop.rationale}</p>
                  {prop.draft_diff && (
                    <pre className="overflow-x-auto rounded border border-zinc-800 bg-[#111215] p-2 font-mono text-[10px] leading-relaxed text-zinc-300 whitespace-pre-wrap break-words">
                      {prop.draft_diff}
                    </pre>
                  )}
                  <div className="flex items-center gap-2 pt-1">
                    <button
                      type="button"
                      disabled={busy || isRunning}
                      onClick={() => void handleProposalAction(prop, 'apply')}
                      className="inline-flex items-center gap-1 rounded border border-emerald-600/60 bg-emerald-950/60 px-2.5 py-1 text-[11px] font-medium text-emerald-200 hover:bg-emerald-900/60 disabled:opacity-40"
                    >
                      <Check className="h-3 w-3" aria-hidden="true" />
                      Apply
                    </button>
                    <button
                      type="button"
                      disabled={busy || isRunning}
                      onClick={() => void handleProposalAction(prop, 'dismiss')}
                      className="inline-flex items-center gap-1 rounded border border-zinc-700 bg-zinc-800 px-2.5 py-1 text-[11px] font-medium text-zinc-300 hover:bg-zinc-700 disabled:opacity-40"
                    >
                      <X className="h-3 w-3" aria-hidden="true" />
                      Dismiss
                    </button>
                  </div>
                </li>
              );
            })}
          </ul>
        </div>
      )}
    </section>
  );
}
