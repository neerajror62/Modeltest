import test from 'node:test';
import assert from 'node:assert/strict';
import {
  deriveSelfImprovementBadgeStatus,
  formatLastRunTimestamp,
  formatSelfCheckSummary,
  SELF_IMPROVEMENT_STAGES,
  stageForPercent,
} from './selfImprovementProgress';

test('SELF_IMPROVEMENT_STAGES defines 4 ordered stages from 25% to 100%', () => {
  assert.deepEqual(
    SELF_IMPROVEMENT_STAGES.map((s) => s.percent),
    [25, 50, 75, 100],
  );
  assert.equal(stageForPercent(25).label, 'Understand Workflow: mapping entrypoints, modules & flow steps...');
  assert.equal(stageForPercent(50).label, 'Check Internal Memory: matching ROM workflows & patterns...');
  assert.equal(stageForPercent(75).label, 'Reason About Self-Transfer: evaluating routing, indexing & safety...');
  assert.equal(stageForPercent(100).label, 'Synthesize Gated Action: proposals ready (gated behind Apply / Dismiss)');
});

test('deriveSelfImprovementBadgeStatus returns Off, Paused, Running, Completed, and Idle (Ready)', () => {
  assert.deepEqual(
    deriveSelfImprovementBadgeStatus({ enabled: false, engineState: 'RUNNING', isRunning: true }),
    { kind: 'off', label: 'Off' },
  );
  assert.deepEqual(
    deriveSelfImprovementBadgeStatus({ enabled: true, engineState: 'PAUSED' }),
    { kind: 'paused', label: 'Paused' },
  );
  assert.deepEqual(
    deriveSelfImprovementBadgeStatus({ enabled: true, engineState: 'RUNNING', isRunning: true }),
    { kind: 'running', label: 'Running' },
  );
  assert.deepEqual(
    deriveSelfImprovementBadgeStatus({ enabled: true, engineState: 'RUNNING', runStatus: 'completed', lastAuditAtMs: 1_000 }),
    { kind: 'completed', label: 'Completed' },
  );
  assert.deepEqual(
    deriveSelfImprovementBadgeStatus({ enabled: true, engineState: 'RUNNING', lastAuditAtMs: null }),
    { kind: 'idle', label: 'Idle (Ready)' },
  );
});

test('formatLastRunTimestamp formats relative durations cleanly', () => {
  const now = 1_700_000_000_000;
  assert.equal(formatLastRunTimestamp(null, now), null);
  assert.equal(formatLastRunTimestamp(now - 10_000, now), 'Last run: just now');
  assert.equal(formatLastRunTimestamp(now - 5 * 60_000, now), 'Last run: 5m ago');
  assert.equal(formatLastRunTimestamp(now - 3 * 3_600_000, now), 'Last run: 3h ago');
});

test('formatSelfCheckSummary formats concise one-line summary', () => {
  assert.equal(formatSelfCheckSummary({ newProposals: 0, reviewedCount: 0 }), '0 new proposals');
  assert.equal(formatSelfCheckSummary({ newProposals: 1, reviewedCount: 0 }), '1 new proposal');
  assert.equal(formatSelfCheckSummary({ newProposals: 0, reviewedCount: 1 }), '0 new proposals · Reviewed: 1');
});
