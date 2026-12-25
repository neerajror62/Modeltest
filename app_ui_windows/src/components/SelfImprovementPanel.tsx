import { useEffect, useState } from 'react';
import { Check, RefreshCw, Sparkles, X } from 'lucide-react';
import {
  hostBridge,
  type ProposedImprovement,
  type SelfImprovementsState,
} from '../../host/bridge';

const SELF_IMPROVEMENT_STORAGE_KEY = 'winengine_self_improvement_enabled_v1';

export function SelfImprovementPanel({
  open = true,
  onFeedback,
}: {
  open?: boolean;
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
      corrections: [],
      proposals: [],
    };
  });
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (!open) return;
    let active = true;
    void hostBridge
      .getSelfImprovementsState()
      .then((next) => {
        if (active) setState(next);
      })
      .catch(() => undefined);
    return () => {
      active = false;
    };
  }, [open]);

  useEffect(() => {
    const onChanged = (ev: Event) => {
      const detail = (ev as CustomEvent<{ enabled?: boolean; state?: SelfImprovementsState }>).detail;
      if (detail?.state) {
        setState(detail.state);
      } else if (typeof detail?.enabled === 'boolean') {
        setState((prev) => ({ ...prev, self_improvement_enabled: detail.enabled! }));
      }
    };
    const onStorage = (ev: StorageEvent) => {
      if (ev.key === SELF_IMPROVEMENT_STORAGE_KEY) {
        setState((prev) => ({ ...prev, self_improvement_enabled: ev.newValue === 'true' }));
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
    const next = !state.self_improvement_enabled;
    setBusy(true);
    try {
      const saved = await hostBridge.setSelfImprovementEnabled(next);
      setState(saved);
      onFeedback(
        saved.self_improvement_enabled
          ? 'Self-Improvement turned ON. Changes still require your approval.'
          : 'Self-Improvement turned OFF. Background passes and proposals stopped.',
      );
    } catch {
      onFeedback('Could not update Self-Improvement setting.');
    } finally {
      setBusy(false);
    }
  }

  async function handleRunAudit() {
    if (!state.self_improvement_enabled) return;
    setBusy(true);
    try {
      const updated = await hostBridge.runSelfImprovementCheck();
      setState(updated);
      const count = updated.proposals.filter((p) => p.status === 'pending').length;
      onFeedback(
        count > 0
          ? `Self-check complete: ${count} pending proposal${count === 1 ? '' : 's'} ready for review.`
          : 'Self-check complete: no pending proposals.',
      );
    } catch {
      onFeedback('Could not run self-check.');
    } finally {
      setBusy(false);
    }
  }

  async function handleProposalAction(proposal: ProposedImprovement, action: 'apply' | 'dismiss') {
    setBusy(true);
    try {
      const updated =
        action === 'apply'
          ? await hostBridge.applySelfImprovementProposal(proposal.id)
          : await hostBridge.dismissSelfImprovementProposal(proposal.id);
      setState(updated);
      onFeedback(
        action === 'apply'
          ? `Approved proposal: ${proposal.title}`
          : `Dismissed proposal: ${proposal.title}`,
      );
    } catch {
      onFeedback(`Could not ${action} proposal.`);
    } finally {
      setBusy(false);
    }
  }

  const pendingProposals = state.proposals.filter((p) => p.status === 'pending');
  const resolvedCount = state.proposals.filter((p) => p.status !== 'pending').length;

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
        <button
          type="button"
          role="switch"
          aria-checked={state.self_improvement_enabled}
          disabled={busy}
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

      <p className="text-[11px] leading-relaxed text-zinc-400">
        {state.self_improvement_enabled
          ? 'Runs bounded audits on eligible code files and captures your chat corrections as ranked proposals. Base weights stay frozen and nothing is overwritten without your Apply approval.'
          : 'Off by default. All background and post-task self-improvement passes are stopped, and no proposals or auto-edits are generated.'}
      </p>

      <div className="grid grid-cols-1 gap-1.5 rounded border border-zinc-800/80 bg-[#18181b] p-2.5 text-[11px] text-zinc-300 sm:grid-cols-2">
        <span>1. Audit eligible .rs / .ts / .tsx files</span>
        <span>2. Capture corrections when corrected</span>
        <span>3. Rank proposed rule refinements</span>
        <span>4. Gate changes behind Apply / Dismiss</span>
      </div>

      <div className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-zinc-400">
        <span>
          Corrections recorded: {state.corrections.length} · Pending proposals: {pendingProposals.length}
          {resolvedCount > 0 ? ` · Reviewed: ${resolvedCount}` : ''}
        </span>
        <button
          type="button"
          disabled={!state.self_improvement_enabled || busy}
          onClick={() => void handleRunAudit()}
          className="inline-flex items-center gap-1.5 rounded border border-zinc-700 bg-zinc-800 px-2.5 py-1 text-[11px] font-medium text-zinc-200 hover:bg-zinc-700 disabled:opacity-40 whitespace-nowrap"
        >
          <RefreshCw className={`h-3 w-3 ${busy ? 'animate-spin' : ''}`} aria-hidden="true" />
          Run Self-Check
        </button>
      </div>

      {pendingProposals.length > 0 && (
        <div className="space-y-2 pt-1">
          <h3 className="text-[11px] font-semibold text-zinc-300">Proposed Improvements</h3>
          <ul className="space-y-2">
            {pendingProposals.map((prop) => (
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
                  <span className="shrink-0 rounded border border-zinc-700 bg-zinc-800 px-1.5 py-0.5 text-[10px] text-zinc-300">
                    {prop.source === 'correction_loop' ? 'Correction' : 'Audit'}
                  </span>
                </div>
                <p className="text-[11px] leading-relaxed text-zinc-400">{prop.rationale}</p>
                <div className="flex items-center gap-2 pt-1">
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => void handleProposalAction(prop, 'apply')}
                    className="inline-flex items-center gap-1 rounded border border-emerald-600/60 bg-emerald-950/60 px-2.5 py-1 text-[11px] font-medium text-emerald-200 hover:bg-emerald-900/60 disabled:opacity-40"
                  >
                    <Check className="h-3 w-3" aria-hidden="true" />
                    Apply
                  </button>
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => void handleProposalAction(prop, 'dismiss')}
                    className="inline-flex items-center gap-1 rounded border border-zinc-700 bg-zinc-800 px-2.5 py-1 text-[11px] font-medium text-zinc-300 hover:bg-zinc-700 disabled:opacity-40"
                  >
                    <X className="h-3 w-3" aria-hidden="true" />
                    Dismiss
                  </button>
                </div>
              </li>
            ))}
          </ul>
        </div>
      )}
    </section>
  );
}
