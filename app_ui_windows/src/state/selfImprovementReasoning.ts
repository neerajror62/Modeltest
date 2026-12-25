export type MemoryMatchClassification =
  | 'matched_existing'
  | 'cross_domain_transfer'
  | 'unseen_gap';

export interface CompactWorkflowGraph {
  entrypoint: string;
  key_modules: string[];
  edges: string[];
  flow_steps: string[];
}

export interface InternalMemoryMatch {
  classification: MemoryMatchClassification;
  source_store: 'web_workflows' | 'self_improvements' | 'learned_patterns';
  entry_id: string;
  title: string;
  overlap_score: number;
  matched_tokens: string[];
  comparison_note: string;
}

export type ThinkingTraceStepKey =
  | 'understand_workflow'
  | 'check_internal_memory'
  | 'reason_self_transfer'
  | 'synthesize_gated_action';

export interface ThinkingTraceStep {
  step: 1 | 2 | 3 | 4;
  key: ThinkingTraceStepKey;
  title: string;
  summary: string;
  highlights: string[];
}

export interface ThinkingTrace {
  completed_steps: number;
  stopped_reason: string | null;
  steps: ThinkingTraceStep[];
}

export interface WorkflowMatchSummary {
  target_workflow: string;
  classification: MemoryMatchClassification;
  observed_modules: string[];
  observed_steps: string[];
  proposal_count: number;
  reason: string;
}

export interface WorkflowCacheEntryInput {
  id: string;
  url: string;
  host: string;
  title: string;
  summary: string;
  headings: string[];
  workflowSteps: string[];
  apiTerms: string[];
  topicQuery?: string | null;
  updatedAtEpochMs?: number;
  repoWorkflow?: {
    purpose?: string;
    stackLanguages?: string[];
    workspaceModules?: string[];
    entrypoints?: string[];
    dependencyEdges?: string[];
    pipelineStages?: string[];
    executionFlow?: string[];
    publicSymbols?: string[];
    markers?: string[];
    fileTree?: string[];
    workflowGraph?: CompactWorkflowGraph | null;
  } | null;
}

export interface PriorProposalInput {
  id: string;
  kind: string;
  title: string;
  target_path: string;
  line: number | null;
  rationale: string;
  suggested_patch: string;
  draft_diff?: string | null;
  memory_classification?: MemoryMatchClassification | null;
  score: number;
  status: 'pending' | 'applied' | 'dismissed';
  source: string;
  created_at_ms: number;
}

export interface CorrectionInput {
  prompt_pattern: string;
  wrong_intent: string;
  expected_intent: string;
  count: number;
}

export interface LearnedHintInput {
  id: string;
  scope: string;
  hint: string;
  quarantined?: boolean;
}

const MAX_AUDIT_LINES = 500;
const STOP_TOKENS = new Set([
  'the',
  'and',
  'for',
  'with',
  'this',
  'that',
  'from',
  'into',
  'file',
  'files',
  'code',
  'src',
  'lib',
  'mod',
  'pub',
  'use',
  'impl',
  'const',
  'let',
  'function',
  'export',
  'import',
  'return',
  'string',
  'number',
  'boolean',
  'void',
  'null',
  'true',
  'false',
  'json',
  'txt',
]);

function pushUniqueCapped(target: string[], item: string, maxLen: number): void {
  const clean = item.trim();
  if (!clean || target.includes(clean)) return;
  if (target.length < maxLen) target.push(clean);
}

export const STACK_ARCHITECTURE_TAGS = [
  'rust',
  'tauri',
  'ipc',
  'wgpu',
  'webview',
  'desktop',
] as const;

export type StackArchitectureTag = (typeof STACK_ARCHITECTURE_TAGS)[number];

const METADATA_STEP_PREFIXES = [
  'purpose:',
  'stack:',
  'entrypoints:',
  'entry point & modules:',
  'modules:',
  'key links:',
  'symbols:',
  'markers:',
  'source:',
  'topic:',
  'dependencies:',
];

export function deduplicateWorkflowSteps(
  rawSteps: readonly string[],
  options?: { excludePurpose?: string | null; maxSteps?: number },
): string[] {
  const maxSteps = options?.maxSteps ?? 6;
  const purposeNorm = (options?.excludePurpose ?? '')
    .replace(/^purpose:\s*/i, '')
    .replace(/\s+/g, ' ')
    .trim()
    .toLowerCase();

  const out: string[] = [];
  const seen = new Set<string>();

  for (const rawItem of rawSteps) {
    let trimmed = (rawItem ?? '').replace(/\s+/g, ' ').trim();
    if (!trimmed) continue;

    const lower = trimmed.toLowerCase();
    if (METADATA_STEP_PREFIXES.some((prefix) => lower.startsWith(prefix))) {
      continue;
    }

    trimmed = trimmed
      .replace(/^(?:how\s+it\s+works|pipeline|execution\s+flow|कैसे\s+काम\s+करता\s+है\s*\(how\s+it\s+works\))\s*:\s*/i, '')
      .trim();
    if (!trimmed) continue;

    const parts = trimmed.includes('->')
      ? trimmed.split(/\s*->\s*/)
      : [trimmed];

    for (const partRaw of parts) {
      const step = partRaw.replace(/\s+/g, ' ').trim();
      if (!step) continue;
      const stepLower = step.toLowerCase();
      if (METADATA_STEP_PREFIXES.some((prefix) => stepLower.startsWith(prefix))) {
        continue;
      }
      if (purposeNorm && stepLower === purposeNorm) {
        continue;
      }
      if (seen.has(stepLower)) continue;
      if (stepLower === 'entry' || stepLower.startsWith('entry (')) {
        const existingEntryIdx = out.findIndex((existing) => {
          const el = existing.toLowerCase();
          return el === 'entry' || el.startsWith('entry (');
        });
        if (existingEntryIdx >= 0) {
          if (step.length > out[existingEntryIdx].length) {
            out[existingEntryIdx] = step;
          }
          seen.add(stepLower);
          continue;
        }
      }
      seen.add(stepLower);
      out.push(step);
      if (out.length >= maxSteps) return out;
    }
  }

  return out;
}

export function stripNegatedStackPhrases(text: string): string {
  return text.replace(
    /\b(?:without(?:\s+touching)?|no|non[- ]?|not(?:\s+using)?|instead\s+of)\s+(?:the\s+)?(?:rust|tauri|ipc|wgpu|webview|desktop)(?:\s+(?:crates?|modules?|code|apis?))?\b/gi,
    ' ',
  );
}

export function extractStackArchitectureTags(params: {
  text?: string;
  filePaths?: readonly string[];
  stackLanguages?: readonly string[];
}): StackArchitectureTag[] {
  const cleanedText = stripNegatedStackPhrases(params.text ?? '').toLowerCase();
  const pathsJoined = (params.filePaths ?? []).join('\n').replaceAll('\\', '/').toLowerCase();
  const langsJoined = (params.stackLanguages ?? []).join(' ').toLowerCase();
  const combined = `${cleanedText}\n${pathsJoined}\n${langsJoined}`;

  const matched: StackArchitectureTag[] = [];
  const hasToken = (re: RegExp) => re.test(combined);

  if (
    hasToken(/\b(?:rust|rustc|cargo|crate::)\b/) ||
    /\.rs\b|cargo\.toml|cargo\.lock/.test(pathsJoined)
  ) {
    matched.push('rust');
  }
  if (
    hasToken(/\btauri\b|__tauri__|tauri::/) ||
    /(?:^|\/)src-tauri(?:\/|$)|tauri\.conf\.json/.test(pathsJoined)
  ) {
    matched.push('tauri');
  }
  if (
    hasToken(/\bipc\b|workspace_ipc|invokedesktop|tauri::command|json-?rpc|postmessage/) ||
    /(?:^|\/)[^/]*ipc[^/]*\.(?:rs|ts|tsx)/.test(pathsJoined)
  ) {
    matched.push('ipc');
  }
  if (
    hasToken(/\bwgpu\b|\bwgsl\b|\bwebgpu\b/) ||
    /\.wgsl\b/.test(pathsJoined)
  ) {
    matched.push('wgpu');
  }
  if (
    hasToken(/\bwebview2?\b|\bwry\b|\bwkwebview\b/) ||
    /webview/.test(pathsJoined)
  ) {
    matched.push('webview');
  }
  if (
    hasToken(/\bdesktop\b|\bwinengine\b|\bworkbench\b|\btao\b|\begui\b|\biced\b|\bslint\b/) ||
    /(?:^|\/)src-tauri(?:\/|$)|tauri\.conf\.json/.test(pathsJoined)
  ) {
    matched.push('desktop');
  }

  return matched;
}

export function extractWorkspaceStackTags(
  filesMap: Record<string, string>,
  extraTags: readonly string[] = [],
): StackArchitectureTag[] {
  const filePaths = Object.keys(filesMap);
  const textParts: string[] = [];
  for (const [rel, content] of Object.entries(filesMap).slice(0, 120)) {
    textParts.push(rel);
    if (content) {
      textParts.push(content.slice(0, 4096));
    }
  }
  const detected = extractStackArchitectureTags({
    text: textParts.join('\n'),
    filePaths,
    stackLanguages: extraTags,
  });
  const allowed = new Set<string>(STACK_ARCHITECTURE_TAGS);
  const merged = new Set<StackArchitectureTag>(detected);
  for (const raw of extraTags) {
    const clean = raw.trim().toLowerCase();
    if (allowed.has(clean)) merged.add(clean as StackArchitectureTag);
  }
  return STACK_ARCHITECTURE_TAGS.filter((t) => merged.has(t));
}

export function isAuditEligiblePath(rel: string): boolean {
  const lower = rel.replaceAll('\\', '/').toLowerCase();
  for (const skip of [
    '.github/',
    'target/',
    'node_modules/',
    '.git/',
    'build/',
    'dist/',
    'res/drawable/',
    'res/layout/',
    'res/values',
  ]) {
    if (lower.startsWith(skip) || lower.includes(`/${skip}`)) return false;
  }
  if (lower.endsWith('.xml')) return false;
  return lower.endsWith('.rs') || lower.endsWith('.ts') || lower.endsWith('.tsx');
}

function hasTodoOrStubMarker(line: string): boolean {
  const trimmed = line.trim();
  if (trimmed.includes('todo!()') || trimmed.includes('unimplemented!()')) return true;
  const slashIdx = trimmed.indexOf('//');
  const blockIdx = trimmed.indexOf('/*');
  const commentPart =
    slashIdx >= 0 ? trimmed.slice(slashIdx + 2) : blockIdx >= 0 ? trimmed.slice(blockIdx + 2) : '';
  if (!commentPart) return false;
  const upper = commentPart.toUpperCase();
  return upper.includes('TODO') || upper.includes('FIXME') || upper.includes('XXX');
}

function shortStableHex(text: string): string {
  let h = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) {
    h ^= text.charCodeAt(i);
    h = Math.imul(h, 0x01000193) >>> 0;
  }
  return h.toString(16).padStart(8, '0');
}

export function extractTargetWorkflowLabel(entry: WorkflowCacheEntryInput | null | undefined): string {
  if (!entry) return 'Workspace only (no learned workflows yet)';
  const rawUrl = (entry.url ?? '').trim();
  const ghMatch = /github\.com\/([^/\s#?]+)\/([^/\s#?]+)/i.exec(rawUrl);
  if (ghMatch?.[1] && ghMatch?.[2]) {
    const repo = ghMatch[2].replace(/\.git$/i, '');
    return `${ghMatch[1]}/${repo}`;
  }
  const topic = (entry.topicQuery ?? '').trim();
  if (topic) return topic;
  const title = (entry.title ?? '').trim();
  if (title) return title.length > 80 ? `${title.slice(0, 80)}…` : title;
  return entry.host || entry.id;
}

export function selectLatestWebWorkflowEntry(
  entries: WorkflowCacheEntryInput[],
): WorkflowCacheEntryInput | null {
  if (!entries || entries.length === 0) return null;
  return [...entries].sort(
    (a, b) => (b.updatedAtEpochMs ?? 0) - (a.updatedAtEpochMs ?? 0),
  )[0] ?? null;
}

function collectObservedFromEntry(entry: WorkflowCacheEntryInput | null): {
  observedModules: string[];
  observedSteps: string[];
} {
  if (!entry) return { observedModules: [], observedSteps: [] };
  const rw = entry.repoWorkflow;
  const observedModules: string[] = [];
  for (const m of [
    ...(rw?.workflowGraph?.key_modules ?? []),
    ...(rw?.workspaceModules ?? []),
    ...(rw?.entrypoints ?? []),
    ...entry.apiTerms,
  ]) {
    pushUniqueCapped(observedModules, m, 6);
  }
  const observedSteps = deduplicateWorkflowSteps(
    [
      ...(rw?.executionFlow ?? []),
      ...(rw?.workflowGraph?.flow_steps ?? []),
      ...(rw?.pipelineStages ?? []),
      ...entry.workflowSteps,
    ],
    { excludePurpose: rw?.purpose, maxSteps: 6 },
  );
  return { observedModules, observedSteps };
}

export function tokenizeWorkflowTerms(text: string): Set<string> {
  const out = new Set<string>();
  for (const raw of text.split(/[^A-Za-z0-9_-]+/)) {
    const clean = raw.replace(/^[_-]+|[_-]+$/g, '').toLowerCase();
    if (clean.length >= 3 && !STOP_TOKENS.has(clean)) {
      out.add(clean);
    }
  }
  return out;
}

export function extractCompactWorkflowGraphs(filesMap: Record<string, string>): {
  primaryGraph: CompactWorkflowGraph | null;
  workflowGraphs: CompactWorkflowGraph[];
  signalTokens: string[];
} {
  const entrypoints: string[] = [];
  const keyModules: string[] = [];
  const edges: string[] = [];
  const signalTokens: string[] = [];
  const perEntryEdges = new Map<string, string[]>();
  const perEntryModules = new Map<string, string[]>();

  let hasInput = false;
  let hasRouter = false;
  let hasEngine = false;
  let hasCacheOrUi = false;

  const entries = Object.entries(filesMap).sort(([a], [b]) => a.localeCompare(b));
  const codeOrConfigPaths = entries.filter(([rel]) => {
    const lower = rel.toLowerCase();
    return (
      isAuditEligiblePath(rel) ||
      /\.(kt|java|py|go|cpp|c|js|jsx|json)$/i.test(lower)
    );
  });

  for (const [rawPath, content] of codeOrConfigPaths.slice(0, 120)) {
    const path = rawPath.replaceAll('\\', '/');
    const lowerPath = path.toLowerCase();
    const fileName = lowerPath.split('/').at(-1) ?? lowerPath;
    const parts = path.split('/').filter(Boolean);

    if (parts.length >= 2) {
      const modName = ['crates', 'packages', 'modules', 'app', 'core', 'src'].includes(parts[0].toLowerCase())
        ? `${parts[0]}/${parts[1]}`
        : parts[0];
      pushUniqueCapped(keyModules, modName, 10);
      pushUniqueCapped(signalTokens, modName, 36);
    } else if (parts.length === 1 && !lowerPath.endsWith('.json')) {
      const stem = fileName.replace(/\.[^.]+$/, '');
      if (stem) {
        pushUniqueCapped(keyModules, stem, 10);
        pushUniqueCapped(signalTokens, stem, 36);
      }
    }

    const isEntry =
      [
        'main.rs',
        'lib.rs',
        'app.tsx',
        'main.tsx',
        'index.ts',
        'bridge.ts',
        'main.kt',
        'mainactivity.kt',
        'project_graph.json',
      ].includes(fileName) || lowerPath.includes('bridge');
    if (isEntry) {
      pushUniqueCapped(entrypoints, path, 6);
    }

    const lowerContent = content.toLowerCase();
    if (
      lowerPath.includes('bridge') ||
      lowerPath.includes('input') ||
      lowerPath.includes('scan') ||
      lowerContent.includes('read_to_string') ||
      lowerContent.includes('prompt')
    ) {
      hasInput = true;
    }
    if (
      lowerPath.includes('router') ||
      lowerPath.includes('intent') ||
      lowerPath.includes('parser') ||
      lowerContent.includes('parse_user_intent') ||
      lowerContent.includes('classify')
    ) {
      hasRouter = true;
    }
    if (
      lowerPath.includes('engine') ||
      lowerPath.includes('core') ||
      lowerPath.includes('improvement') ||
      lowerPath.includes('trainer') ||
      lowerContent.includes('workflow') ||
      lowerContent.includes('graph')
    ) {
      hasEngine = true;
    }
    if (
      lowerPath.includes('cache') ||
      lowerPath.includes('panel') ||
      lowerPath.includes('component') ||
      lowerPath.includes('ui') ||
      lowerPath.includes('dirty_files') ||
      lowerContent.includes('localstorage') ||
      lowerContent.includes('rom_cache')
    ) {
      hasCacheOrUi = true;
    }

    const lines = content.split(/\r?\n/).slice(0, 220);
    for (const rawLine of lines) {
      const line = rawLine.trim();
      if (line.startsWith('use ') && line.includes('::')) {
        const target = line.slice(4).split(/[;{*]/, 1)[0]?.trim() ?? '';
        if (target) {
          const edge = `${path} -> ${target}`;
          pushUniqueCapped(edges, edge, 12);
          perEntryEdges.set(path, [...(perEntryEdges.get(path) ?? []), edge]);
          const seg = target.split('::')[1] ?? target.split('::')[0] ?? target;
          perEntryModules.set(path, [...(perEntryModules.get(path) ?? []), seg]);
          pushUniqueCapped(signalTokens, seg, 36);
        }
      } else if (line.startsWith('import ')) {
        const fromMatch = /from\s+['"]([^'"]+)['"]/.exec(line);
        const target = (fromMatch?.[1] ?? line.slice(7)).replace(/['";]/g, '').trim();
        if (target.length >= 2 && target.length <= 64) {
          const edge = `${path} -> ${target}`;
          pushUniqueCapped(edges, edge, 12);
          perEntryEdges.set(path, [...(perEntryEdges.get(path) ?? []), edge]);
          const seg = target.split('/').at(-1) ?? target;
          perEntryModules.set(path, [...(perEntryModules.get(path) ?? []), seg]);
          pushUniqueCapped(signalTokens, seg, 36);
        }
      } else if (line.startsWith('mod ')) {
        const target = line.slice(4).replace(/[;{\s].*$/, '').trim();
        if (target) {
          const edge = `${path} -> mod::${target}`;
          pushUniqueCapped(edges, edge, 12);
          perEntryEdges.set(path, [...(perEntryEdges.get(path) ?? []), edge]);
          perEntryModules.set(path, [...(perEntryModules.get(path) ?? []), target]);
          pushUniqueCapped(signalTokens, target, 36);
        }
      } else if (line.includes('nodes') && lowerPath.endsWith('project_graph.json')) {
        pushUniqueCapped(edges, `${path} -> workspace dependency graph`, 12);
      }

      const fnMatch =
        /^(?:export\s+(?:async\s+)?(?:function|class|interface)|pub\s+(?:async\s+)?(?:fn|struct|enum)|fn|function|class)\s+([A-Za-z_][A-Za-z0-9_]*)/.exec(
          line,
        );
      if (fnMatch?.[1]) {
        pushUniqueCapped(signalTokens, fnMatch[1], 36);
      }
    }
  }

  if (entrypoints.length === 0 && codeOrConfigPaths.length > 0) {
    entrypoints.push(codeOrConfigPaths[0][0].replaceAll('\\', '/'));
  }

  const flowSteps: string[] = [];
  if (hasInput) flowSteps.push('input/ingest');
  if (hasRouter) flowSteps.push('router/parser');
  if (hasEngine) flowSteps.push('core engine');
  if (hasCacheOrUi) flowSteps.push('cache/UI');
  if (flowSteps.length === 0) {
    flowSteps.push('input', 'router/parser', 'core engine', 'cache/UI');
  }

  const primaryGraph: CompactWorkflowGraph | null =
    entrypoints.length > 0 || keyModules.length > 0 || edges.length > 0
      ? {
          entrypoint: entrypoints[0] ?? '',
          key_modules: keyModules,
          edges,
          flow_steps: flowSteps,
        }
      : null;

  const workflowGraphs: CompactWorkflowGraph[] = [];
  for (const ep of entrypoints.slice(0, 4)) {
    const epMods = (perEntryModules.get(ep) ?? []).filter(Boolean);
    const epEdges = (perEntryEdges.get(ep) ?? []).filter(Boolean);
    workflowGraphs.push({
      entrypoint: ep,
      key_modules: (epMods.length > 0 ? epMods : keyModules).slice(0, 6),
      edges: (epEdges.length > 0 ? epEdges : edges).slice(0, 6),
      flow_steps: flowSteps,
    });
  }
  if (workflowGraphs.length === 0 && primaryGraph) {
    workflowGraphs.push(primaryGraph);
  }

  return { primaryGraph, workflowGraphs, signalTokens };
}

export function matchInternalWorkflowMemory(params: {
  primaryGraph: CompactWorkflowGraph | null;
  signalTokens: string[];
  webWorkflows: WorkflowCacheEntryInput[];
  priorProposals?: PriorProposalInput[];
  corrections?: CorrectionInput[];
  learnedHints?: LearnedHintInput[];
  workspaceStackTags?: string[];
}): InternalMemoryMatch[] {
  const {
    primaryGraph,
    signalTokens,
    webWorkflows,
    priorProposals = [],
    corrections = [],
    learnedHints = [],
    workspaceStackTags = [],
  } = params;

  const workspaceBlob = [
    ...signalTokens,
    primaryGraph?.entrypoint ?? '',
    ...(primaryGraph?.key_modules ?? []),
    ...(primaryGraph?.edges ?? []),
    ...(primaryGraph?.flow_steps ?? []),
  ].join(' ');
  const wsTerms = tokenizeWorkflowTerms(workspaceBlob);
  const wsFilePaths = [
    primaryGraph?.entrypoint ?? '',
    ...(primaryGraph?.key_modules ?? []),
  ].filter(Boolean);
  const wsStackSet = new Set<StackArchitectureTag>(
    extractStackArchitectureTags({
      text: `${workspaceBlob} ${workspaceStackTags.join(' ')}`,
      filePaths: wsFilePaths,
      stackLanguages: workspaceStackTags,
    }),
  );
  for (const raw of workspaceStackTags) {
    const clean = raw.trim().toLowerCase() as StackArchitectureTag;
    if ((STACK_ARCHITECTURE_TAGS as readonly string[]).includes(clean)) {
      wsStackSet.add(clean);
    }
  }
  const matches: InternalMemoryMatch[] = [];

  const orderedWebWorkflows = [...webWorkflows].sort(
    (a, b) => (b.updatedAtEpochMs ?? 0) - (a.updatedAtEpochMs ?? 0),
  );
  const latestEntry = orderedWebWorkflows[0] ?? null;

  for (const [idx, entry] of orderedWebWorkflows.slice(0, 24).entries()) {
    const rw = entry.repoWorkflow;
    const entryBlob = [
      entry.title,
      entry.summary,
      entry.url,
      entry.topicQuery ?? '',
      ...entry.headings,
      ...entry.workflowSteps,
      ...entry.apiTerms,
      rw?.purpose ?? '',
      ...(rw?.stackLanguages ?? []),
      ...(rw?.workspaceModules ?? []),
      ...(rw?.entrypoints ?? []),
      ...(rw?.dependencyEdges ?? []),
      ...(rw?.publicSymbols ?? []),
      ...(rw?.pipelineStages ?? []),
      ...(rw?.executionFlow ?? []),
      ...(rw?.markers ?? []),
      ...(rw?.fileTree ?? []),
    ].join(' ');
    const entryTerms = tokenizeWorkflowTerms(entryBlob);
    const shared = Array.from(wsTerms).filter((t) => entryTerms.has(t)).slice(0, 6);
    const denom = Math.max(1, Math.min(wsTerms.size || 1, entryTerms.size || 1));
    const overlapPct = Math.min(100, Math.round((shared.length * 100) / denom));

    const entryFlow = rw?.workflowGraph?.flow_steps ?? rw?.pipelineStages ?? entry.workflowSteps;
    const hasFlowOverlap =
      primaryGraph !== null &&
      entryFlow.some((step) =>
        primaryGraph.flow_steps.some((wsStep) => {
          const a = step.toLowerCase();
          const b = wsStep.toLowerCase();
          return a.includes(b) || b.includes(a);
        }),
      );

    const entryStackTags = extractStackArchitectureTags({
      text: entryBlob,
      filePaths: [
        ...(rw?.fileTree ?? []),
        ...(rw?.entrypoints ?? []),
        ...(rw?.workspaceModules ?? []),
      ],
      stackLanguages: rw?.stackLanguages ?? [],
    });
    const stackOverlap = entryStackTags.filter((tag) => wsStackSet.has(tag));

    const targetLabel = extractTargetWorkflowLabel(entry);
    if (shared.length >= 3 || overlapPct >= 35) {
      matches.push({
        classification: 'matched_existing',
        source_store: 'web_workflows',
        entry_id: entry.id,
        title: targetLabel,
        overlap_score: Math.max(40, overlapPct),
        matched_tokens: shared,
        comparison_note: `Related workflow "${targetLabel}" matches local cache/workspace modules (${shared.join(', ')}); compare boundaries and refine.`,
      });
    } else if (shared.length > 0 || hasFlowOverlap || stackOverlap.length > 0) {
      const combinedTokens = Array.from(new Set([...shared, ...stackOverlap])).slice(0, 6);
      const transferScore =
        shared.length > 0
          ? Math.max(20, overlapPct)
          : stackOverlap.length > 0
            ? Math.min(34, 18 + stackOverlap.length * 4)
            : 20;
      const comparisonNote =
        shared.length === 0 && stackOverlap.length > 0
          ? `Stack/architecture alignment with "${targetLabel}" across ${stackOverlap.join(', ')} (0 direct symbol overlap); transferable engine, IPC, or rendering safeguards apply.`
          : `Transferable workflow pattern from "${targetLabel}" (${entry.host}) shares pipeline/module stages applicable to routing, indexing, or error handling.`;
      matches.push({
        classification: 'cross_domain_transfer',
        source_store: 'web_workflows',
        entry_id: entry.id,
        title: targetLabel,
        overlap_score: transferScore,
        matched_tokens: combinedTokens,
        comparison_note: comparisonNote,
      });
    } else if (idx === 0) {
      const { observedModules, observedSteps } = collectObservedFromEntry(entry);
      matches.push({
        classification: 'unseen_gap',
        source_store: 'web_workflows',
        entry_id: entry.id,
        title: targetLabel,
        overlap_score: 0,
        matched_tokens: [],
        comparison_note: `Latest indexed workflow "${targetLabel}" has 0 symbol or ecosystem stack overlap with current workspace modules (${observedModules.slice(0, 3).join(', ') || 'external structure'}; ${observedSteps.slice(0, 3).join(' -> ') || 'unmatched stack'}).`,
      });
    }
  }

  for (const prop of priorProposals.slice(0, 12)) {
    const propTerms = tokenizeWorkflowTerms(`${prop.title} ${prop.target_path} ${prop.kind}`);
    const shared = Array.from(wsTerms).filter((t) => propTerms.has(t)).slice(0, 5);
    if (shared.length > 0) {
      const denom = Math.max(1, Math.min(wsTerms.size || 1, propTerms.size || 1));
      const pct = Math.min(100, Math.round((shared.length * 100) / denom));
      matches.push({
        classification: 'matched_existing',
        source_store: 'self_improvements',
        entry_id: prop.id,
        title: prop.title,
        overlap_score: Math.max(30, pct),
        matched_tokens: shared,
        comparison_note: `Existing self-improvement entry "${prop.title}" in self_improvements targets this area; review before emitting duplicates.`,
      });
    }
  }

  for (const corr of corrections.slice(0, 8)) {
    const corrTerms = tokenizeWorkflowTerms(
      `${corr.prompt_pattern} ${corr.wrong_intent} ${corr.expected_intent}`,
    );
    const shared = Array.from(wsTerms).filter((t) => corrTerms.has(t)).slice(0, 5);
    if (shared.length > 0) {
      matches.push({
        classification: 'matched_existing',
        source_store: 'self_improvements',
        entry_id: `corr:${shortStableHex(corr.prompt_pattern)}`,
        title: `Correction lesson: ${corr.wrong_intent} -> ${corr.expected_intent}`,
        overlap_score: 45,
        matched_tokens: shared,
        comparison_note: `Active correction guard steers "${corr.prompt_pattern}" to ${corr.expected_intent}.`,
      });
    }
  }

  for (const hint of learnedHints.filter((h) => !h.quarantined).slice(0, 8)) {
    const hintTerms = tokenizeWorkflowTerms(`${hint.scope} ${hint.hint}`);
    const shared = Array.from(wsTerms).filter((t) => hintTerms.has(t)).slice(0, 4);
    if (shared.length > 0) {
      matches.push({
        classification: 'cross_domain_transfer',
        source_store: 'learned_patterns',
        entry_id: hint.id,
        title: `Learned hint (${hint.scope})`,
        overlap_score: 25,
        matched_tokens: shared,
        comparison_note: hint.hint,
      });
    }
  }

  const latestMatch = latestEntry
    ? matches.find((m) => m.entry_id === latestEntry.id)
    : undefined;
  matches.sort((a, b) => b.overlap_score - a.overlap_score);
  const bounded = matches.slice(0, 6);
  if (latestMatch && !bounded.some((m) => m.entry_id === latestMatch.entry_id)) {
    bounded.unshift(latestMatch);
    if (bounded.length > 6) bounded.pop();
  }

  if (bounded.length === 0) {
    const focus =
      primaryGraph?.key_modules[0] ??
      primaryGraph?.entrypoint ??
      signalTokens[0] ??
      'core workspace workflow';
    bounded.push({
      classification: 'unseen_gap',
      source_store: 'web_workflows',
      entry_id: `gap:${shortStableHex(focus)}`,
      title: `Index reference workflow for ${focus}`,
      overlap_score: 0,
      matched_tokens: signalTokens.slice(0, 4),
      comparison_note: `No learned workflows in local cache for "${focus}". Flagged for indexing via Settings -> Training next.`,
    });
  }

  return bounded;
}

function buildWorkflowMatchSummary(params: {
  latestEntry: WorkflowCacheEntryInput | null;
  primaryGraph: CompactWorkflowGraph | null;
  memoryMatches: InternalMemoryMatch[];
  generatedProposals: PriorProposalInput[];
}): WorkflowMatchSummary {
  const { latestEntry, primaryGraph, memoryMatches, generatedProposals } = params;
  const targetWorkflow = extractTargetWorkflowLabel(latestEntry);
  const latestMatch = latestEntry
    ? memoryMatches.find((m) => m.entry_id === latestEntry.id)
    : undefined;
  const classification: MemoryMatchClassification =
    latestMatch?.classification ?? memoryMatches[0]?.classification ?? 'unseen_gap';

  const fromEntry = collectObservedFromEntry(latestEntry);
  const observedModules =
    fromEntry.observedModules.length > 0
      ? fromEntry.observedModules
      : (primaryGraph?.key_modules ?? []).slice(0, 6);
  const observedSteps =
    fromEntry.observedSteps.length > 0
      ? fromEntry.observedSteps
      : (primaryGraph?.flow_steps ?? []).slice(0, 5);

  const proposalCount = generatedProposals.length;
  const modText = observedModules.slice(0, 3).join(', ') || 'workspace modules';
  const stepText = observedSteps.slice(0, 3).join(' -> ') || 'workflow stages';

  let reason: string;
  if (proposalCount === 0) {
    if (!latestEntry) {
      reason = `0 gated code proposals generated: checked workspace (${modText}; ${stepText}) and found no oversized modules or TODO stubs, with no indexed learned workflows yet.`;
    } else if (classification === 'unseen_gap') {
      reason = `0 gated code patches generated: newly indexed "${targetWorkflow}" (${modText}; ${stepText}) has 0 direct symbol/stack overlap with current workspace files, so it was logged as unseen_gap without synthetic file edits.`;
    } else if (classification === 'cross_domain_transfer') {
      reason = `0 gated code patches generated: "${targetWorkflow}" (${modText}; ${stepText}) matched structural stages (${latestMatch?.matched_tokens.join(', ') || 'flow overlap'}), while current workspace files had no direct file-level issues requiring edits.`;
    } else {
      reason = `0 new code patches generated: "${targetWorkflow}" matches existing workspace memory (${latestMatch?.matched_tokens.join(', ') || modText}) and workspace files already satisfy audit checks.`;
    }
  } else {
    const noun = proposalCount === 1 ? 'gated proposal' : 'gated proposals';
    if (latestEntry) {
      reason = `${proposalCount} ${noun} generated after checking target workflow "${targetWorkflow}" (${classification}; observed ${modText} across ${stepText}).`;
    } else {
      reason = `${proposalCount} ${noun} generated from workspace workflow audit (${modText}; ${stepText}).`;
    }
  }

  return {
    target_workflow: targetWorkflow,
    classification,
    observed_modules: observedModules,
    observed_steps: observedSteps,
    proposal_count: proposalCount,
    reason,
  };
}

function buildThinkingTrace(params: {
  primaryGraph: CompactWorkflowGraph | null;
  memoryMatches: InternalMemoryMatch[];
  proposals: PriorProposalInput[];
  workflowMatchSummary: WorkflowMatchSummary;
}): ThinkingTrace {
  const { primaryGraph, memoryMatches, proposals, workflowMatchSummary } = params;
  const ep = primaryGraph?.entrypoint || 'workspace root';
  const modulesStr =
    primaryGraph && primaryGraph.key_modules.length > 0
      ? primaryGraph.key_modules.slice(0, 4).join(', ')
      : 'core modules';
  const flowStr =
    primaryGraph && primaryGraph.flow_steps.length > 0
      ? primaryGraph.flow_steps.join(' -> ')
      : 'input -> router/parser -> core engine -> cache/UI';
  const edgeCount = primaryGraph?.edges.length ?? 0;

  const step1: ThinkingTraceStep = {
    step: 1,
    key: 'understand_workflow',
    title: 'Understand Workflow',
    summary: `Target workflow "${workflowMatchSummary.target_workflow}" (${workflowMatchSummary.observed_modules.slice(0, 3).join(', ') || modulesStr}); mapped workspace "${ep}" (${edgeCount} dependency edge${edgeCount === 1 ? '' : 's'}) following ${flowStr}.`,
    highlights: [
      `Target workflow: ${workflowMatchSummary.target_workflow}`,
      ...(workflowMatchSummary.observed_modules.length
        ? [`Observed repo modules: ${workflowMatchSummary.observed_modules.join(', ')}`]
        : []),
      ...(workflowMatchSummary.observed_steps.length
        ? [`Observed repo steps: ${workflowMatchSummary.observed_steps.join(' -> ')}`]
        : []),
      `Workspace entrypoint: ${ep}`,
      ...(primaryGraph?.edges.length
        ? [`Edges: ${primaryGraph.edges.slice(0, 3).join('; ')}`]
        : []),
    ],
  };

  const matchedCount = memoryMatches.filter((m) => m.classification === 'matched_existing').length;
  const transferCount = memoryMatches.filter(
    (m) => m.classification === 'cross_domain_transfer',
  ).length;
  const gapCount = memoryMatches.filter((m) => m.classification === 'unseen_gap').length;

  const step2: ThinkingTraceStep = {
    step: 2,
    key: 'check_internal_memory',
    title: 'Check Internal Memory',
    summary: `Evaluated "${workflowMatchSummary.target_workflow}" as ${workflowMatchSummary.classification}: ${matchedCount} matched_existing, ${transferCount} cross_domain_transfer, ${gapCount} unseen_gap.`,
    highlights: memoryMatches
      .slice(0, 4)
      .map((m) => `[${m.classification}] ${m.title}: ${m.comparison_note}`),
  };

  const leadTransfer = memoryMatches.find((m) => m.classification !== 'unseen_gap');
  const step3: ThinkingTraceStep = {
    step: 3,
    key: 'reason_self_transfer',
    title: 'Reason About Self-Transfer',
    summary: leadTransfer
      ? `Transferring structural safeguards from "${leadTransfer.title}" sharpens routing, indexing coverage, error handling, and cache recall while frozen weights stay untouched.`
      : `Compared "${workflowMatchSummary.target_workflow}" safely against workspace boundaries without forcing mismatched code edits; frozen base weights remain untouched.`,
    highlights: [
      'Routing & indexing: connect entrypoints and module edges with learned intent guards.',
      'Error handling & memory: preserve PathGuard, backup-first writes, and zero localhost/CMD.',
    ],
  };

  const pending = proposals.filter((p) => p.status === 'pending');
  const step4: ThinkingTraceStep = {
    step: 4,
    key: 'synthesize_gated_action',
    title: 'Synthesize Gated Action',
    summary: workflowMatchSummary.reason,
    highlights:
      pending.length > 0
        ? pending.slice(0, 3).map((p) => `${p.title} (${p.target_path})`)
        : [`0 gated edits emitted (${workflowMatchSummary.classification}); review summary in card.`],
  };

  return {
    completed_steps: 4,
    stopped_reason: null,
    steps: [step1, step2, step3, step4],
  };
}

export function runBoundedThinkingPass(params: {
  enabled: boolean;
  paused?: boolean;
  filesMap: Record<string, string>;
  workspaceId: string;
  workspaceName: string;
  webWorkflows: WorkflowCacheEntryInput[];
  existingProposals: PriorProposalInput[];
  corrections: CorrectionInput[];
  learnedHints?: LearnedHintInput[];
  workspaceStackTags?: string[];
  now?: number;
}): {
  stopped: boolean;
  stoppedReason: string | null;
  targetWorkflow: string | null;
  workflowMatchSummary: WorkflowMatchSummary | null;
  workflowGraph: CompactWorkflowGraph | null;
  workflowGraphs: CompactWorkflowGraph[];
  memoryMatches: InternalMemoryMatch[];
  thinkingTrace: ThinkingTrace | null;
  generatedProposals: PriorProposalInput[];
} {
  const {
    enabled,
    paused = false,
    filesMap,
    workspaceId,
    workspaceName,
    webWorkflows,
    existingProposals,
    corrections,
    learnedHints = [],
    workspaceStackTags = [],
    now = Date.now(),
  } = params;

  if (!enabled || paused) {
    const reason = !enabled ? 'self_improvement_off' : 'engine_paused';
    return {
      stopped: true,
      stoppedReason: reason,
      targetWorkflow: null,
      workflowMatchSummary: null,
      workflowGraph: null,
      workflowGraphs: [],
      memoryMatches: [],
      thinkingTrace: null,
      generatedProposals: [],
    };
  }

  const latestEntry = selectLatestWebWorkflowEntry(webWorkflows);

  // Step 1: Extract compact workflow graphs (workspace + latest indexed workflow input)
  const { primaryGraph, workflowGraphs, signalTokens } = extractCompactWorkflowGraphs(filesMap);
  const resolvedWorkspaceStackTags = extractWorkspaceStackTags(filesMap, workspaceStackTags);

  // Step 2: Check internal ROM workflow memory before any proposal synthesis (always includes latestEntry)
  const memoryMatches = matchInternalWorkflowMemory({
    primaryGraph,
    signalTokens,
    webWorkflows,
    priorProposals: existingProposals,
    corrections,
    learnedHints,
    workspaceStackTags: resolvedWorkspaceStackTags,
  });

  const leadClass: MemoryMatchClassification =
    (latestEntry
      ? memoryMatches.find((m) => m.entry_id === latestEntry.id)?.classification
      : undefined) ??
    memoryMatches[0]?.classification ??
    'unseen_gap';

  // Step 3 + Step 4: Reason about self-transfer and only then synthesize ranked proposals + draft diffs
  const staged: PriorProposalInput[] = [];
  const routingFiles: string[] = [];

  for (const [rel, content] of Object.entries(filesMap)) {
    if (!isAuditEligiblePath(rel)) continue;
    const lines = content.replace(/\r\n/g, '\n').split('\n');
    if (lines.length > MAX_AUDIT_LINES) {
      staged.push({
        id: `size:${shortStableHex(rel)}`,
        kind: 'split_module',
        title: `Split oversized file ${rel} (${lines.length} lines)`,
        target_path: rel,
        line: 1,
        rationale: `${rel} exceeds the ${MAX_AUDIT_LINES}-line maintainability target; splitting cohesive helpers improves indexing & review clarity.`,
        suggested_patch: `Extract cohesive helper logic from ${rel} into a sibling module and re-export public symbols.`,
        draft_diff: `--- a/${rel}\n+++ b/${rel}\n@@ -1,3 +1,5 @@\n+// Extract cohesive helpers into a sibling module\n // Keep ${rel} focused (${lines.length} lines)`,
        memory_classification: leadClass,
        score: 70 + Math.min(20, Math.floor((lines.length - MAX_AUDIT_LINES) / 100)),
        status: 'pending',
        source: 'code_audit',
        created_at_ms: now,
      });
    }
    const lowerRel = rel.toLowerCase();
    if (lowerRel.includes('intent_router') || lowerRel.includes('projectcheckintent')) {
      routingFiles.push(rel);
    }
    let todoLine: number | null = null;
    let unwrapCount = 0;
    for (let i = 0; i < lines.length; i++) {
      if (todoLine === null && hasTodoOrStubMarker(lines[i])) {
        todoLine = i + 1;
      }
      if (rel.endsWith('.rs') && !lines[i].trimStart().startsWith('//') && lines[i].includes('.unwrap()')) {
        unwrapCount++;
      }
    }
    if (todoLine !== null) {
      staged.push({
        id: `todo:${shortStableHex(rel)}:${todoLine}`,
        kind: 'resolve_todo',
        title: `Resolve TODO/FIXME stub in ${rel}:${todoLine}`,
        target_path: rel,
        line: todoLine,
        rationale: `Found an unfinished comment marker or stub macro at line ${todoLine} of ${rel}.`,
        suggested_patch: `Replace the placeholder at ${rel}:${todoLine} with explicit bounded logic or error handling.`,
        draft_diff: `--- a/${rel}\n+++ b/${rel}\n@@ -${todoLine},1 +${todoLine},2 @@\n-// TODO: stub\n+// Bounded implementation with explicit Result error handling`,
        memory_classification: leadClass,
        score: 64,
        status: 'pending',
        source: 'code_audit',
        created_at_ms: now,
      });
    }
    if (rel.endsWith('.rs') && unwrapCount >= 5) {
      staged.push({
        id: `unwrap:${shortStableHex(rel)}`,
        kind: 'error_handling',
        title: `Harden ${unwrapCount} .unwrap() call(s) in ${rel}`,
        target_path: rel,
        line: null,
        rationale: `Multiple bare .unwrap() calls in ${rel} can panic on unexpected workspace input.`,
        suggested_patch: 'Replace bare .unwrap() calls on external inputs with `?` or safe fallbacks.',
        draft_diff: `--- a/${rel}\n+++ b/${rel}\n-let val = op().unwrap();\n+let val = op().map_err(|_| "Operation failed")?;`,
        memory_classification: leadClass,
        score: 68,
        status: 'pending',
        source: 'code_audit',
        created_at_ms: now,
      });
    }
  }

  if (routingFiles.length >= 2) {
    staged.push({
      id: 'routing:parity_audit',
      kind: 'routing_rule',
      title: 'Keep Rust and preview intent rules in sync',
      target_path: routingFiles[0],
      line: null,
      rationale: `Detected ${routingFiles.length} intent-routing modules (${routingFiles.join(', ')}); parity checks prevent mismatched routing.`,
      suggested_patch: 'Share regression test prompts across Rust intent_router tests and preview routing.',
      draft_diff: `--- a/${routingFiles[0]}\n+++ b/${routingFiles[0]}\n+// Keep shared intent classification rules synced with core`,
      memory_classification: 'cross_domain_transfer',
      score: 60,
      status: 'pending',
      source: 'code_audit',
      created_at_ms: now,
    });
  }

  const latestMatch = latestEntry
    ? memoryMatches.find((m) => m.entry_id === latestEntry.id)
    : undefined;
  if (
    latestEntry &&
    latestMatch &&
    latestMatch.classification === 'cross_domain_transfer' &&
    staged.length === 0
  ) {
    const targetLabel = extractTargetWorkflowLabel(latestEntry);
    const obsSteps = collectObservedFromEntry(latestEntry).observedSteps.slice(0, 3).join(' -> ') || 'workflow stages';
    staged.push({
      id: `transfer:${shortStableHex(latestEntry.id)}`,
      kind: 'cross_domain_transfer',
      title: `Adopt pattern from ${targetLabel} into ${workspaceName || workspaceId}`,
      target_path: primaryGraph?.entrypoint || 'local_paths/rom_cache/learned_patterns.json',
      line: null,
      rationale: `"${targetLabel}" shares workflow structure (${obsSteps}) via ${latestMatch.matched_tokens.join(', ') || 'flow stages'}; review before applying any workspace changes.`,
      suggested_patch: `Document or port aligned stage boundaries from "${targetLabel}" into ${primaryGraph?.entrypoint || 'core modules'}.`,
      draft_diff: `--- a/local_paths/rom_cache/learned_patterns.json\n+++ b/local_paths/rom_cache/learned_patterns.json\n+  // Transfer note (${targetLabel}): ${obsSteps}`,
      memory_classification: 'cross_domain_transfer',
      score: 56,
      status: 'pending',
      source: 'code_audit',
      created_at_ms: now,
    });
  }

  const workflowMatchSummary = buildWorkflowMatchSummary({
    latestEntry,
    primaryGraph,
    memoryMatches,
    generatedProposals: staged,
  });

  const thinkingTrace = buildThinkingTrace({
    primaryGraph,
    memoryMatches,
    proposals: [...staged, ...existingProposals],
    workflowMatchSummary,
  });

  return {
    stopped: false,
    stoppedReason: null,
    targetWorkflow: workflowMatchSummary.target_workflow,
    workflowMatchSummary,
    workflowGraph: primaryGraph,
    workflowGraphs,
    memoryMatches,
    thinkingTrace,
    generatedProposals: staged,
  };
}

export function formatConciseThinkingSummaryForChat(
  trace: ThinkingTrace | null | undefined,
  summary?: WorkflowMatchSummary | null,
): string | null {
  if (!trace || !Array.isArray(trace.steps) || trace.steps.length === 0) return null;
  const lines: string[] = [];
  if (summary) {
    lines.push(
      `Target workflow: ${summary.target_workflow} (${summary.classification}) — ${summary.reason}`,
    );
  }
  lines.push('Thinking Summary (workflow -> memory -> self-transfer -> gated action):');
  for (const step of trace.steps.slice(0, 4)) {
    lines.push(`${step.step}. ${step.title}: ${step.summary}`);
  }
  return lines.join('\n');
}
