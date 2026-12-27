import workspacesRegistryRaw from '../../local_paths/workspaces/workspaces_registry.json?raw';
import pluginsRegistryRaw from '../../local_paths/plugins/plugins_registry.json?raw';
import restrictedPathsRaw from '../../local_paths/restricted_paths.json?raw';
import defaultAnimationsRaw from '../../local_paths/workspaces/default_ws/animations.index.json?raw';
import defaultDirtyFilesRaw from '../../local_paths/workspaces/default_ws/dirty_files.txt?raw';
import defaultProjectGraphRaw from '../../local_paths/workspaces/default_ws/project_graph.json?raw';
import defaultRestrictedOverrideRaw from '../../local_paths/workspaces/default_ws/restricted_paths.override.json?raw';

import type {
  BatchReviewStatus,
  BatchReviewSummary,
  CompactWorkflowGraph,
  DesktopEntry,
  DiffFeedbackDecision,
  DiffLine,
  ExportManifest,
  FileDiff,
  FileTreeNode,
  HostSnapshot,
  InternalMemoryMatch,
  PluginSummary,
  ProjectScanReport,
  ProposedImprovement,
  ReleaseReadinessSummary,
  RuntimeReadiness,
  SelfImprovementsState,
  SelfLearningSummary,
  ShortTermTurn,
  ThinkingTrace,
  WorkflowMatchSummary,
  RepoFileSnippet,
  WebWorkflowActionReply,
  WebWorkflowEntry,
  WebWorkflowStatus,
  WorkspaceSummary,
} from './bridge';
import type { ChatTurnReply, RepoFileSnapshot } from './bridge';
import {
  buildGitHubRepoSearchUrl,
  buildLocalTopicFeatureBreakdown,
  buildTopicResearchUrl,
  buildWikipediaSearchUrl,
  buildWikipediaSummaryUrl,
  classifyAdvisorMode,
  detectCorrectionIntent,
  detectResearchTopicRequest,
  distillSearchJsonToEntry,
  distillWikipediaSearchToEntry,
  distillWikipediaSummaryToEntry,
  resolveFollowUpPrompt,
  extractDomainOrUrlReference,
  extractGitHubRepoTargetsFromSearch,
  extractMavenXmlSummary,
  extractMirrorRepoHint,
  extractRepoWorkflowSummary,
  formatCodeContentsSummary,
  formatCodeLogicExplanation,
  formatLearnedWorkflowDetail,
  inspectCodeContents,
  isCodeLogicQuery,
  isConceptualOrFeatureQuery,
  isCorsBlockedSearchEngineHost,
  isDomainOrUrlToken,
  isExplicitRepoCodeQuery,
  isMirrorLearnedRepoPrompt,
  isNamedWorkflowQuery,
  isRepoScaffoldCreatePrompt,
  matchLearnedWorkflows,
  matchStrictFileExtension,
  MAX_FILE_SNAPSHOTS,
  MAX_FILE_TREE_PATHS,
  MAX_REPO_FILE_BYTES,
  MAX_REPO_FILES,
  normalizeDocSourceUrls,
  parseGitHubRepoTarget,
  pickPrimaryMirrorEntrypoint,
  repoFilePriority,
  RESEARCH_TIMEOUT_MS,
  safeDecodeBase64Text,
  scoreTopicRelevance,
  selectGitHubFullFileTree,
  selectGitHubTreePaths,
  shouldSkipRepoPath,
  stableWorkflowId,
  stripTopicCommandPrefixes,
  isExplicitGitHubQuery,
} from './bridge';
import {
  answerTechAdviceQuestion,
  buildBasicOrProjectChatReply,
  buildImprovementAdvisorReport,
  buildRepoGraphFromFiles,
  buildSymbolIndexFromFiles,
  buildWorkflowSummary,
  classifyWorkbenchPrompt,
  detectReplyLocale,
  extractLiteralSearchQuery,
  formatAdvisorReply,
  formatCompileDiagnosticsReply,
  formatDeepExplainReply,
  formatProjectCheckSummary,
  isBasicConversationalPrompt,
  isQuestionOrHowtoPrompt,
  isQuotedOrWordLiteralSearch,
  isSelfAuditPrompt,
  isStrictCreatePrompt,
  isTechAdvicePrompt,
  scanInMemoryProjectFiles,
  type ReplyLocale,
  type WorkbenchIntentKind,
} from '../src/state/projectCheckIntent';
import {
  deduplicateWorkflowSteps,
  formatConciseThinkingSummaryForChat,
  runBoundedThinkingPass,
} from '../src/state/selfImprovementReasoning';

const STORAGE_KEY = 'winengine_web_host_state_v1';
const WEB_WORKFLOWS_STORAGE_KEY = 'winengine_web_workflows_v1';
const TRAINING_INTERNET_STORAGE_KEY = 'winengine_training_internet_enabled_v1';
const MAX_WEB_WORKFLOWS = 24;
const MAX_WEB_FETCH_BYTES = 1024 * 1024;
const MAX_WEB_STORE_BYTES = 3 * 1024 * 1024;
const MAX_SCAFFOLD_FILES = 6;
const WEB_FETCH_TIMEOUT_MS = 8000;
const MODEL_RAM_MB = 320;
const MAX_FILE_BYTES = 250_000;
const SUPPORTED_LANGS = new Set(['rust', 'kotlin', 'cpp', 'java', 'javascript', 'css', 'xml']);

function loadTrainingInternetEnabled(): boolean {
  try {
    return window.localStorage.getItem(TRAINING_INTERNET_STORAGE_KEY) === 'true';
  } catch {
    return false;
  }
}

function saveTrainingInternetEnabled(enabled: boolean): boolean {
  try {
    window.localStorage.setItem(TRAINING_INTERNET_STORAGE_KEY, enabled ? 'true' : 'false');
    window.dispatchEvent(new CustomEvent('winengine:training-internet-changed', { detail: enabled }));
  } catch {
    // Keep non-fatal if storage is blocked
  }
  return enabled;
}

const VALID_SOURCE_MODES = new Set<WebWorkflowEntry['sourceMode']>([
  'web',
  'excerpt',
  'github_repo',
  'topic_research',
  'multi_file',
]);

function asStringArray(value: unknown): string[] {
  return Array.isArray(value) ? value.filter((item): item is string => typeof item === 'string') : [];
}

function normalizeWebWorkflowEntry(raw: unknown): WebWorkflowEntry | null {
  if (!raw || typeof raw !== 'object') return null;
  const item = raw as Record<string, unknown>;
  const url = typeof item.url === 'string' ? item.url.trim() : '';
  const title = typeof item.title === 'string' && item.title.trim() ? item.title.trim() : url || 'Untitled';
  const host = typeof item.host === 'string' && item.host.trim() ? item.host.trim() : 'local';
  const id = typeof item.id === 'string' && item.id.trim() ? item.id.trim() : stableWorkflowId(url || title);
  if (!url) return null;

  let repoWorkflow: WebWorkflowEntry['repoWorkflow'] = null;
  if (item.repoWorkflow && typeof item.repoWorkflow === 'object') {
    const rw = item.repoWorkflow as Record<string, unknown>;
    const rawSnaps = Array.isArray(rw.fileSnapshots) ? rw.fileSnapshots : [];
    const fileSnapshots: RepoFileSnapshot[] = [];
    for (const snapRaw of rawSnaps) {
      if (!snapRaw || typeof snapRaw !== 'object') continue;
      const s = snapRaw as Record<string, unknown>;
      const path = typeof s.path === 'string' ? s.path.trim() : '';
      if (!path) continue;
      fileSnapshots.push({
        path,
        language: typeof s.language === 'string' && s.language.trim() ? s.language.trim() : 'text',
        imports: asStringArray(s.imports),
        keySymbols: asStringArray(s.keySymbols),
        xmlIds: asStringArray(s.xmlIds),
        codeExcerpt: typeof s.codeExcerpt === 'string' ? s.codeExcerpt : '',
        content: typeof s.content === 'string' ? s.content : '',
      });
      if (fileSnapshots.length >= MAX_FILE_SNAPSHOTS) break;
    }
    const sanitizeCompactGraph = (raw: unknown): CompactWorkflowGraph | null => {
      if (!raw || typeof raw !== 'object') return null;
      const g = raw as Record<string, unknown>;
      return {
        entrypoint: typeof g.entrypoint === 'string' ? g.entrypoint : '',
        key_modules: asStringArray(g.key_modules),
        edges: asStringArray(g.edges),
        flow_steps: asStringArray(g.flow_steps),
      };
    };
    const workflowGraph = sanitizeCompactGraph(rw.workflowGraph);
    const workflowGraphs = Array.isArray(rw.workflowGraphs)
      ? rw.workflowGraphs
          .map(sanitizeCompactGraph)
          .filter((g): g is CompactWorkflowGraph => g !== null)
          .slice(0, 6)
      : workflowGraph
        ? [workflowGraph]
        : [];
    repoWorkflow = {
      purpose: typeof rw.purpose === 'string' ? rw.purpose : undefined,
      stackLanguages: asStringArray(rw.stackLanguages),
      workspaceModules: asStringArray(rw.workspaceModules),
      entrypoints: asStringArray(rw.entrypoints),
      dependencyEdges: asStringArray(rw.dependencyEdges),
      pipelineStages: asStringArray(rw.pipelineStages),
      executionFlow: asStringArray(rw.executionFlow),
      publicSymbols: asStringArray(rw.publicSymbols),
      markers: asStringArray(rw.markers),
      filesAnalyzed: typeof rw.filesAnalyzed === 'number' && Number.isFinite(rw.filesAnalyzed)
        ? Math.max(0, Math.round(rw.filesAnalyzed))
        : 0,
      fileTree: asStringArray(rw.fileTree).slice(0, MAX_FILE_TREE_PATHS),
      fileSnapshots,
      workflowGraph,
      workflowGraphs,
    };
  }

  const rawMode = typeof item.sourceMode === 'string' ? item.sourceMode : 'web';
  const sourceMode = VALID_SOURCE_MODES.has(rawMode as WebWorkflowEntry['sourceMode'])
    ? (rawMode as WebWorkflowEntry['sourceMode'])
    : 'web';

  return {
    id,
    url,
    host,
    title,
    summary: typeof item.summary === 'string' ? item.summary : '',
    headings: asStringArray(item.headings),
    workflowSteps: asStringArray(item.workflowSteps),
    apiTerms: asStringArray(item.apiTerms),
    sourceMode,
    repoWorkflow,
    topicQuery: typeof item.topicQuery === 'string' ? item.topicQuery : null,
    updatedAtEpochMs:
      typeof item.updatedAtEpochMs === 'number' && Number.isFinite(item.updatedAtEpochMs)
        ? item.updatedAtEpochMs
        : Date.now(),
  };
}

function loadWebWorkflowEntries(): WebWorkflowEntry[] {
  try {
    const raw = window.localStorage.getItem(WEB_WORKFLOWS_STORAGE_KEY);
    if (!raw || raw.length > MAX_WEB_STORE_BYTES) return [];
    const parsed = JSON.parse(raw) as { entries?: unknown[] };
    if (!Array.isArray(parsed?.entries)) return [];
    const normalized: WebWorkflowEntry[] = [];
    for (const item of parsed.entries) {
      const clean = normalizeWebWorkflowEntry(item);
      if (clean) normalized.push(clean);
      if (normalized.length >= MAX_WEB_WORKFLOWS) break;
    }
    return normalized;
  } catch {
    return [];
  }
}

function saveWebWorkflowEntries(entries: WebWorkflowEntry[]): WebWorkflowEntry[] {
  const bounded = entries.slice(0, MAX_WEB_WORKFLOWS);
  let active = bounded;
  while (active.length > 0) {
    try {
      const payload = { schemaVersion: 1, weightsFrozen: true, entries: active };
      const raw = JSON.stringify(payload);
      if (raw.length > MAX_WEB_STORE_BYTES && active.length > 1) {
        active = active.slice(0, -1);
        continue;
      }
      window.localStorage.setItem(WEB_WORKFLOWS_STORAGE_KEY, raw);
      return active;
    } catch {
      if (active.length > 1) {
        active = active.slice(0, -1);
      } else {
        // Last resort: strip full content bodies if browser storage quota is tightly constrained
        const compact = active.map((entry) =>
          entry.repoWorkflow
            ? {
                ...entry,
                repoWorkflow: {
                  ...entry.repoWorkflow,
                  fileSnapshots: (entry.repoWorkflow.fileSnapshots ?? []).map((s) => ({
                    ...s,
                    content: '',
                  })),
                },
              }
            : entry,
        );
        try {
          window.localStorage.setItem(
            WEB_WORKFLOWS_STORAGE_KEY,
            JSON.stringify({ schemaVersion: 1, weightsFrozen: true, entries: compact }),
          );
          return compact;
        } catch {
          return bounded;
        }
      }
    }
  }
  return [];
}

function isDisallowedIpv4Literal(host: string): boolean {
  const parts = host.split('.');
  if (parts.length !== 4 || !parts.every((p) => /^\d+$/.test(p))) {
    return parts.length > 0 && parts.every((p) => /^(0x[0-9a-f]+|\d+)$/i.test(p));
  }
  const [a, b, c] = parts.map(Number);
  return (
    a === 0 ||
    a === 10 ||
    a === 127 ||
    (a === 100 && b >= 64 && b <= 127) ||
    (a === 169 && b === 254) ||
    (a === 172 && b >= 16 && b <= 31) ||
    (a === 192 && b === 168) ||
    (a === 192 && b === 0 && (c === 0 || c === 2)) ||
    (a === 198 && (b === 18 || b === 19)) ||
    a >= 224
  );
}

function isDisallowedIpv6Literal(host: string): boolean {
  const norm = host.toLowerCase();
  if (norm === '::1' || norm === '::' || norm === '0:0:0:0:0:0:0:1') return true;
  if (norm.startsWith('fe80:') || norm.startsWith('fc') || norm.startsWith('fd')) return true;
  if (norm.startsWith('::ffff:')) {
    return isDisallowedIpv4Literal(norm.slice('::ffff:'.length));
  }
  return false;
}

function validatePublicHttpsUrl(rawUrl: string): { url: string; host: string } | { error: string } {
  const trimmed = rawUrl.trim();
  if (!trimmed) return { error: 'Enter an https:// URL first.' };
  if (trimmed.length > 1024) return { error: 'URL is too long.' };
  if (!trimmed.toLowerCase().startsWith('https://')) {
    return { error: 'Only https:// links are allowed.' };
  }
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    return { error: 'Enter a valid https:// URL.' };
  }
  if (parsed.protocol !== 'https:') return { error: 'Only https:// links are allowed.' };
  if (parsed.username || parsed.password) {
    return { error: 'Embedded credentials in URLs are blocked.' };
  }
  const host = parsed.hostname.replace(/^\[|\]$/g, '').replace(/\.$/, '').toLowerCase();
  if (
    !host ||
    host === 'localhost' ||
    host.endsWith('.localhost') ||
    host.endsWith('.local') ||
    host.endsWith('.internal') ||
    host.endsWith('.lan') ||
    host.endsWith('.home.arpa') ||
    host === 'metadata.google.internal'
  ) {
    return { error: 'Local and private hosts are blocked.' };
  }
  if (host.includes(':')) {
    if (isDisallowedIpv6Literal(host)) {
      return { error: 'Loopback and private IP addresses are blocked.' };
    }
  } else if (isDisallowedIpv4Literal(host)) {
    return { error: 'Loopback and private IP addresses are blocked.' };
  } else if (!host.includes('.')) {
    return { error: 'Use a fully qualified public https:// domain.' };
  }
  return { url: parsed.toString(), host };
}

function stableWebWorkflowId(url: string): string {
  let hash = 0x811c9dc5;
  for (let i = 0; i < url.length; i++) {
    hash ^= url.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193) >>> 0;
  }
  return `wf_${hash.toString(16).padStart(8, '0')}`;
}

function extractWebWorkflowEntry(
  validated: { url: string; host: string },
  content: string,
  isHtml: boolean,
  sourceMode: 'web' | 'excerpt',
): WebWorkflowEntry {
  const bounded = content.slice(0, isHtml ? MAX_WEB_FETCH_BYTES : 48_000);
  let title = validated.host;
  const headings: string[] = [];
  let plainText = bounded;

  if (isHtml && typeof DOMParser !== 'undefined') {
    const doc = new DOMParser().parseFromString(bounded, 'text/html');
    doc.querySelectorAll('script, style, noscript, svg, iframe, template').forEach((n) => n.remove());
    title = (doc.title || '').trim() || validated.host;
    doc.querySelectorAll('h1, h2, h3').forEach((el) => {
      const t = (el.textContent ?? '').replace(/\s+/g, ' ').trim();
      if (t.length >= 3 && t.length <= 160 && !headings.some((h) => h.toLowerCase() === t.toLowerCase()) && headings.length < 8) {
        headings.push(t);
      }
    });
    plainText = (doc.body?.textContent ?? '')
      .split(/\r?\n/)
      .map((l) => l.replace(/\s+/g, ' ').trim())
      .filter(Boolean)
      .join('\n');
  } else {
    const lines = bounded.split(/\r?\n/).map((l) => l.replace(/\s+/g, ' ').trim()).filter(Boolean);
    if (lines.length > 0) {
      title = lines[0].replace(/^[#\-*\s]+/, '').slice(0, 120) || validated.host;
    }
    for (const line of lines) {
      if (line.startsWith('#')) {
        const h = line.replace(/^#+\s*/, '').trim();
        if (h.length >= 3 && h.length <= 140 && !headings.includes(h) && headings.length < 8) {
          headings.push(h);
        }
      }
    }
    plainText = lines.join('\n');
  }

  const workflowSteps: string[] = [];
  for (const line of plainText.split('\n')) {
    const lower = line.toLowerCase();
    if (line.length < 12 || line.length > 160) continue;
    if (
      /^(1\.|2\.|3\.|- |\* |# )/.test(line) ||
      /\b(step|workflow|pipeline|build|install|configure)\b/.test(lower)
    ) {
      const clean = line.replace(/^[#\-*\s]+/, '').trim();
      if (clean && !workflowSteps.includes(clean) && workflowSteps.length < 6) {
        workflowSteps.push(clean);
      }
    }
  }

  const apiTerms: string[] = [];
  for (const tok of plainText.split(/[^A-Za-z0-9_:.-]+/)) {
    const clean = tok.replace(/^[._-]+|[._-]+$/g, '');
    if (clean.length < 4 || clean.length > 42) continue;
    const apiShape =
      clean.includes('::') ||
      clean.includes('_') ||
      (/[A-Z]/.test(clean.slice(1)) && /[a-z]/.test(clean));
    if (apiShape && !apiTerms.some((t) => t.toLowerCase() === clean.toLowerCase()) && apiTerms.length < 10) {
      apiTerms.push(clean);
    }
  }

  const summaryRaw =
    plainText.split('\n').filter((l) => l.length >= 20).slice(0, 4).join(' ') ||
    headings.join(' · ') ||
    title;
  const summary = summaryRaw.length > 600 ? `${summaryRaw.slice(0, 600)}…` : summaryRaw;

  return {
    id: stableWebWorkflowId(validated.url),
    url: validated.url,
    host: validated.host,
    title: title.length > 120 ? `${title.slice(0, 120)}…` : title,
    summary,
    headings,
    workflowSteps,
    apiTerms,
    sourceMode,
    updatedAtEpochMs: Date.now(),
  };
}

function matchWebWorkflowsNote(prompt: string): string | null {
  const entries = loadWebWorkflowEntries();
  const matched = matchLearnedWorkflows(entries, prompt, 2);
  if (matched.length === 0) return null;
  const lines = ['From your learned workflows & research:'];
  for (const entry of matched) {
    let detail: string;
    if (entry.repoWorkflow) {
      const rw = entry.repoWorkflow;
      const bits: string[] = [];
      if (rw.purpose) {
        bits.push(`Purpose: ${rw.purpose.slice(0, 120)}`);
      }
      if (rw.entrypoints.length > 0) {
        bits.push(`Entry: ${rw.entrypoints[0]}`);
      }
      if (rw.workspaceModules.length > 0) {
        bits.push(`Modules: ${rw.workspaceModules.slice(0, 3).join(', ')}`);
      }
      const rawFlow =
        (rw.executionFlow?.length ?? 0) > 0 ? rw.executionFlow! : rw.pipelineStages;
      const flow = deduplicateWorkflowSteps(rawFlow, { excludePurpose: rw.purpose, maxSteps: 5 });
      if (flow.length > 0) {
        bits.push(`How it works: ${flow.join(' -> ')}`);
      }
      if (bits.length === 0 && rw.stackLanguages.length > 0) {
        bits.push(`stack: ${rw.stackLanguages.slice(0, 3).join(', ')}`);
      }
      detail = bits.length > 0 ? bits.join(' | ') : entry.summary.slice(0, 180);
    } else {
      detail =
        entry.workflowSteps[0] ??
        (entry.headings.length > 0 ? entry.headings.slice(0, 3).join(' · ') : entry.summary.slice(0, 180));
    }
    const label =
      entry.sourceMode === 'topic_research'
        ? 'Research'
        : entry.sourceMode === 'github_repo' || entry.sourceMode === 'multi_file'
          ? 'Repo'
          : entry.host;
    lines.push(`- ${entry.title} (${label}): ${detail}`);
  }
  return lines.join('\n');
}

function matchLearnedWorkflowsReply(prompt: string, locale: ReplyLocale): string | null {
  const entries = loadWebWorkflowEntries();
  const matched = matchLearnedWorkflows(entries, prompt, 2);
  if (matched.length === 0) return null;
  const primary = isCodeLogicQuery(prompt)
    ? formatCodeLogicExplanation(matched[0], locale)
    : formatLearnedWorkflowDetail(matched[0], locale);
  const parts = [primary];
  if (matched.length > 1) {
    const extra = matched[1];
    parts.push(
      locale === 'hindi'
        ? `अन्य संबंधित परिणाम: ${extra.title}`
        : `Also matched: ${extra.title}`,
    );
  }
  return parts.join('\n\n');
}

function sanitizeScaffoldRelPath(raw: string, wsId: string): string | null {
  const norm = raw.trim().replace(/\\/g, '/').replace(/^\/+/, '');
  if (!norm || norm.includes('\0')) return null;
  const parts = norm.split('/').filter(Boolean);
  if (parts.length === 0) return null;
  for (const seg of parts) {
    const low = seg.toLowerCase();
    if (
      seg === '.' ||
      seg === '..' ||
      low === '.env' ||
      low === '.git' ||
      low === 'restricted_paths.json' ||
      low === 'local_paths' ||
      low === 'node_modules' ||
      low === 'target'
    ) {
      return null;
    }
  }
  const clean = parts.join('/');
  return isBlockedIntentPath(clean, wsId) ? null : clean;
}

function formatMissingPathsNote(missing: string[]): string {
  if (missing.length === 0) return '';
  const shown = missing.slice(0, 12);
  const extra = missing.length - shown.length;
  return extra > 0
    ? ` Not fetched / missing (${missing.length}): ${shown.join(', ')}, +${extra} more.`
    : ` Not fetched / missing (${missing.length}): ${shown.join(', ')}.`;
}

function mirrorLearnedRepoToWorkspace(
  prompt: string,
  wsId: string,
  prefix: string,
  files: Record<string, string>,
  changes: Record<string, [string, string]>,
  persisted: PersistedState,
): ChatTurnReply {
  const entries = loadWebWorkflowEntries();
  const hint = extractMirrorRepoHint(prompt);
  let matched = matchLearnedWorkflows(entries, hint, 1);
  if (matched.length === 0 && hint !== prompt) {
    matched = matchLearnedWorkflows(entries, prompt, 1);
  }
  if (matched.length === 0) {
    return {
      ok: false,
      reply:
        'No matching learned repository was found in local Training data. Index it first via Settings -> Training (Learn Workflow).',
      affectedFiles: [],
      hasDiff: false,
    };
  }
  const entry = matched[0];
  const rw = entry.repoWorkflow;
  const snapshots = rw?.fileSnapshots ?? [];
  if (!rw || snapshots.length === 0) {
    const missingNote = formatMissingPathsNote(rw?.fileTree ?? []);
    return {
      ok: false,
      reply: `"${entry.title}" has no cached source file contents to mirror (generic boilerplate was not substituted). Re-index it via Settings -> Training (Learn Workflow).${missingNote}`,
      affectedFiles: [],
      hasDiff: false,
    };
  }

  const created: string[] = [];
  const updated: string[] = [];
  const writtenLower = new Set<string>();
  let skipped = 0;
  let totalLines = 0;
  const affected: string[] = [];

  for (const snap of snapshots) {
    const safeRel = sanitizeScaffoldRelPath(snap.path, wsId);
    if (!safeRel) {
      skipped += 1;
      continue;
    }
    const rawBody = snap.content?.trim()
      ? snap.content
      : snap.codeExcerpt?.trim()
        ? snap.codeExcerpt
        : '';
    if (!rawBody) {
      skipped += 1;
      continue;
    }
    let body = rawBody.slice(0, MAX_REPO_FILE_BYTES);
    if (!body.endsWith('\n')) body += '\n';

    const fullPath = `${prefix}${safeRel}`;
    if (!checkPathAllowed(fullPath)) {
      skipped += 1;
      continue;
    }
    const existed = safeRel in files;
    const prev = existed ? files[safeRel] : '';
    if (existed && prev === body) {
      writtenLower.add(safeRel.toLowerCase());
      skipped += 1;
      continue;
    }

    // Backup-first on overwrite: keep the original baseline content in `changes` for View Changes.
    const baseline = fullPath in changes ? changes[fullPath][0] : prev;
    files[safeRel] = body;
    changes[fullPath] = [baseline, body];
    writtenLower.add(safeRel.toLowerCase());
    if (existed) {
      updated.push(safeRel);
    } else {
      created.push(safeRel);
    }
    affected.push(safeRel);
    totalLines += body.replace(/\r\n/g, '\n').trimEnd().split('\n').length;
  }

  const missingPaths = (rw.fileTree ?? []).filter((p) => {
    const norm = p.replace(/\\/g, '/').replace(/^\/+/, '').toLowerCase();
    return !writtenLower.has(norm);
  });
  const missingNote = formatMissingPathsNote(missingPaths);

  if (affected.length === 0) {
    return {
      ok: false,
      reply: `Mirrored ${entry.title} check: 0 new changes (${skipped} skipped/unchanged).${missingNote}`,
      affectedFiles: [],
      hasDiff: false,
    };
  }

  const primary = pickPrimaryMirrorEntrypoint(affected, rw.entrypoints);
  if (primary) {
    const idx = affected.indexOf(primary);
    if (idx > 0) {
      affected.splice(idx, 1);
      affected.unshift(primary);
    }
  }

  savePersistedState(persisted);
  const shown = affected.slice(0, 10);
  const extra = affected.length - shown.length;
  const fileSummary = extra > 0 ? `${shown.join(', ')}, +${extra} more` : shown.join(', ');
  return {
    ok: true,
    reply: `Mirrored ${affected.length} file${affected.length === 1 ? '' : 's'} from ${entry.title}: ${created.length} created, ${updated.length} updated (backup saved), ${skipped} skipped (+${totalLines} line${totalLines === 1 ? '' : 's'}): ${fileSummary}.${missingNote}`,
    affectedFiles: affected,
    hasDiff: true,
  };
}

function scaffoldFilesFromLearnedRepo(
  prompt: string,
  wsId: string,
  prefix: string,
  files: Record<string, string>,
  changes: Record<string, [string, string]>,
  persisted: PersistedState,
): ChatTurnReply {
  const entries = loadWebWorkflowEntries();
  const matched = matchLearnedWorkflows(entries, prompt, 1);
  if (matched.length === 0) {
    return {
      ok: false,
      reply:
        'No matching learned repository was found in local Training data. Index it first via Settings -> Training, or specify an explicit filename (for example: create notes.txt).',
      affectedFiles: [],
      hasDiff: false,
    };
  }
  const entry = matched[0];
  const rw = entry.repoWorkflow;
  const candidates: Array<{ rel: string; content: string }> = [];

  if (rw) {
    for (const snap of (rw.fileSnapshots ?? []).slice(0, MAX_SCAFFOLD_FILES)) {
      const safeRel = sanitizeScaffoldRelPath(snap.path, wsId);
      if (!safeRel || candidates.some((c) => c.rel === safeRel)) continue;
      const rawSrc = snap.content?.trim() ? snap.content : snap.codeExcerpt;
      let body = rawSrc?.trim()
        ? rawSrc.slice(0, MAX_REPO_FILE_BYTES)
        : synthesizeContentForExtension(safeRel, entry.title);
      if (!body.endsWith('\n')) body += '\n';
      candidates.push({ rel: safeRel, content: body });
    }
    if (candidates.length === 0) {
      for (const ep of rw.entrypoints.slice(0, MAX_SCAFFOLD_FILES)) {
        const safeRel = sanitizeScaffoldRelPath(ep, wsId);
        if (!safeRel || candidates.some((c) => c.rel === safeRel)) continue;
        candidates.push({ rel: safeRel, content: synthesizeContentForExtension(safeRel, entry.title) });
      }
    }
    if (candidates.length === 0) {
      for (const modName of rw.workspaceModules.slice(0, MAX_SCAFFOLD_FILES)) {
        const safeRel = sanitizeScaffoldRelPath(`${modName}/mod.rs`, wsId);
        if (!safeRel || candidates.some((c) => c.rel === safeRel)) continue;
        candidates.push({ rel: safeRel, content: synthesizeContentForExtension(safeRel, entry.title) });
      }
    }
  }

  if (candidates.length === 0) {
    const slug = entry.title
      .replace(/[^A-Za-z0-9_]/g, '')
      .slice(0, 24)
      .toLowerCase();
    const fallbackName = slug ? `${slug}_notes.md` : 'learned_workflow.md';
    candidates.push({
      rel: fallbackName,
      content: `# ${entry.title}\n\nSource: ${entry.url}\n\n${entry.summary}\n`,
    });
  }

  const created: string[] = [];
  let totalLines = 0;
  for (const item of candidates.slice(0, MAX_SCAFFOLD_FILES)) {
    const fullPath = `${prefix}${item.rel}`;
    if (!checkPathAllowed(fullPath) || item.rel in files) continue;
    files[item.rel] = item.content;
    changes[fullPath] = ['', item.content];
    created.push(item.rel);
    totalLines += item.content.replace(/\r\n/g, '\n').trimEnd().split('\n').length;
  }

  if (created.length === 0) {
    return {
      ok: false,
      reply: `Matching files from ${entry.title} already exist or are blocked in the active workspace.`,
      affectedFiles: [],
      hasDiff: false,
    };
  }

  savePersistedState(persisted);
  return {
    ok: true,
    reply: `Created ${created.length} file${created.length === 1 ? '' : 's'} from ${entry.title} (+${totalLines} line${totalLines === 1 ? '' : 's'}): ${created.join(', ')}.`,
    affectedFiles: created,
    hasDiff: true,
  };
}

function buildRepoEntryInBrowser(
  validated: { url: string; host: string },
  title: string,
  snippets: RepoFileSnippet[],
  sourceMode: 'github_repo' | 'multi_file',
  fullFileTree?: string[],
): WebWorkflowEntry {
  const { repoWorkflow, headings, workflowSteps, apiTerms } = extractRepoWorkflowSummary(
    snippets,
    fullFileTree,
  );
  const parts: string[] = [];
  if (repoWorkflow.stackLanguages.length > 0) {
    parts.push(`Stack: ${repoWorkflow.stackLanguages.join(', ')}`);
  }
  if (repoWorkflow.pipelineStages.length > 0) {
    parts.push(`Flow: ${repoWorkflow.pipelineStages.join(' -> ')}`);
  }
  if (repoWorkflow.entrypoints.length > 0) {
    parts.push(`Entrypoints: ${repoWorkflow.entrypoints.join(', ')}`);
  }
  if (repoWorkflow.workspaceModules.length > 0) {
    parts.push(`Modules: ${repoWorkflow.workspaceModules.join(', ')}`);
  }
  if (repoWorkflow.markers.length > 0) {
    parts.push(`${repoWorkflow.markers.length} TODO/stub markers`);
  }
  const rawSummary = parts.join(' · ') || title;
  return {
    id: stableWorkflowId(validated.url),
    url: validated.url,
    host: validated.host,
    title: title.length > 120 ? `${title.slice(0, 120)}…` : title,
    summary: rawSummary.length > 600 ? `${rawSummary.slice(0, 600)}…` : rawSummary,
    headings,
    workflowSteps,
    apiTerms,
    sourceMode,
    repoWorkflow,
    topicQuery: null,
    updatedAtEpochMs: Date.now(),
  };
}

async function fetchBoundedTextWithStatus(
  url: string,
  maxBytes: number,
  timeoutMs = WEB_FETCH_TIMEOUT_MS,
): Promise<{ ok: true; text: string; contentType: string } | { ok: false; status: WebWorkflowStatus; message: string }> {
  if (!loadTrainingInternetEnabled()) {
    return {
      ok: false,
      status: 'offline',
      message: 'Turn on Internet for Training to fetch web links, or paste text below to index locally.',
    };
  }
  const check = validatePublicHttpsUrl(url);
  if ('error' in check) {
    return { ok: false, status: 'blocked', message: check.error };
  }
  if (isCorsBlockedSearchEngineHost(check.host)) {
    return {
      ok: false,
      status: 'cors_blocked',
      message: 'CORS / preview network blocked for search-engine HTML. Paste notes below and click Index Research Notes Locally.',
    };
  }
  const controller = new AbortController();
  const timer = window.setTimeout(() => controller.abort(), timeoutMs);
  try {
    const response = await fetch(check.url, {
      method: 'GET',
      mode: 'cors',
      credentials: 'omit',
      redirect: 'error',
      signal: controller.signal,
    });
    if (response.status === 429 || response.status === 403) {
      const remaining = response.headers.get('x-ratelimit-remaining');
      if (response.status === 429 || remaining === '0') {
        return {
          ok: false,
          status: 'rate_limited',
          message: 'Rate limited by the remote host. Wait a moment or paste file snippets below to index locally.',
        };
      }
      return {
        ok: false,
        status: 'offline',
        message: `Offline / CORS blocked (status ${response.status}). Paste snippets below to index locally.`,
      };
    }
    if (!response.ok) {
      return {
        ok: false,
        status: 'offline',
        message: `Offline / CORS blocked (status ${response.status}). Paste snippets below to index locally.`,
      };
    }
    const contentLengthHeader = response.headers.get('content-length');
    if (contentLengthHeader) {
      const declaredBytes = Number.parseInt(contentLengthHeader, 10);
      if (Number.isFinite(declaredBytes) && declaredBytes > maxBytes * 2) {
        return { ok: false, status: 'blocked', message: 'Remote file exceeded maximum size cap.' };
      }
    }
    const contentType = (response.headers.get('content-type') ?? '').toLowerCase();
    const text = (await response.text()).slice(0, maxBytes);
    return { ok: true, text, contentType };
  } catch (err) {
    if (err instanceof DOMException && err.name === 'AbortError') {
      return {
        ok: false,
        status: 'offline',
        message: 'Offline / request timed out. Paste snippets below to index locally.',
      };
    }
    return {
      ok: false,
      status: 'cors_blocked',
      message: 'Offline / CORS blocked. Paste snippets or notes below to index locally.',
    };
  } finally {
    window.clearTimeout(timer);
  }
}

async function fetchGitHubRepoInBrowser(
  validated: { url: string; host: string },
  existing: WebWorkflowEntry[],
): Promise<WebWorkflowActionReply | null> {
  const target = parseGitHubRepoTarget(validated.url);
  if (!target) return null;

  if (target.isBlob) {
    const filePath = target.subpath ?? 'README.md';
    const isCode = repoFilePriority(filePath) !== null && (repoFilePriority(filePath) ?? 9) <= 2 && !filePath.toLowerCase().endsWith('.md');
    if (!isCode) return null;
    const rawUrl = `https://raw.githubusercontent.com/${target.owner}/${target.repo}/${target.branch ?? 'main'}/${filePath}`;
    const res = await fetchBoundedTextWithStatus(rawUrl, MAX_REPO_FILE_BYTES);
    if (!res.ok) {
      return {
        status: res.status,
        message: res.message,
        entry: null,
        entries: existing,
        trainingInternetEnabled: loadTrainingInternetEnabled(),
      };
    }
    const entry = buildRepoEntryInBrowser(
      validated,
      `${target.owner}/${target.repo}:${filePath}`,
      [{ path: filePath, content: res.text }],
      'github_repo',
    );
    const saved = saveWebWorkflowEntries([entry, ...existing.filter((e) => e.url.toLowerCase() !== entry.url.toLowerCase())]);
    return {
      status: 'indexed',
      message: `Indexed workflow from ${entry.title}.`,
      entry,
      entries: saved,
      trainingInternetEnabled: true,
    };
  }

  const candidateRefs: string[] = target.branch ? [target.branch] : ['main', 'master'];
  let chosenRef: string | null = null;
  let selectedPaths: string[] = [];
  let fullFileTree: string[] = [];
  let attemptedDefault = false;
  let lastStatus: WebWorkflowStatus = 'cors_blocked';
  let lastMessage = 'Offline / CORS blocked. Paste source file snippets below to build a RepoWorkflowSummary locally.';

  for (let i = 0; i < candidateRefs.length; i++) {
    const refName = candidateRefs[i];
    const treeUrl = `https://api.github.com/repos/${target.owner}/${target.repo}/git/trees/${refName}?recursive=1`;
    const treeRes = await fetchBoundedTextWithStatus(treeUrl, MAX_WEB_FETCH_BYTES);
    if (treeRes.ok) {
      const paths = selectGitHubTreePaths(treeRes.text, target.subpath, MAX_REPO_FILES);
      if (paths.length > 0) {
        chosenRef = refName;
        fullFileTree = selectGitHubFullFileTree(treeRes.text, target.subpath, MAX_FILE_TREE_PATHS);
        selectedPaths = paths;
        break;
      }
    } else if (treeRes.status === 'rate_limited') {
      return {
        status: 'rate_limited',
        message: treeRes.message,
        entry: null,
        entries: existing,
        trainingInternetEnabled: loadTrainingInternetEnabled(),
      };
    } else {
      lastStatus = treeRes.status;
      lastMessage = treeRes.message;
    }

    if (!chosenRef && i === candidateRefs.length - 1 && !attemptedDefault && !target.branch) {
      attemptedDefault = true;
      const metaRes = await fetchBoundedTextWithStatus(
        `https://api.github.com/repos/${target.owner}/${target.repo}`,
        64 * 1024,
      );
      if (metaRes.ok) {
        try {
          const meta = JSON.parse(metaRes.text) as { default_branch?: string };
          if (meta.default_branch && !candidateRefs.includes(meta.default_branch)) {
            candidateRefs.push(meta.default_branch);
          }
        } catch {
          // Ignore malformed metadata response
        }
      } else if (metaRes.status === 'rate_limited') {
        return {
          status: 'rate_limited',
          message: metaRes.message,
          entry: null,
          entries: existing,
          trainingInternetEnabled: loadTrainingInternetEnabled(),
        };
      }
    }
  }

  if (!chosenRef || selectedPaths.length === 0) {
    return {
      status: lastStatus,
      message: lastMessage,
      entry: null,
      entries: existing,
      trainingInternetEnabled: loadTrainingInternetEnabled(),
    };
  }

  const fetched: RepoFileSnippet[] = [];
  for (const relPath of selectedPaths.slice(0, MAX_REPO_FILES)) {
    const rawUrl = `https://raw.githubusercontent.com/${target.owner}/${target.repo}/${chosenRef}/${relPath}`;
    const fileRes = await fetchBoundedTextWithStatus(rawUrl, MAX_REPO_FILE_BYTES);
    if (fileRes.ok && fileRes.text.trim() && !fileRes.text.includes('\0')) {
      fetched.push({ path: relPath, content: fileRes.text });
    } else if (!fileRes.ok && fileRes.status === 'rate_limited') {
      if (fetched.length === 0) {
        return {
          status: 'rate_limited',
          message: fileRes.message,
          entry: null,
          entries: existing,
          trainingInternetEnabled: loadTrainingInternetEnabled(),
        };
      }
      break;
    }
  }

  if (fetched.length === 0) {
    return {
      status: lastStatus,
      message: lastMessage,
      entry: null,
      entries: existing,
      trainingInternetEnabled: loadTrainingInternetEnabled(),
    };
  }
  const entry = buildRepoEntryInBrowser(
    validated,
    `${target.owner}/${target.repo} (${fetched.length} files)`,
    fetched,
    'github_repo',
    fullFileTree,
  );
  const saved = saveWebWorkflowEntries([entry, ...existing.filter((e) => e.url.toLowerCase() !== entry.url.toLowerCase())]);
  return {
    status: 'indexed',
    message: `Indexed ${fetched.length} source files from ${target.owner}/${target.repo} (${fullFileTree.length} paths in tree).`,
    entry,
    entries: saved,
    trainingInternetEnabled: true,
  };
}

function learnRepoSnippetsInBrowser(rawUrl: string, snippets: RepoFileSnippet[]): WebWorkflowActionReply {
  const existing = loadWebWorkflowEntries();
  const internetOn = loadTrainingInternetEnabled();
  const validated = validatePublicHttpsUrl(rawUrl);
  if ('error' in validated) {
    return {
      status: 'blocked',
      message: validated.error,
      entry: null,
      entries: existing,
      trainingInternetEnabled: internetOn,
    };
  }
  const clean = snippets
    .filter((s) => s.path.trim() && s.content.trim().length >= 4 && !shouldSkipRepoPath(s.path))
    .slice(0, MAX_REPO_FILES)
    .map((s) => ({
      path: s.path.trim().replace(/\\/g, '/'),
      content: s.content.slice(0, MAX_REPO_FILE_BYTES),
    }));
  if (clean.length === 0) {
    return {
      status: 'idle',
      message: 'Add at least one valid file path and code snippet to index locally.',
      entry: null,
      entries: existing,
      trainingInternetEnabled: internetOn,
    };
  }
  const target = parseGitHubRepoTarget(validated.url);
  const title = target
    ? `${target.owner}/${target.repo} (${clean.length} files)`
    : `${validated.host} (${clean.length} files)`;
  const entry = buildRepoEntryInBrowser(validated, title, clean, 'multi_file');
  const saved = saveWebWorkflowEntries([entry, ...existing.filter((e) => e.url.toLowerCase() !== entry.url.toLowerCase())]);
  return {
    status: 'indexed',
    message: `Indexed ${clean.length} source file(s) locally for ${entry.host}.`,
    entry,
    entries: saved,
    trainingInternetEnabled: internetOn,
  };
}

async function researchTopicInBrowser(rawQuery: string, rawNotes?: string): Promise<WebWorkflowActionReply> {
  const existing = loadWebWorkflowEntries();
  const internetOn = loadTrainingInternetEnabled();
  const query = rawQuery.trim().slice(0, 200);
  const notes = rawNotes?.trim() ?? '';

  if (query.length < 3) {
    return {
      status: 'idle',
      message: 'Enter a research topic (at least 3 characters) first.',
      entry: null,
      entries: existing,
      trainingInternetEnabled: internetOn,
    };
  }

  // Pasted research notes always index locally even when internet is OFF.
  if (notes.length > 0) {
    if (notes.length < 12) {
      return {
        status: 'idle',
        message: 'Paste at least 12 characters of research notes to index locally.',
        entry: null,
        entries: existing,
        trainingInternetEnabled: internetOn,
      };
    }
    const searchUrl = buildTopicResearchUrl(query) ?? `https://api.duckduckgo.com/?q=${encodeURIComponent(query)}&format=json`;
    const extracted = extractWebWorkflowEntry({ url: searchUrl, host: 'web-research' }, notes, false, 'excerpt');
    const entry: WebWorkflowEntry = {
      ...extracted,
      id: stableWorkflowId(`topic:${query.toLowerCase()}`),
      title: query.slice(0, 120),
      sourceMode: 'topic_research',
      repoWorkflow: null,
      topicQuery: query,
    };
    const saved = saveWebWorkflowEntries([entry, ...existing.filter((e) => e.id !== entry.id)]);
    return {
      status: 'indexed',
      message: `Indexed local research notes for "${query}".`,
      entry,
      entries: saved,
      trainingInternetEnabled: internetOn,
    };
  }

  // Handle conceptual / feature-list questions directly without searching GitHub or saving a random repo.
  if (isConceptualOrFeatureQuery(query)) {
    const localBreakdown = buildLocalTopicFeatureBreakdown(query);
    if (localBreakdown) {
      return {
        status: 'idle',
        message: localBreakdown,
        entry: null,
        entries: existing,
        trainingInternetEnabled: internetOn,
      };
    }
  }

  if (!internetOn) {
    return {
      status: 'offline',
      message: 'Turn on Internet for Training to research topics online, or paste notes below to index locally.',
      entry: null,
      entries: existing,
      trainingInternetEnabled: false,
    };
  }

  const allowGitHubSearch = isExplicitRepoCodeQuery(query);
  const explicitGitHub = isExplicitGitHubQuery(query);
  const searchQuery = stripTopicCommandPrefixes(query);
  const searchUrl = buildTopicResearchUrl(searchQuery);
  const githubSearchUrl = allowGitHubSearch ? buildGitHubRepoSearchUrl(searchQuery) : null;
  const wikiSummaryUrl = buildWikipediaSummaryUrl(searchQuery);
  const wikiSearchUrl = buildWikipediaSearchUrl(searchQuery);
  if (!searchUrl && !githubSearchUrl && !wikiSummaryUrl && !wikiSearchUrl) {
    return {
      status: 'blocked',
      message: 'Enter a valid research topic.',
      entry: null,
      entries: existing,
      trainingInternetEnabled: true,
    };
  }

  let sawCorsBlock = false;
  let rateLimitMsg: string | null = null;

  // 1) GitHub API search + bounded README/source file indexing FIRST when the user mentions
  // github (e.g. "Go to GitHub and research about ai models and workflow") or explicitly asks
  // for a repo/code/library/implementation.
  if ((explicitGitHub || allowGitHubSearch) && githubSearchUrl) {
    if (!loadTrainingInternetEnabled()) {
      return {
        status: 'offline',
        message: 'Turn on Internet for Training to research topics online, or paste notes below to index locally.',
        entry: null,
        entries: existing,
        trainingInternetEnabled: false,
      };
    }
    const ghSearchRes = await fetchBoundedTextWithStatus(
      githubSearchUrl,
      MAX_WEB_FETCH_BYTES,
      RESEARCH_TIMEOUT_MS,
    );
    if (!ghSearchRes.ok) {
      if (ghSearchRes.status === 'rate_limited') rateLimitMsg = ghSearchRes.message;
      else if (ghSearchRes.status === 'cors_blocked' || ghSearchRes.status === 'offline') sawCorsBlock = true;
    } else {
      const repos = extractGitHubRepoTargetsFromSearch(ghSearchRes.text, 3, searchQuery);
      for (const repo of repos) {
        if (!loadTrainingInternetEnabled()) {
          return {
            status: 'offline',
            message: 'Turn on Internet for Training to research topics online, or paste notes below to index locally.',
            entry: null,
            entries: existing,
            trainingInternetEnabled: false,
          };
        }
        const validatedRepo = validatePublicHttpsUrl(repo.htmlUrl);
        if ('error' in validatedRepo) continue;
        const repoReply = await fetchGitHubRepoInBrowser(validatedRepo, existing);
        if (repoReply?.status === 'rate_limited') {
          rateLimitMsg = repoReply.message;
          break;
        }
        const analyzedCount = repoReply?.entry?.repoWorkflow?.filesAnalyzed ?? 0;
        // Reject single-file noise and low-relevance entries.
        if (repoReply?.status === 'indexed' && repoReply.entry && analyzedCount >= 2) {
          const enriched: WebWorkflowEntry = {
            ...repoReply.entry,
            sourceMode: 'topic_research',
            topicQuery: searchQuery,
          };
          const saved = saveWebWorkflowEntries([
            enriched,
            ...existing.filter((e) => e.id !== enriched.id && e.url.toLowerCase() !== enriched.url.toLowerCase()),
          ]);
          return {
            status: 'indexed',
            message: `Indexed ${analyzedCount} source file(s) from ${repo.fullName} for "${searchQuery}".`,
            entry: enriched,
            entries: saved,
            trainingInternetEnabled: loadTrainingInternetEnabled(),
          };
        }
        if (repoReply?.status === 'cors_blocked' || repoReply?.status === 'offline') {
          sawCorsBlock = true;
        }
      }
    }
  }

  // 2) CORS-friendly Wikipedia REST summary / Wikipedia search / DuckDuckGo summary
  // with short timeout and strict relevance + quality gate (never calls google.com/search).
  const fallbackSources: Array<{
    url: string | null;
    label: string;
    distill: (url: string, body: string) => WebWorkflowEntry | null;
  }> = [
    {
      url: wikiSummaryUrl,
      label: 'Wikipedia summary',
      distill: (u, body) => distillWikipediaSummaryToEntry(searchQuery, u, body),
    },
    {
      url: wikiSearchUrl,
      label: 'Wikipedia',
      distill: (u, body) => distillWikipediaSearchToEntry(searchQuery, u, body),
    },
    {
      url: searchUrl,
      label: 'web summary API',
      distill: (u, body) => distillSearchJsonToEntry(searchQuery, u, body),
    },
  ];

  for (const src of fallbackSources) {
    if (!src.url) continue;
    if (!loadTrainingInternetEnabled()) {
      return {
        status: 'offline',
        message: 'Turn on Internet for Training to research topics online, or paste notes below to index locally.',
        entry: null,
        entries: existing,
        trainingInternetEnabled: false,
      };
    }
    const res = await fetchBoundedTextWithStatus(
      src.url,
      MAX_WEB_FETCH_BYTES,
      RESEARCH_TIMEOUT_MS,
    );
    if (!res.ok) {
      if (res.status === 'rate_limited') {
        rateLimitMsg = res.message;
      } else if (res.status === 'cors_blocked' || res.status === 'offline') {
        sawCorsBlock = true;
      }
      continue;
    }
    const distilled = src.distill(src.url, res.text);
    const hasSubstantiveSignal =
      distilled !== null &&
      (distilled.summary.trim().length >= 40 || distilled.workflowSteps.length >= 2);
    const relevance = distilled
      ? scoreTopicRelevance(searchQuery, `${distilled.title} ${distilled.summary}`)
      : null;
    if (distilled && hasSubstantiveSignal && relevance?.isRelevant) {
      const saved = saveWebWorkflowEntries([distilled, ...existing.filter((e) => e.id !== distilled.id)]);
      return {
        status: 'indexed',
        message: `Indexed research notes for "${searchQuery}" via ${src.label}.`,
        entry: distilled,
        entries: saved,
        trainingInternetEnabled: loadTrainingInternetEnabled(),
      };
    }
  }

  if (rateLimitMsg && !sawCorsBlock) {
    return {
      status: 'rate_limited',
      message: rateLimitMsg,
      entry: null,
      entries: existing,
      trainingInternetEnabled: loadTrainingInternetEnabled(),
    };
  }
  return {
    status: 'cors_blocked',
    message: 'CORS / preview network blocked. Paste notes below and click Index Research Notes Locally.',
    entry: null,
    entries: existing,
    trainingInternetEnabled: loadTrainingInternetEnabled(),
  };
}

async function learnWebWorkflowInBrowser(rawUrl: string, excerpt?: string): Promise<WebWorkflowActionReply> {
  const existing = loadWebWorkflowEntries();
  const internetOn = loadTrainingInternetEnabled();
  const trimmedExcerpt = excerpt?.trim() ?? '';

  // Pasted documentation excerpts always index locally even when training internet is OFF.
  if (trimmedExcerpt.length > 0) {
    const validated = validatePublicHttpsUrl(rawUrl);
    if ('error' in validated) {
      return {
        status: 'blocked',
        message: validated.error,
        entry: null,
        entries: existing,
        trainingInternetEnabled: internetOn,
      };
    }
    if (trimmedExcerpt.length < 12) {
      return {
        status: 'idle',
        message: 'Paste at least 12 characters of documentation text to index locally.',
        entry: null,
        entries: existing,
        trainingInternetEnabled: internetOn,
      };
    }
    const looksMavenXml =
      /<(project|metadata)\b/i.test(trimmedExcerpt) &&
      /<(artifactId|dependencies|versioning)\b/i.test(trimmedExcerpt);
    const looksHtml = !looksMavenXml && /<(html|h1|h2|p)\b/i.test(trimmedExcerpt);
    const entry = looksMavenXml
      ? extractMavenXmlSummary(validated.url, validated.host, trimmedExcerpt, 'excerpt')
      : extractWebWorkflowEntry(validated, trimmedExcerpt, looksHtml, 'excerpt');
    const saved = saveWebWorkflowEntries([entry, ...existing.filter((e) => e.url.toLowerCase() !== entry.url.toLowerCase())]);
    return {
      status: 'indexed',
      message: `Indexed pasted documentation excerpt for ${entry.host}.`,
      entry,
      entries: saved,
      trainingInternetEnabled: internetOn,
    };
  }

  // Hard offline-first gate: never touch fetch when trainingInternetEnabled is false.
  if (!internetOn) {
    return {
      status: 'offline',
      message: 'Turn on Internet for Training to fetch web links, or paste text below to index locally.',
      entry: null,
      entries: existing,
      trainingInternetEnabled: false,
    };
  }

  const validated = validatePublicHttpsUrl(rawUrl);
  if ('error' in validated) {
    return {
      status: 'blocked',
      message: validated.error,
      entry: null,
      entries: existing,
      trainingInternetEnabled: true,
    };
  }

  // Try GitHub source-code tree discovery first for repo/tree/code-blob URLs.
  const ghResult = await fetchGitHubRepoInBrowser(validated, existing);
  if (ghResult !== null) {
    return ghResult;
  }

  const candidates = normalizeDocSourceUrls(validated.url);
  if (candidates.length === 0) {
    return {
      status: 'blocked',
      message: 'Only public https:// documentation URLs are allowed.',
      entry: null,
      entries: existing,
      trainingInternetEnabled: true,
    };
  }

  let lastStatus: number | null = null;
  let lastWasBlocked = false;

  for (const candidate of candidates) {
    // Re-check training internet gate immediately before every outbound fetch.
    if (!loadTrainingInternetEnabled()) {
      return {
        status: 'offline',
        message: 'Turn on Internet for Training to fetch web links, or paste text below to index locally.',
        entry: null,
        entries: existing,
        trainingInternetEnabled: false,
      };
    }

    const candidateCheck = validatePublicHttpsUrl(candidate.url);
    if ('error' in candidateCheck) {
      lastWasBlocked = true;
      continue;
    }

    const controller = new AbortController();
    const timer = window.setTimeout(() => controller.abort(), WEB_FETCH_TIMEOUT_MS);
    try {
      const response = await fetch(candidateCheck.url, {
        method: 'GET',
        mode: 'cors',
        credentials: 'omit',
        redirect: 'error',
        signal: controller.signal,
      });
      if (!response.ok) {
        lastStatus = response.status;
        continue;
      }
      const contentLengthHeader = response.headers.get('content-length');
      if (contentLengthHeader) {
        const declaredBytes = Number.parseInt(contentLengthHeader, 10);
        if (Number.isFinite(declaredBytes) && declaredBytes > MAX_WEB_FETCH_BYTES * 2) {
          continue;
        }
      }

      const contentType = (response.headers.get('content-type') ?? '').toLowerCase();
      const rawText = (await response.text()).slice(0, MAX_WEB_FETCH_BYTES);
      if (!rawText.trim()) continue;

      let entry: WebWorkflowEntry;
      if (candidate.kind === 'maven_xml') {
        entry = extractMavenXmlSummary(validated.url, validated.host, rawText, 'web');
      } else if (candidate.kind === 'base64_text') {
        const decoded = safeDecodeBase64Text(rawText, MAX_WEB_FETCH_BYTES);
        if (decoded !== null) {
          entry = extractWebWorkflowEntry(validated, decoded, false, 'web');
        } else if (!rawText.includes('\0')) {
          entry = extractWebWorkflowEntry(validated, rawText, false, 'web');
        } else {
          continue;
        }
      } else {
        const isHtml = contentType.includes('html') || (!contentType.includes('text/plain') && !contentType.includes('markdown'));
        entry = extractWebWorkflowEntry(validated, rawText, isHtml, 'web');
      }

      const saved = saveWebWorkflowEntries([entry, ...existing.filter((e) => e.url.toLowerCase() !== entry.url.toLowerCase())]);
      return {
        status: 'indexed',
        message: `Indexed workflow from ${entry.host}.`,
        entry,
        entries: saved,
        trainingInternetEnabled: true,
      };
    } catch {
      // Try next fallback candidate (e.g., master README or Google Maven)
    } finally {
      window.clearTimeout(timer);
    }
  }

  if (lastWasBlocked && lastStatus === null) {
    return {
      status: 'blocked',
      message: 'Normalized documentation URL was blocked by local host safety rules.',
      entry: null,
      entries: existing,
      trainingInternetEnabled: true,
    };
  }

  return {
    status: 'offline',
    message: 'Offline / CORS blocked. Paste a documentation excerpt below to index it locally.',
    entry: null,
    entries: existing,
    trainingInternetEnabled: true,
  };
}

function removeWebWorkflowInBrowser(rawUrl: string): WebWorkflowActionReply {
  const existing = loadWebWorkflowEntries();
  const next = existing.filter((e) => e.url.toLowerCase() !== rawUrl.trim().toLowerCase());
  const saved = saveWebWorkflowEntries(next);
  return {
    status: 'idle',
    message: next.length < existing.length ? 'Removed learned link.' : 'Link was not found.',
    entry: null,
    entries: saved,
    trainingInternetEnabled: loadTrainingInternetEnabled(),
  };
}

interface WorkspaceFiles {
  [relativePath: string]: string;
}

interface PendingBatchState {
  revision: number;
  workspace: string;
  paths: string[];
  edits: Record<string, string>;
}

interface PersistedState {
  max_ram_mb: number;
  restricted_paths: string[];
  active_workspace_id: string;
  workspaces: WorkspaceSummary[];
  plugins: PluginSummary[];
  filesByWorkspace: Record<string, WorkspaceFiles>;
  changesByWorkspace: Record<string, Record<string, [string, string]>>;
}

function safeParseJson<T>(raw: string, fallback: T): T {
  try {
    return JSON.parse(raw) as T;
  } catch {
    return fallback;
  }
}

function buildInitialState(): PersistedState {
  const wsReg = safeParseJson<{
    active_workspace_id?: string;
    workspaces?: Array<WorkspaceSummary & { root_dir?: string }>;
  }>(workspacesRegistryRaw, {});

  const pluginsReg = safeParseJson<{ plugins?: PluginSummary[] }>(pluginsRegistryRaw, {});
  const restrictedCfg = safeParseJson<{ paths?: string[] }>(restrictedPathsRaw, {});

  const workspaces: WorkspaceSummary[] = (wsReg.workspaces ?? []).map((w) => ({
    id: w.id,
    name: w.name,
    platform: w.platform,
    default_lang: w.default_lang,
    isolated: Boolean(w.isolated),
  }));

  if (workspaces.length === 0) {
    workspaces.push({
      id: 'default_ws',
      name: 'Default Windows Bridge',
      platform: 'windows',
      default_lang: 'rust',
      isolated: true,
    });
  }

  const plugins: PluginSummary[] = (pluginsReg.plugins ?? []).map((p) => ({
    id: p.id,
    name: p.name,
    version: p.version,
    enabled: Boolean(p.enabled),
    capabilities: Array.isArray(p.capabilities) ? p.capabilities : [],
  }));

  return {
    max_ram_mb: 1024,
    restricted_paths: Array.isArray(restrictedCfg.paths) ? [...restrictedCfg.paths] : [],
    active_workspace_id: wsReg.active_workspace_id ?? workspaces[0].id,
    workspaces,
    plugins,
    filesByWorkspace: {
      default_ws: {
        'animations.index.json': defaultAnimationsRaw,
        'dirty_files.txt': defaultDirtyFilesRaw,
        'project_graph.json': defaultProjectGraphRaw,
        'restricted_paths.override.json': defaultRestrictedOverrideRaw,
      },
    },
    changesByWorkspace: {
      default_ws: {},
    },
  };
}

function loadPersistedState(): PersistedState {
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (raw) {
      const parsed = JSON.parse(raw) as Partial<PersistedState>;
      if (
        parsed &&
        typeof parsed.active_workspace_id === 'string' &&
        Array.isArray(parsed.workspaces) &&
        Array.isArray(parsed.restricted_paths) &&
        Array.isArray(parsed.plugins) &&
        parsed.filesByWorkspace &&
        typeof parsed.filesByWorkspace === 'object' &&
        parsed.changesByWorkspace &&
        typeof parsed.changesByWorkspace === 'object'
      ) {
        return parsed as PersistedState;
      }
    }
  } catch {
    // Ignore storage errors and use seeded defaults.
  }
  return buildInitialState();
}

function savePersistedState(state: PersistedState): void {
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(state));
  } catch {
    // Ignore storage quota/availability errors.
  }
}

let persisted = loadPersistedState();
let engineState: HostSnapshot['engine_state'] = 'OFF';
let usedRamMb = 0;
let pendingBatch: PendingBatchState | null = null;
let batchRevision = 0;
const cancelledRequests = new Set<number>();
const localFolderFiles = new Map<string, File>();

// =========================================================================
// Bounded Self-Learning & Self-Improvement Store (mirrors self_improvement.rs)
// Base model weights stay strictly frozen/read-only.
// =========================================================================
const LEARNED_PATTERNS_KEY = 'winengine_learned_patterns_v1';
const LEARNED_MAX_BYTES = 64 * 1024;
const LEARNED_MAX_TYPOS = 64;
const LEARNED_MAX_REJECTED = 48;
const LEARNED_MAX_HINTS = 48;
const LEARNED_QUARANTINE_THRESHOLD = 3;

interface TypoEntry {
  typo: string;
  canonical: string;
  confirmed_count: number;
  failure_count: number;
  quarantined: boolean;
}

interface RejectedIntentEntry {
  prompt_pattern: string;
  wrong_intent: string;
  preferred_intent: string;
  reject_count: number;
  quarantined: boolean;
}

interface RulebookHintEntry {
  id: string;
  scope: string;
  hint: string;
  source: string;
  score: number;
  successes: number;
  failures: number;
  quarantined: boolean;
}

interface LearnedStats {
  compile_scans: number;
  compile_clean_runs: number;
  compile_issues_seen: number;
  diffs_accepted: number;
  diffs_rejected: number;
  diff_rollbacks: number;
  baseline_regressions: number;
  quarantined_patterns: number;
}

interface LearnedPatternsState {
  schema_version: 1;
  weights_frozen: true;
  typo_corrections: TypoEntry[];
  rejected_intents: RejectedIntentEntry[];
  ranked_hints: RulebookHintEntry[];
  stats: LearnedStats;
}

const DEFAULT_SEED_TYPOS: Array<[string, string]> = [
  ['chack', 'check'],
  ['cek', 'check'],
  ['cane', 'can'],
  ['cretae', 'create'],
  ['improv', 'improve'],
  ['architecure', 'architecture'],
];

function cleanLearnedField(raw: string, maxLen: number): string {
  return raw
    .replace(/[\x00-\x1f\x7f]/g, ' ')
    .replace(/\s+/g, ' ')
    .trim()
    .slice(0, maxLen);
}

function createDefaultLearnedState(): LearnedPatternsState {
  return {
    schema_version: 1,
    weights_frozen: true,
    typo_corrections: DEFAULT_SEED_TYPOS.map(([typo, canonical]) => ({
      typo,
      canonical,
      confirmed_count: 1,
      failure_count: 0,
      quarantined: false,
    })),
    rejected_intents: [],
    ranked_hints: [],
    stats: {
      compile_scans: 0,
      compile_clean_runs: 0,
      compile_issues_seen: 0,
      diffs_accepted: 0,
      diffs_rejected: 0,
      diff_rollbacks: 0,
      baseline_regressions: 0,
      quarantined_patterns: 0,
    },
  };
}

function enforceLearnedBounds(state: LearnedPatternsState): void {
  state.schema_version = 1;
  state.weights_frozen = true;

  for (const [typo, canonical] of DEFAULT_SEED_TYPOS) {
    if (!state.typo_corrections.some((t) => t.typo.toLowerCase() === typo)) {
      state.typo_corrections.push({
        typo,
        canonical,
        confirmed_count: 1,
        failure_count: 0,
        quarantined: false,
      });
    }
  }

  state.typo_corrections = state.typo_corrections
    .map((e) => {
      const typo = cleanLearnedField(e.typo.toLowerCase(), 48);
      const canonical = cleanLearnedField(e.canonical.toLowerCase(), 48);
      const failure_count = Math.max(0, Number(e.failure_count) || 0);
      return {
        typo,
        canonical,
        confirmed_count: Math.max(0, Number(e.confirmed_count) || 0),
        failure_count,
        quarantined: Boolean(e.quarantined) || failure_count >= LEARNED_QUARANTINE_THRESHOLD || !typo || !canonical,
      };
    })
    .filter((e) => e.typo && e.canonical)
    .slice(-LEARNED_MAX_TYPOS);

  state.rejected_intents = state.rejected_intents
    .map((r) => ({
      prompt_pattern: cleanLearnedField(r.prompt_pattern.toLowerCase(), 200),
      wrong_intent: cleanLearnedField(r.wrong_intent, 64),
      preferred_intent: cleanLearnedField(r.preferred_intent, 64),
      reject_count: Math.max(1, Number(r.reject_count) || 1),
      quarantined: Boolean(r.quarantined),
    }))
    .filter((r) => r.prompt_pattern && r.wrong_intent && r.preferred_intent)
    .slice(-LEARNED_MAX_REJECTED);

  state.ranked_hints = state.ranked_hints
    .map((h) => {
      const failures = Math.max(0, Number(h.failures) || 0);
      const score = Math.max(-20, Math.min(100, Number(h.score) || 0));
      return {
        id: cleanLearnedField(h.id, 64),
        scope: cleanLearnedField(h.scope.toLowerCase(), 48) || 'workspace',
        hint: cleanLearnedField(h.hint, 200),
        source: cleanLearnedField(h.source, 32),
        score,
        successes: Math.max(0, Number(h.successes) || 0),
        failures,
        quarantined: Boolean(h.quarantined) || failures >= LEARNED_QUARANTINE_THRESHOLD || score <= -5,
      };
    })
    .filter((h) => h.id && h.hint)
    .sort((a, b) => Number(a.quarantined) - Number(b.quarantined) || b.score - a.score || b.successes - a.successes)
    .slice(0, LEARNED_MAX_HINTS);
}

function loadLearnedState(): LearnedPatternsState {
  try {
    const raw = window.localStorage.getItem(LEARNED_PATTERNS_KEY);
    if (!raw) return createDefaultLearnedState();
    if (raw.length > LEARNED_MAX_BYTES) {
      const clean = createDefaultLearnedState();
      clean.stats.quarantined_patterns += 1;
      saveLearnedState(clean);
      return clean;
    }
    const parsed = JSON.parse(raw) as Partial<LearnedPatternsState>;
    if (!parsed || parsed.weights_frozen !== true || !Array.isArray(parsed.typo_corrections)) {
      const clean = createDefaultLearnedState();
      clean.stats.quarantined_patterns += 1;
      saveLearnedState(clean);
      return clean;
    }
    const state: LearnedPatternsState = {
      schema_version: 1,
      weights_frozen: true,
      typo_corrections: parsed.typo_corrections,
      rejected_intents: Array.isArray(parsed.rejected_intents) ? parsed.rejected_intents : [],
      ranked_hints: Array.isArray(parsed.ranked_hints) ? parsed.ranked_hints : [],
      stats: {
        compile_scans: Math.max(0, Number(parsed.stats?.compile_scans) || 0),
        compile_clean_runs: Math.max(0, Number(parsed.stats?.compile_clean_runs) || 0),
        compile_issues_seen: Math.max(0, Number(parsed.stats?.compile_issues_seen) || 0),
        diffs_accepted: Math.max(0, Number(parsed.stats?.diffs_accepted) || 0),
        diffs_rejected: Math.max(0, Number(parsed.stats?.diffs_rejected) || 0),
        diff_rollbacks: Math.max(0, Number(parsed.stats?.diff_rollbacks) || 0),
        baseline_regressions: Math.max(0, Number(parsed.stats?.baseline_regressions) || 0),
        quarantined_patterns: Math.max(0, Number(parsed.stats?.quarantined_patterns) || 0),
      },
    };
    enforceLearnedBounds(state);
    return state;
  } catch {
    const clean = createDefaultLearnedState();
    clean.stats.quarantined_patterns += 1;
    return clean;
  }
}

function saveLearnedState(state: LearnedPatternsState): void {
  try {
    enforceLearnedBounds(state);
    const encoded = JSON.stringify(state);
    if (encoded.length <= LEARNED_MAX_BYTES) {
      window.localStorage.setItem(LEARNED_PATTERNS_KEY, encoded);
    }
  } catch {
    // Ignore browser storage quota/availability errors.
  }
}

let learnedState = loadLearnedState();

function applyLearnedTypos(prompt: string): string {
  const trimmed = prompt.trim();
  if (!trimmed || trimmed.startsWith('/')) return trimmed;
  const active = learnedState.typo_corrections.filter((t) => !t.quarantined);
  if (active.length === 0) return trimmed;
  return trimmed
    .split(/\s+/)
    .map((token) => {
      if (
        token.includes('/') ||
        token.includes('\\') ||
        token.includes('.') ||
        token.startsWith('"') ||
        token.startsWith("'") ||
        token.startsWith('`')
      ) {
        return token;
      }
      const match = /^([^a-zA-Z0-9]*)([a-zA-Z0-9]+)([^a-zA-Z0-9]*)$/.exec(token);
      if (!match) return token;
      const [, prefix, core, suffix] = match;
      const found = active.find((t) => t.typo === core.toLowerCase());
      return found ? `${prefix}${found.canonical}${suffix}` : token;
    })
    .join(' ');
}

function upsertLearnedHint(id: string, scope: string, hint: string, source: string, succeeded: boolean): void {
  const cleanId = cleanLearnedField(id, 64);
  const cleanScope = cleanLearnedField(scope.toLowerCase(), 48) || 'workspace';
  const cleanHint = cleanLearnedField(hint, 200);
  if (!cleanId || !cleanHint) return;
  const existing = learnedState.ranked_hints.find((h) => h.id === cleanId);
  if (existing) {
    existing.hint = cleanHint;
    existing.source = cleanLearnedField(source, 32);
    if (succeeded) {
      existing.successes += 1;
      existing.score = Math.min(100, existing.score + 2);
    } else {
      existing.failures += 1;
      existing.score = Math.max(-20, existing.score - 3);
      if ((existing.failures >= LEARNED_QUARANTINE_THRESHOLD || existing.score <= -5) && !existing.quarantined) {
        existing.quarantined = true;
        learnedState.stats.quarantined_patterns += 1;
      }
    }
  } else {
    learnedState.ranked_hints.push({
      id: cleanId,
      scope: cleanScope,
      hint: cleanHint,
      source: cleanLearnedField(source, 32),
      score: succeeded ? 2 : -1,
      successes: succeeded ? 1 : 0,
      failures: succeeded ? 0 : 1,
      quarantined: false,
    });
  }
  saveLearnedState(learnedState);
}

function getLearnedSummary(): SelfLearningSummary {
  const active_typo_rules = learnedState.typo_corrections.filter((t) => !t.quarantined).length;
  const active_rejected_guards = learnedState.rejected_intents.filter((r) => !r.quarantined).length;
  const active_hints = learnedState.ranked_hints.filter((h) => !h.quarantined).length;
  const quarantined_items =
    learnedState.stats.quarantined_patterns +
    learnedState.typo_corrections.filter((t) => t.quarantined).length +
    learnedState.ranked_hints.filter((h) => h.quarantined).length;
  return {
    weights_frozen: true,
    active_typo_rules,
    active_rejected_guards,
    active_hints,
    quarantined_items,
    compile_scans: learnedState.stats.compile_scans,
    diffs_accepted: learnedState.stats.diffs_accepted,
    diffs_rejected: learnedState.stats.diffs_rejected,
    diff_rollbacks: learnedState.stats.diff_rollbacks,
    baseline_regressions: learnedState.stats.baseline_regressions,
  };
}

function recordTypoCorrectionInternal(typo: string, canonical: string, confirmed: boolean): SelfLearningSummary {
  const t = cleanLearnedField(typo.toLowerCase(), 48);
  const c = cleanLearnedField(canonical.toLowerCase(), 48);
  if (t && c && t !== c) {
    const existing = learnedState.typo_corrections.find((e) => e.typo === t);
    if (existing) {
      if (confirmed) {
        existing.canonical = c;
        existing.confirmed_count += 1;
        if (existing.failure_count > 0) existing.failure_count -= 1;
      } else {
        existing.failure_count += 1;
        if (existing.failure_count >= LEARNED_QUARANTINE_THRESHOLD && !existing.quarantined) {
          existing.quarantined = true;
          learnedState.stats.quarantined_patterns += 1;
        }
      }
    } else {
      learnedState.typo_corrections.push({
        typo: t,
        canonical: c,
        confirmed_count: confirmed ? 1 : 0,
        failure_count: confirmed ? 0 : 1,
        quarantined: false,
      });
    }
    saveLearnedState(learnedState);
  }
  return getLearnedSummary();
}

function recordRejectedIntentInternal(
  promptPattern: string,
  wrongIntent: string,
  preferredIntent: string,
): SelfLearningSummary {
  const pat = cleanLearnedField(promptPattern.toLowerCase(), 200);
  const wrong = cleanLearnedField(wrongIntent, 64);
  const preferred = cleanLearnedField(preferredIntent, 64);
  if (pat && wrong && preferred) {
    const existing = learnedState.rejected_intents.find(
      (r) => r.prompt_pattern === pat && r.wrong_intent === wrong,
    );
    if (existing) {
      existing.preferred_intent = preferred;
      existing.reject_count += 1;
    } else {
      learnedState.rejected_intents.push({
        prompt_pattern: pat,
        wrong_intent: wrong,
        preferred_intent: preferred,
        reject_count: 1,
        quarantined: false,
      });
    }
    saveLearnedState(learnedState);
  }
  return getLearnedSummary();
}

function recordCompileFeedbackInternal(report: ProjectScanReport, topArea?: string): void {
  learnedState.stats.compile_scans += 1;
  const total = report.errors.length + report.unresolved.length;
  const scope = topArea || 'workspace';
  if (total === 0) {
    learnedState.stats.compile_clean_runs += 1;
    if (report.scannedFiles > 0) {
      upsertLearnedHint(
        `compile:${scope}`,
        scope,
        `Verify changes across ${scope} with Compile diagnostics (${report.scannedFiles} files clean).`,
        'compile_scan',
        true,
      );
      return;
    }
  } else {
    learnedState.stats.compile_issues_seen += total;
    upsertLearnedHint(
      `compile:${scope}`,
      scope,
      `Check ${scope} imports, syntax delimiters, and unresolved module declarations before editing.`,
      'compile_scan',
      false,
    );
    return;
  }
  saveLearnedState(learnedState);
}

function recordDiffDecisionInternal(decision: DiffFeedbackDecision, scope: string): SelfLearningSummary {
  const area = scope.trim() || 'workspace';
  if (decision === 'accepted') {
    learnedState.stats.diffs_accepted += 1;
    upsertLearnedHint(
      `diff:${area}`,
      area,
      `Small scoped edits in ${area} verified with Diff Review passed review cleanly.`,
      'diff_accept',
      true,
    );
  } else if (decision === 'rejected') {
    learnedState.stats.diffs_rejected += 1;
    upsertLearnedHint(
      `diff:${area}`,
      area,
      `Prefer plan-first confirmation before staging multi-line edits in ${area}.`,
      'diff_reject',
      false,
    );
  } else {
    learnedState.stats.diff_rollbacks += 1;
    upsertLearnedHint(
      `diff:${area}`,
      area,
      `Run Compile diagnostics immediately after edits in ${area} because prior changes were rolled back.`,
      'diff_rollback',
      false,
    );
  }
  return getLearnedSummary();
}

function recordBaselineRegressionInternal(metricName: string, detailNote: string): SelfLearningSummary {
  learnedState.stats.baseline_regressions += 1;
  const cleanMetric = cleanLearnedField(metricName, 40) || 'runtime';
  upsertLearnedHint(
    `baseline:${cleanMetric}`,
    'baseline',
    `Watch ${cleanMetric}: ${cleanLearnedField(detailNote, 140)}`,
    'baseline_regression',
    false,
  );
  return getLearnedSummary();
}

function formatSelfLearningStatus(locale: ReplyLocale): string {
  const s = getLearnedSummary();
  const topHints = learnedState.ranked_hints
    .filter((h) => !h.quarantined)
    .sort((a, b) => b.score - a.score || b.successes - a.successes)
    .slice(0, 2)
    .map((h) => h.hint);
  const hintLine = topHints.length > 0 ? topHints.join(' ') : null;

  if (locale === 'hindi') {
    const out = [
      'सेल्फ़-लर्निंग और सुधार लूप (बेस मॉडल वेट्स पूरी तरह फ़्रीज़/रीड-ओनली हैं — बाइनरी वेट्स में कोई बदलाव नहीं होता):',
      `- इरादा और टाइपो स्मृति: \`chack -> check\`, \`cane -> can\` जैसे सुधारे गए पैटर्न और अस्वीकृत इरादे लोकल ROM कैश (\`learned_patterns.json\`) में सीमित आकार में सहेजे जाते हैं (सक्रिय नियम: ${s.active_typo_rules}, अस्वीकृति गार्ड: ${s.active_rejected_guards})।`,
      `- परिणाम व समीक्षा फ़ीडबैक: Compile स्कैन (${s.compile_scans} स्कैन), Diff Review निर्णय (${s.diffs_accepted} स्वीकृत, ${s.diffs_rejected} रद्द/अस्वीकृत, ${s.diff_rollbacks} रोलबैक) और बेसलाइन रिग्रेशन (${s.baseline_regressions}) रैंक्ड नियम-संकेत अपडेट करते हैं (सक्रिय संकेत: ${s.active_hints})।`,
      `- सत्यापन और क्वारंटीन गेट: हर सीखा हुआ पैटर्न सीमा व अखंडता जाँच से गुजरता है; बार-बार विफल होने वाले नियम लूप करने के बजाय अपने-आप डिमोट या क्वारंटीन (${s.quarantined_items}) कर दिए जाते हैं।`,
    ];
    if (hintLine) out.push(`- शीर्ष सक्रिय संकेत: ${hintLine}`);
    return out.join('\n');
  }
  if (locale === 'hinglish') {
    const out = [
      'Self-learning aur improvement loop (quantized base weights strictly frozen/read-only hain — binary model files kabhi mutate nahi hoti):',
      `- Intent aur typo memory: confirmed fixes jaise \`chack -> check\`, \`cane -> can\`, aur rejected false-positive intents bounded local ROM cache (\`learned_patterns.json\`) mein save hote hain (active typo rules: ${s.active_typo_rules}, rejected-intent guards: ${s.active_rejected_guards}).`,
      `- Outcome aur review feedback: Compile scan results (${s.compile_scans} runs), Diff Review decisions (${s.diffs_accepted} accepted, ${s.diffs_rejected} rejected, ${s.diff_rollbacks} rolled back), aur baseline regressions (${s.baseline_regressions}) local routing/rulebook hints ko rank karte hain (active hints: ${s.active_hints}).`,
      `- Provenance aur quarantine gate: har learned note integrity/bounds check pass karta hai; baar-baar fail hone wale patterns loop karne ke bajay demote ya quarantine (${s.quarantined_items}) ho jaate hain.`,
    ];
    if (hintLine) out.push(`- Top ranked hint: ${hintLine}`);
    return out.join('\n');
  }
  const out = [
    'Self-Learning & Improvement Loop (quantized base model weights stay strictly frozen and read-only — binary weights are never modified):',
    `- Intent & Typo Memory: Confirmed corrections (such as \`chack -> check\`, \`cane -> can\`) and rejected false-positive intents are stored in bounded local ROM cache (\`learned_patterns.json\`; ${s.active_typo_rules} active typo rule${s.active_typo_rules === 1 ? '' : 's'}, ${s.active_rejected_guards} rejected-intent guard${s.active_rejected_guards === 1 ? '' : 's'}).`,
    `- Outcome & Review Feedback: Compile diagnostics (${s.compile_scans} scan${s.compile_scans === 1 ? '' : 's'}), Diff Review accept/reject/rollback decisions (${s.diffs_accepted} accepted, ${s.diffs_rejected} rejected, ${s.diff_rollbacks} rolled back), and baseline regressions (${s.baseline_regressions}) update ranked local routing and rulebook hints (${s.active_hints} active hint${s.active_hints === 1 ? '' : 's'}).`,
    `- Provenance & Quarantine Gate: Stored hints and patterns pass local integrity and size checks, and patterns with repeated failures are automatically demoted or quarantined (${s.quarantined_items}) instead of looping.`,
  ];
  if (hintLine) out.push(`- Top active hint: ${hintLine}`);
  return out.join('\n');
}

function normalizeKey(input: string): string {
  let s = input.trim().replaceAll('\\', '/');
  while (s.includes('//')) s = s.replaceAll('//', '/');
  if (s.length > 1) s = s.replace(/\/+$/, '');
  return s.toLowerCase();
}

function resolveCanonical(target: string): string {
  const trimmed = target.trim().replaceAll('\\', '/');
  const isWindowsAbs = /^[a-zA-Z]:\//.test(trimmed);
  const isPosixAbs = trimmed.startsWith('/');
  const baseParts = isWindowsAbs || isPosixAbs ? [] : ['workspace_root'];
  const segments = trimmed.split('/').filter((seg) => seg.length > 0 && seg !== '.');
  const stack = [...baseParts];
  for (const seg of segments) {
    if (seg === '..') {
      if (stack.length > (isWindowsAbs ? 1 : 0)) stack.pop();
    } else {
      stack.push(seg);
    }
  }
  if (isPosixAbs) return `/${stack.join('/')}`;
  return stack.join('/');
}

function checkPathAllowed(target: string): boolean {
  const trimmed = target.trim();
  if (!trimmed || trimmed.includes('\0')) return false;
  const canonicalKey = normalizeKey(resolveCanonical(trimmed));
  const rawKey = normalizeKey(trimmed);

  for (const rule of persisted.restricted_paths) {
    const ruleCanonKey = normalizeKey(resolveCanonical(rule));
    const ruleRawKey = normalizeKey(rule);
    if (
      canonicalKey === ruleCanonKey ||
      canonicalKey.startsWith(`${ruleCanonKey}/`) ||
      rawKey === ruleRawKey ||
      rawKey.startsWith(`${ruleRawKey}/`)
    ) {
      return false;
    }
  }
  return true;
}

function activeWorkspace(): WorkspaceSummary {
  return (
    persisted.workspaces.find((w) => w.id === persisted.active_workspace_id) ??
    persisted.workspaces[0]
  );
}

function activeChanges(): Record<string, [string, string]> {
  const wsId = activeWorkspace().id;
  if (!persisted.changesByWorkspace[wsId]) {
    persisted.changesByWorkspace[wsId] = {};
  }
  return persisted.changesByWorkspace[wsId];
}

function activeFiles(): WorkspaceFiles {
  const wsId = activeWorkspace().id;
  if (!persisted.filesByWorkspace[wsId]) {
    persisted.filesByWorkspace[wsId] = {};
  }
  return persisted.filesByWorkspace[wsId];
}

function getSnapshot(): HostSnapshot {
  const changes = activeChanges();
  return {
    engine_state: engineState,
    max_ram_mb: persisted.max_ram_mb,
    used_ram_mb: usedRamMb,
    restricted_paths: [...persisted.restricted_paths],
    active_workspace_id: activeWorkspace().id,
    dirty_count: Object.keys(changes).length,
    workspaces: persisted.workspaces.map((w) => ({ ...w })),
    plugins: persisted.plugins.map((p) => ({ ...p, capabilities: [...p.capabilities] })),
  };
}

function buildLineDiff(beforeText: string, afterText: string): { additions: number; deletions: number; lines: DiffLine[] } {
  const a = beforeText.replace(/\r\n/g, '\n').split('\n').slice(0, 400);
  const b = afterText.replace(/\r\n/g, '\n').split('\n').slice(0, 400);
  const m = a.length;
  const n = b.length;
  const dp: number[][] = Array.from({ length: m + 1 }, () => new Array<number>(n + 1).fill(0));
  for (let i = m - 1; i >= 0; i--) {
    for (let j = n - 1; j >= 0; j--) {
      dp[i][j] = a[i] === b[j] ? 1 + dp[i + 1][j + 1] : Math.max(dp[i + 1][j], dp[i][j + 1]);
    }
  }
  const lines: DiffLine[] = [];
  let i = 0;
  let j = 0;
  let additions = 0;
  let deletions = 0;
  while (i < m && j < n) {
    if (a[i] === b[j]) {
      lines.push({ kind: 'context', old_line: i + 1, new_line: j + 1, text: a[i] });
      i++;
      j++;
    } else if (dp[i + 1][j] >= dp[i][j + 1]) {
      lines.push({ kind: 'removed', old_line: i + 1, new_line: null, text: a[i] });
      deletions++;
      i++;
    } else {
      lines.push({ kind: 'added', old_line: null, new_line: j + 1, text: b[j] });
      additions++;
      j++;
    }
  }
  while (i < m) {
    lines.push({ kind: 'removed', old_line: i + 1, new_line: null, text: a[i] });
    deletions++;
    i++;
  }
  while (j < n) {
    lines.push({ kind: 'added', old_line: null, new_line: j + 1, text: b[j] });
    additions++;
    j++;
  }
  return { additions, deletions, lines };
}

function buildDiffReply(): { ok: boolean; diffs: FileDiff[]; dirty_count: number } {
  const changes = activeChanges();
  const diffs: FileDiff[] = Object.entries(changes).map(([path, [before, after]]) => {
    const computed = buildLineDiff(before, after);
    return {
      relative_path: path,
      created_at: new Date().toISOString(),
      additions: computed.additions,
      deletions: computed.deletions,
      lines: computed.lines,
    };
  });
  return { ok: true, diffs, dirty_count: diffs.length };
}

function buildWorkspaceTree(): FileTreeNode[] {
  const wsId = activeWorkspace().id;
  const prefix = `local_paths/workspaces/${wsId}`;
  const files = activeFiles();

  interface DirBucket {
    dirs: Map<string, DirBucket>;
    files: Array<{ name: string; path: string }>;
  }
  const rootBucket: DirBucket = { dirs: new Map(), files: [] };

  for (const relPath of Object.keys(files).sort()) {
    const fullPath = `${prefix}/${relPath}`;
    if (!checkPathAllowed(fullPath)) continue;
    const parts = relPath.split('/').filter(Boolean);
    if (parts.length === 0) continue;
    let cursor = rootBucket;
    for (let i = 0; i < parts.length - 1; i++) {
      const dirName = parts[i];
      let next = cursor.dirs.get(dirName);
      if (!next) {
        next = { dirs: new Map(), files: [] };
        cursor.dirs.set(dirName, next);
      }
      cursor = next;
    }
    cursor.files.push({ name: parts[parts.length - 1], path: fullPath });
  }

  const toNodes = (bucket: DirBucket, base: string): FileTreeNode[] => {
    const dirNodes: FileTreeNode[] = Array.from(bucket.dirs.entries())
      .sort(([a], [b]) => a.localeCompare(b))
      .map(([name, child]) => {
        const path = `${base}/${name}`;
        return { name, path, type: 'dir', children: toNodes(child, path) };
      });
    const fileNodes: FileTreeNode[] = bucket.files
      .sort((a, b) => a.name.localeCompare(b.name))
      .map((f) => ({ name: f.name, path: f.path, type: 'file', children: [] }));
    return [...dirNodes, ...fileNodes];
  };

  return [{ name: wsId, path: prefix, type: 'dir', children: toNodes(rootBucket, prefix) }];
}

function stripWorkspacePrefix(path: string): string | null {
  const wsId = activeWorkspace().id;
  const prefix = `local_paths/workspaces/${wsId}/`;
  if (!path.startsWith(prefix)) return null;
  const rel = path.slice(prefix.length);
  if (!rel || rel.includes('..') || rel.startsWith('/')) return null;
  if (!checkPathAllowed(path)) return null;
  return rel;
}

function validId(id: string): boolean {
  return /^[a-z0-9_-]{1,64}$/.test(id);
}

function handleWorkspaceAction(action: Record<string, unknown>): unknown {
  const op = String(action.op ?? '');
  const ws = activeWorkspace();
  const files = activeFiles();
  const changes = activeChanges();

  switch (op) {
    case 'tree':
      return { ok: true, tree: buildWorkspaceTree() };

    case 'read': {
      const path = String(action.path ?? '');
      const rel = stripWorkspacePrefix(path);
      if (!rel || !(rel in files)) {
        return { ok: false, error: 'This workspace file is restricted or unavailable.' };
      }
      return { ok: true, content: files[rel], editable: true };
    }

    case 'save': {
      const path = String(action.path ?? '');
      const expected = String(action.expected ?? '');
      const content = String(action.content ?? '');
      const rel = stripWorkspacePrefix(path);
      if (!rel || !(rel in files) || content.length > MAX_FILE_BYTES || content.includes('\0')) {
        throw new Error('Save is unavailable for this file right now.');
      }
      if (files[rel] !== expected) {
        throw new Error('The file changed or could not be saved.');
      }
      if (expected !== content) {
        files[rel] = content;
        if (changes[path]) {
          changes[path] = [changes[path][0], content];
        } else {
          changes[path] = [expected, content];
        }
        savePersistedState(persisted);
      }
      return { ...buildDiffReply(), snapshot: getSnapshot() };
    }

    case 'diffs':
      return buildDiffReply();

    case 'rollback': {
      const path = String(action.path ?? '');
      const rel = stripWorkspacePrefix(path);
      const entry = changes[path];
      if (!rel || !entry) {
        throw new Error('No recent save is available to restore.');
      }
      if (entry[0] === '') {
        delete files[rel];
      } else {
        files[rel] = entry[0];
      }
      delete changes[path];
      savePersistedState(persisted);
      recordDiffDecisionInternal('rolled_back', ws.id);
      return { ...buildDiffReply(), snapshot: getSnapshot() };
    }

    case 'export': {
      let redacted = 0;
      const included_files = Object.entries(files).map(([rel, content]) => {
        if (/api[_-]?key|secret|token|password/i.test(content)) redacted++;
        return {
          relative_path: `local_paths/workspaces/${ws.id}/${rel}`,
          bytes: new TextEncoder().encode(content).length,
        };
      });
      const manifest: ExportManifest = {
        workspace_id: ws.id,
        generated_at: new Date().toISOString(),
        included_files,
        excluded_count: persisted.restricted_paths.length,
        redacted_entries: redacted,
      };
      return { ok: true, manifest, snapshot: getSnapshot() };
    }

    case 'probe': {
      const path = String(action.path ?? '');
      return { allowed: checkPathAllowed(path) };
    }

    case 'add_restricted': {
      const entry = String(action.path ?? '').trim();
      if (!entry || entry.length > 1024) {
        throw new Error('This restriction cannot be changed right now.');
      }
      const key = normalizeKey(entry);
      const canon = normalizeKey(resolveCanonical(entry));
      if (
        canon.endsWith('local_paths/restricted_paths.json') ||
        canon.endsWith('local_paths/workspaces/workspaces_registry.json') ||
        canon === normalizeKey(resolveCanonical('local_paths'))
      ) {
        throw new Error('This rule would prevent access to workspace settings.');
      }
      if (!persisted.restricted_paths.some((p) => normalizeKey(p) === key)) {
        persisted.restricted_paths.push(entry);
        savePersistedState(persisted);
      }
      return { ok: true, snapshot: getSnapshot() };
    }

    case 'remove_restricted': {
      const entry = String(action.path ?? '').trim();
      const key = normalizeKey(entry);
      persisted.restricted_paths = persisted.restricted_paths.filter((p) => normalizeKey(p) !== key);
      savePersistedState(persisted);
      return { ok: true, snapshot: getSnapshot() };
    }

    case 'create': {
      const id = String(action.id ?? '').trim();
      const name = String(action.name ?? '').trim();
      const platform = String(action.platform ?? '').trim();
      const lang = String(action.lang ?? '').trim();
      if (
        !validId(id) ||
        !name ||
        name.length > 96 ||
        !['windows', 'android', 'web'].includes(platform) ||
        !validId(lang) ||
        persisted.workspaces.some((w) => w.id === id)
      ) {
        throw new Error('Check the workspace settings and try again.');
      }
      persisted.workspaces.push({ id, name, platform, default_lang: lang, isolated: true });
      persisted.filesByWorkspace[id] = {
        'animations.index.json': '{ "entries": [] }\n',
        'dirty_files.txt': '# Workspace dirty files\n',
        'project_graph.json': '{ "nodes": [] }\n',
        'restricted_paths.override.json': '{\n  "mode": "extend_global_only",\n  "additional_restricted_paths": []\n}\n',
      };
      persisted.changesByWorkspace[id] = {};
      savePersistedState(persisted);
      return { ok: true, snapshot: getSnapshot() };
    }

    case 'switch': {
      const id = String(action.id ?? '');
      if (Object.keys(changes).length > 0) {
        throw new Error('Review or roll back pending changes before switching workspaces.');
      }
      if (pendingBatch) {
        throw new Error('Review or cancel the pending batch before switching workspaces.');
      }
      if (!persisted.workspaces.some((w) => w.id === id)) {
        throw new Error('Workspace not found.');
      }
      persisted.active_workspace_id = id;
      localFolderFiles.clear();
      savePersistedState(persisted);
      return { ok: true, snapshot: getSnapshot() };
    }

    case 'promote': {
      const id = String(action.id ?? '');
      const lang = String(action.lang ?? '');
      const confirmed = Boolean(action.confirmed);
      if (!confirmed || !persisted.workspaces.some((w) => w.id === id && w.default_lang === lang)) {
        throw new Error('Workspace promotion requires confirmation.');
      }
      return { ok: true, snapshot: getSnapshot() };
    }

    case 'toggle_plugin': {
      const id = String(action.id ?? '');
      const enabled = Boolean(action.enabled);
      const plugin = persisted.plugins.find((p) => p.id === id);
      if (!plugin) throw new Error('Plugin not found.');
      plugin.enabled = enabled;
      savePersistedState(persisted);
      return { ok: true, snapshot: getSnapshot() };
    }

    default:
      throw new Error('Unsupported workspace action.');
  }
}

function handleSetEnginePower(action: string): { ok: boolean; message?: string; snapshot: HostSnapshot } {
  let ok = false;
  let message: string | undefined;

  if (action === 'OFF' || action === 'SHUTDOWN') {
    engineState = 'OFF';
    usedRamMb = 0;
    pendingBatch = null;
    if (postCorrectionTimer !== null && typeof window !== 'undefined') {
      window.clearTimeout(postCorrectionTimer);
      postCorrectionTimer = null;
    }
    ok = true;
  } else if (action === 'PAUSE') {
    if (engineState === 'RUNNING') {
      engineState = 'PAUSED';
      if (postCorrectionTimer !== null && typeof window !== 'undefined') {
        window.clearTimeout(postCorrectionTimer);
        postCorrectionTimer = null;
      }
      ok = true;
    }
  } else if (action === 'RESUME') {
    if (engineState === 'PAUSED') {
      engineState = 'RUNNING';
      ok = true;
    }
  } else if (action === 'ON') {
    if (engineState !== 'OFF') {
      throw new Error('The engine is already on.');
    }
    const lang = activeWorkspace().default_lang;
    if (!SUPPORTED_LANGS.has(lang)) {
      message = 'No local rulebook is available for this workspace language.';
      ok = false;
    } else if (persisted.max_ram_mb < MODEL_RAM_MB) {
      message = `Increase Max RAM to at least ${MODEL_RAM_MB} MB to load the frozen base model.`;
      ok = false;
    } else {
      engineState = 'RUNNING';
      usedRamMb = MODEL_RAM_MB;
      ok = true;
    }
  }

  return { ok, message, snapshot: getSnapshot() };
}

function handleSetEngineRamCap(cap: number): { ok: boolean; snapshot: HostSnapshot } {
  const clamped = Math.max(256, Math.min(32768, Math.round(cap)));
  persisted.max_ram_mb = clamped;
  if (usedRamMb > clamped) {
    engineState = 'OFF';
    usedRamMb = 0;
    pendingBatch = null;
  }
  savePersistedState(persisted);
  return { ok: true, snapshot: getSnapshot() };
}

function isBlockedIntentPath(raw: string, wsId: string): boolean {
  const unix = raw.trim().replaceAll('\\', '/');
  const lower = unix.toLowerCase();
  if (
    !lower ||
    lower.includes('\0') ||
    lower.startsWith('/') ||
    lower.split('/').some((part) => part === '..' || part === '.') ||
    /^[a-zA-Z]:/.test(unix)
  ) {
    return true;
  }
  const blockedNames = new Set([
    '.env',
    '.git',
    'restricted_paths.json',
    'restricted_paths.override.json',
    'workspaces_registry.json',
    'plugins_registry.json',
  ]);
  if (
    unix.split('/').some((part) => {
      const p = part.toLowerCase();
      return blockedNames.has(p) || p.startsWith('.env.');
    })
  ) {
    return true;
  }
  if (
    ['backups', 'batch_plans', 'chat_memory', 'models', 'quarantine', 'logs', 'release_gates', 'rom_cache'].some(
      (area) => lower.includes(`local_paths/${area}`),
    )
  ) {
    return true;
  }
  const prefix = `local_paths/workspaces/${wsId}/`;
  const rel = unix.startsWith(prefix) ? unix.slice(prefix.length) : unix;
  return !checkPathAllowed(unix) || !checkPathAllowed(`${prefix}${rel}`);
}

function matchWorkspaceTarget(token: string, files: WorkspaceFiles, wsId: string): string | null {
  const cleaned = token
    .replace(/^[`"'(\[<]+|[`"')\]>,;!?]+$/g, '')
    .replace(/\.+$/, '')
    .replaceAll('\\', '/');
  if (!cleaned) return null;
  const prefix = `local_paths/workspaces/${wsId}/`;
  const rel = cleaned.startsWith(prefix) ? cleaned.slice(prefix.length) : cleaned;
  if (rel in files) return rel;
  const lower = rel.toLowerCase();
  const keys = Object.keys(files);
  const exact = keys.find((k) => k.toLowerCase() === lower);
  if (exact) return exact;
  const byBase = keys.filter((k) => (k.split('/').at(-1) ?? k).toLowerCase() === lower);
  if (byBase.length === 1) return byBase[0];
  return null;
}

function looksLikePathToken(token: string): boolean {
  const cleaned = token.replace(/^[`"'(\[<]+|[`"')\]>,;!?]+$/g, '').replace(/\.+$/, '');
  if (!cleaned || cleaned.includes('://') || isDomainOrUrlToken(cleaned)) return false;
  return (
    cleaned.includes('/') ||
    cleaned.includes('\\') ||
    cleaned.startsWith('..') ||
    /^\.env(\.|$)/i.test(cleaned) ||
    matchStrictFileExtension(cleaned) !== null
  );
}

interface FileWorkflowInfo {
  roleLabel: string;
  workflowHint: string;
}

function describeFileRole(file: string): FileWorkflowInfo {
  const normalized = file.trim().replaceAll('\\', '/');
  const base = normalized.split('/').at(-1) ?? normalized;
  const baseLower = base.toLowerCase();

  if (baseLower === 'cargo.toml') {
    return {
      roleLabel: 'Rust manifest',
      workflowHint: 'Defines crate metadata, dependencies, and workspace targets; verify changes with `cargo check` and tests.',
    };
  }
  if (baseLower === 'cargo.lock') {
    return {
      roleLabel: 'Rust lockfile',
      workflowHint: 'Pins exact resolved Cargo dependency versions; update via Cargo rather than manual edits.',
    };
  }
  if (baseLower === 'package.json') {
    return {
      roleLabel: 'Node/TS package manifest',
      workflowHint: 'Declares scripts, dependencies, and entry points; validate edits with your bundler or typecheck.',
    };
  }
  if (baseLower === 'tsconfig.json') {
    return {
      roleLabel: 'TypeScript configuration',
      workflowHint: 'Configures compiler options and module resolution; verify with `tsc --noEmit`.',
    };
  }
  if (baseLower === 'cmakelists.txt') {
    return {
      roleLabel: 'CMake build script',
      workflowHint: 'Configures C/C++ targets, include paths, and link dependencies.',
    };
  }
  if (
    baseLower === 'build.gradle' ||
    baseLower === 'build.gradle.kts' ||
    baseLower === 'settings.gradle' ||
    baseLower === 'settings.gradle.kts' ||
    baseLower === 'gradle.properties'
  ) {
    return {
      roleLabel: 'Gradle build config',
      workflowHint: 'Configures Android/JVM dependencies, SDK versions, and Gradle tasks.',
    };
  }
  if (baseLower === '.env.example') {
    return {
      roleLabel: 'Environment template',
      workflowHint: 'Documents non-secret environment variable names without storing live credentials.',
    };
  }

  const ext = baseLower.includes('.') ? (baseLower.split('.').at(-1) ?? '') : '';
  switch (ext) {
    case 'rs':
      return {
        roleLabel: 'Rust source',
        workflowHint: 'Keep module visibility, ownership/borrowing, and error handling clean; verify with `cargo check` or unit tests.',
      };
    case 'kt':
    case 'kts':
      return {
        roleLabel: 'Kotlin source',
        workflowHint: 'Preserve null-safety, package structure, and Android/JVM Gradle build compatibility.',
      };
    case 'java':
      return {
        roleLabel: 'Java source',
        workflowHint: 'Keep package declarations, class signatures, and JVM/Gradle compilation clean.',
      };
    case 'ts':
    case 'tsx':
    case 'mts':
    case 'cts':
      return {
        roleLabel: 'TypeScript source',
        workflowHint: 'Maintain strict types, component props, and IPC boundaries; verify with `tsc` or Vite build.',
      };
    case 'js':
    case 'jsx':
    case 'mjs':
    case 'cjs':
      return {
        roleLabel: 'JavaScript source',
        workflowHint: 'Keep module imports/exports and browser/desktop runtime compatibility clean.',
      };
    case 'c':
    case 'cc':
    case 'cpp':
    case 'cxx':
      return {
        roleLabel: 'C/C++ source',
        workflowHint: 'Watch buffer bounds, header signatures, and native compiler/CMake targets.',
      };
    case 'h':
    case 'hh':
    case 'hpp':
      return {
        roleLabel: 'C/C++ header',
        workflowHint: 'Declares interfaces shared across translation units; keep header guards and signatures aligned with sources.',
      };
    case 'json':
      return {
        roleLabel: 'JSON config/data',
        workflowHint: 'Structured data or manifest; keep valid JSON syntax and schema keys.',
      };
    case 'toml':
      return {
        roleLabel: 'TOML config',
        workflowHint: 'Typed manifest/settings format; keep valid section headers and key-value syntax.',
      };
    case 'yaml':
    case 'yml':
      return {
        roleLabel: 'YAML config',
        workflowHint: 'Indentation-sensitive configuration; keep consistent spacing and valid structure.',
      };
    case 'xml':
      return {
        roleLabel: 'XML manifest/layout',
        workflowHint: 'Keep well-formed opening/closing tags and valid attribute quoting.',
      };
    case 'css':
      return {
        roleLabel: 'Stylesheet',
        workflowHint: 'Defines styling rules and tokens; keep selectors and braces balanced.',
      };
    case 'md':
      return {
        roleLabel: 'Markdown documentation',
        workflowHint: 'Project notes, guides, or specifications.',
      };
    case 'txt':
      return {
        roleLabel: 'Plain text notes',
        workflowHint: 'General workspace notes, lists, or plain-text records.',
      };
    default:
      return {
        roleLabel: 'Workspace file',
        workflowHint: 'Inspect or update directly within the active workspace.',
      };
  }
}

function findMentionedFileRole(lower: string): { sample: string; info: FileWorkflowInfo } | null {
  const exactNames: Record<string, string> = {
    'cargo.toml': 'Cargo.toml',
    'cargo.lock': 'Cargo.lock',
    'package.json': 'package.json',
    'tsconfig.json': 'tsconfig.json',
    'cmakelists.txt': 'CMakeLists.txt',
    'gradle.properties': 'gradle.properties',
    'build.gradle': 'build.gradle.kts',
    'build.gradle.kts': 'build.gradle.kts',
    'androidmanifest.xml': 'AndroidManifest.xml',
  };
  const extSamples: Record<string, string> = {
    '.rs': 'module.rs',
    '.kt': 'Module.kt',
    '.kts': 'build.gradle.kts',
    '.java': 'Module.java',
    '.tsx': 'App.tsx',
    '.ts': 'module.ts',
    '.jsx': 'App.jsx',
    '.js': 'module.js',
    '.py': 'script.py',
    '.go': 'main.go',
    '.sql': 'query.sql',
    '.cpp': 'module.cpp',
    '.hpp': 'header.hpp',
    '.h': 'header.h',
    '.c': 'module.c',
    '.json': 'config.json',
    '.toml': 'config.toml',
    '.yaml': 'config.yaml',
    '.yml': 'config.yml',
    '.xml': 'layout.xml',
    '.html': 'index.html',
    '.css': 'styles.css',
    '.md': 'notes.md',
    '.txt': 'notes.txt',
  };
  for (const rawTok of lower.split(/\s+/)) {
    const cleaned = rawTok.replace(/^[`"'(\[<]+|[`"')\]>,;!?]+$/g, '').replace(/\.+$/, '');
    if (!cleaned || isDomainOrUrlToken(cleaned)) continue;
    const base = cleaned.split(/[\\/]/).at(-1) ?? cleaned;
    if (base in exactNames) {
      const sample = exactNames[base];
      return { sample, info: describeFileRole(sample) };
    }
    const ext = matchStrictFileExtension(cleaned);
    if (ext && ext in extSamples) {
      const sample = extSamples[ext];
      return { sample, info: describeFileRole(sample) };
    }
  }
  return null;
}

function isCreateIntentPrompt(prompt: string, hasFileTarget = false): boolean {
  return isStrictCreatePrompt(prompt, hasFileTarget);
}

function inferDefaultFilename(lower: string): string {
  const matchedExts = new Set<string>();
  for (const rawTok of lower.split(/\s+/)) {
    const ext = matchStrictFileExtension(rawTok);
    if (ext) matchedExts.add(ext);
  }
  if (/\btxt\b/.test(lower) || lower.includes('text file') || matchedExts.has('.txt')) return 'notes.txt';
  if (/\bmarkdown\b/.test(lower) || matchedExts.has('.md')) return 'notes.md';
  if (/\brust\b/.test(lower) || matchedExts.has('.rs')) return 'module.rs';
  if (matchedExts.has('.tsx')) return 'Component.tsx';
  if (/\btypescript\b/.test(lower) || matchedExts.has('.ts')) return 'module.ts';
  if (/\bjavascript\b/.test(lower) || matchedExts.has('.js')) return 'module.js';
  if (/\bkotlin\b/.test(lower) || matchedExts.has('.kt')) return 'Module.kt';
  if (/\bjava\b/.test(lower) || matchedExts.has('.java')) return 'Module.java';
  if (/\bcpp\b/.test(lower) || lower.includes('c++') || matchedExts.has('.cpp')) return 'module.cpp';
  if (matchedExts.has('.c')) return 'module.c';
  if (/\bjson\b/.test(lower) || matchedExts.has('.json')) return 'config.json';
  if (/\btoml\b/.test(lower) || matchedExts.has('.toml')) return 'config.toml';
  if (/\byaml\b/.test(lower) || matchedExts.has('.yaml') || matchedExts.has('.yml')) return 'config.yaml';
  if (/\bxml\b/.test(lower) || matchedExts.has('.xml')) return 'config.xml';
  if (/\bcss\b/.test(lower) || matchedExts.has('.css')) return 'styles.css';
  return 'notes.txt';
}

function extractExplicitCreateFolder(trimmed: string): string | null {
  const tokens = trimmed.split(/\s+/);
  const skipArticles = new Set(['the', 'a', 'an', 'this', 'my', 'that', 'active', 'current']);
  const genericNouns = new Set([
    'folder',
    'dir',
    'directory',
    'workspace',
    'project',
    'root',
    'repo',
    'repository',
    'here',
    'it',
    'new',
  ]);
  for (let i = 0; i < tokens.length; i++) {
    const prep = tokens[i].replace(/^[`"'(\[<]+|[`"')\]>,;!?]+$/g, '').toLowerCase();
    if (!['inside', 'in', 'into', 'under'].includes(prep)) continue;
    let cursor = i + 1;
    while (cursor < tokens.length) {
      const candidate = tokens[cursor]
        .replace(/^[`"'(\[<]+|[`"')\]>,;!?]+$/g, '')
        .replace(/\.+$/, '');
      const lower = candidate.toLowerCase();
      if (skipArticles.has(lower)) {
        cursor += 1;
        continue;
      }
      if (
        !candidate ||
        genericNouns.has(lower) ||
        /\.(rs|ts|tsx|js|jsx|kt|java|cpp|c|h|hpp|json|toml|md|txt|css|xml|yaml|yml)$/i.test(lower)
      ) {
        break;
      }
      const normalized = candidate.replaceAll('\\', '/').replace(/^\/+|\/+$/g, '');
      return normalized || null;
    }
  }
  return null;
}

function pickAvailableDefaultName(basePath: string, files: WorkspaceFiles): string {
  const existingKeys = new Set(Object.keys(files).map((k) => k.toLowerCase()));
  if (!existingKeys.has(basePath.toLowerCase())) return basePath;
  const slashIdx = basePath.lastIndexOf('/');
  const dirPrefix = slashIdx >= 0 ? basePath.slice(0, slashIdx) : '';
  const fileName = slashIdx >= 0 ? basePath.slice(slashIdx + 1) : basePath;
  const dotIdx = fileName.lastIndexOf('.');
  const stem = dotIdx >= 0 ? fileName.slice(0, dotIdx) : fileName;
  const ext = dotIdx >= 0 ? fileName.slice(dotIdx) : '';
  for (let n = 2; n <= 99; n++) {
    const numbered = `${stem}_${n}${ext}`;
    const cand = dirPrefix ? `${dirPrefix}/${numbered}` : numbered;
    if (!existingKeys.has(cand.toLowerCase())) return cand;
  }
  return basePath;
}

function cleanGoalNote(text: string): string {
  return (text.split('\n').at(-1) ?? text).trim().replace(/\*\//g, '* /');
}

function synthesizeContentForExtension(rel: string, goal: string): string {
  const raw = cleanGoalNote(goal);
  const generic = /^(create|make|new|add|generate|scaffold)\s+/i.test(raw);
  const note = generic ? 'New workspace file' : raw;
  const lower = rel.toLowerCase();
  if (lower.endsWith('.json')) return '{\n  "initialized": true\n}\n';
  if (lower.endsWith('.rs')) return `// ${note}\n\npub fn placeholder() -> bool {\n    true\n}\n`;
  if (/\.(ts|tsx|js|jsx)$/i.test(lower)) return `// ${note}\n\nexport function run(): boolean {\n  return true;\n}\n`;
  if (/\.(kt|kts)$/i.test(lower)) return `// ${note}\n\nfun placeholder(): Boolean = true\n`;
  if (lower.endsWith('.java')) {
    return `// ${note}\n\npublic final class GeneratedModule {\n    public static boolean ready() { return true; }\n}\n`;
  }
  if (/\.(c|cc|cpp|cxx|h|hh|hpp)$/i.test(lower)) return `// ${note}\n\ninline bool ready() { return true; }\n`;
  if (/\.(toml|yaml|yml)$/i.test(lower)) return `# ${note}\n`;
  if (lower.endsWith('.css')) return `/* ${note} */\n\n:root {}\n`;
  if (lower.endsWith('.xml')) return '<?xml version="1.0" encoding="UTF-8"?>\n<root />\n';
  if (lower.endsWith('.md')) return generic ? '# Notes\n' : `# ${note}\n`;
  return generic ? 'Notes\n' : `${note}\n`;
}

function applySingleEditToContent(rel: string, before: string, instruction: string): string {
  const note = cleanGoalNote(instruction);
  if (rel.endsWith('.json')) {
    try {
      const parsed = JSON.parse(before) as Record<string, unknown>;
      if (parsed && typeof parsed === 'object' && !Array.isArray(parsed)) {
        parsed.updatedNote = note;
        return `${JSON.stringify(parsed, null, 2)}\n`;
      }
    } catch {
      return before;
    }
    return before;
  }
  const comment = rel.endsWith('.css')
    ? `/* ${note} */`
    : rel.endsWith('.xml')
      ? `<!-- ${note} -->`
      : rel.endsWith('.txt') || rel.endsWith('.md') || rel.endsWith('.toml') || /\.(yaml|yml)$/i.test(rel)
        ? `# ${note}`
        : `// ${note}`;
  const trimmed = before.replace(/[\r\n]+$/, '');
  return trimmed ? `${trimmed}\n${comment}\n` : `${comment}\n`;
}

function verifyWorkspaceFileSyntax(rel: string, content: string): string | null {
  if (rel.endsWith('.json')) {
    try {
      JSON.parse(content);
      return null;
    } catch {
      return `${rel} (invalid JSON)`;
    }
  }
  const pairs: Record<string, string> = { '(': ')', '{': '}', '[': ']' };
  const closing = new Set([')', '}', ']']);
  const stack: string[] = [];
  for (let i = 0; i < content.length; i++) {
    const ch = content[i];
    if (ch === '"' || ch === '\'') {
      const quote = ch;
      i++;
      while (i < content.length && content[i] !== quote) {
        if (content[i] === '\\') i++;
        i++;
      }
      continue;
    }
    if (pairs[ch]) {
      stack.push(pairs[ch]);
    } else if (closing.has(ch)) {
      if (stack.pop() !== ch) return `${rel} (unmatched bracket)`;
    }
  }
  return stack.length === 0 ? null : `${rel} (unclosed bracket)`;
}

async function handleChatMessage(
  requestId: number,
  prompt: string,
  activeFilePath: string | null,
): Promise<{ ok: boolean; reply: string; affectedFiles: string[]; hasDiff: boolean }> {
  const trimmed = prompt.trim();
  if (!trimmed || trimmed.length > 16 * 1024) {
    return { ok: false, reply: 'Enter a message up to 16 KB.', affectedFiles: [], hasDiff: false };
  }
  if (cancelledRequests.has(requestId)) {
    cancelledRequests.delete(requestId);
    return { ok: false, reply: 'Chat was cancelled.', affectedFiles: [], hasDiff: false };
  }
  const locale = detectReplyLocale(trimmed);
  if (engineState === 'PAUSED') {
    const reply =
      locale === 'hindi'
        ? 'संदेश भेजने के लिए इंजन को Resume करें।'
        : locale === 'hinglish'
          ? 'Message bhejne ke liye engine ko Resume karein.'
          : 'Resume the engine to send a message.';
    return { ok: false, reply, affectedFiles: [], hasDiff: false };
  }
  if (engineState === 'OFF') {
    const reply =
      locale === 'hindi'
        ? 'पहले इंजन चालू करें (On दबाएँ)।'
        : locale === 'hinglish'
          ? 'Pehle engine On karein.'
          : 'Turn on the engine first.';
    return { ok: false, reply, affectedFiles: [], hasDiff: false };
  }

  await new Promise((resolve) => setTimeout(resolve, 140));
  if (cancelledRequests.has(requestId) || engineState !== 'RUNNING') {
    cancelledRequests.delete(requestId);
    return { ok: false, reply: 'Chat was cancelled.', affectedFiles: [], hasDiff: false };
  }

  const ws = activeWorkspace();
  const files = activeFiles();
  const changes = activeChanges();
  const prefix = `local_paths/workspaces/${ws.id}/`;
  const relActive = activeFilePath ? stripWorkspacePrefix(activeFilePath) : null;
  const workspaceKeys = Object.keys(files).sort();
  const resolvedPrompt = resolveFollowUpPrompt(trimmed, shortTermTurns);
  const effectivePrompt = applyLearnedTypos(resolvedPrompt);

  const rememberTurn = (intentKind: string, targetFile: string | null = null, topic: string | null = null) => {
    shortTermTurns.push({ prompt: trimmed, intentKind, targetFile, topic });
    if (shortTermTurns.length > MAX_SHORT_TERM_TURNS) {
      shortTermTurns.splice(0, shortTermTurns.length - MAX_SHORT_TERM_TURNS);
    }
  };

  // Correction / disambiguation never creates or edits files.
  // Records an anonymized lesson strictly when Self-Improve is ON.
  const correction = detectCorrectionIntent(trimmed);
  if (correction) {
    const enabled = loadSelfImprovementEnabled();
    const beforePendingCount = enabled
      ? loadSelfImprovementsState().proposals.filter((p) => p.status === 'pending').length
      : 0;
    const nextState = enabled
      ? recordSelfCorrectionInBrowser(
          correction.instruction,
          correction.wrongIntent,
          correction.expectedIntent,
        )
      : null;
    const newProposal = nextState
      ? nextState.proposals.find((p) => p.status === 'pending' && p.source === 'correction_loop')
      : undefined;
    const addedNew =
      nextState !== null &&
      nextState.proposals.filter((p) => p.status === 'pending').length > beforePendingCount;
    rememberTurn('correction', relActive);
    const thinkingSummary = enabled
      ? formatConciseThinkingSummaryForChat(nextState?.thinking_trace, nextState?.workflow_match_summary)
      : null;
    const baseReply = addedNew && newProposal
      ? `Understood — no files were changed. Recorded a correction lesson and queued a proposal for your review: "${newProposal.title}".`
      : enabled
        ? 'Understood — no files were changed. Recorded your correction locally for future intent review.'
        : 'Understood — no files were changed. Tell me what you would like explained or changed instead (Self-Improve is OFF, so nothing was recorded).';
    const reply = thinkingSummary ? `${baseReply}\n\n${thinkingSummary}` : baseReply;
    return { ok: true, reply, affectedFiles: [], hasDiff: false };
  }

  const researchReq = detectResearchTopicRequest(effectivePrompt);
  if (researchReq) {
    rememberTurn('research_topic', null, researchReq.query);
    const sourceLabel =
      researchReq.sourceHint === 'github'
        ? 'GitHub search'
        : researchReq.sourceHint === 'bing'
          ? 'Bing / local notes'
          : 'Research & Train';
    return {
      ok: true,
      reply: `Routed "${researchReq.query}" to Settings → Training → Research & Train (${sourceLabel}). Respects the Internet for Training toggle and supports pasting local notes when offline or CORS-blocked.`,
      affectedFiles: [],
      hasDiff: false,
    };
  }

  const resolveSafeRel = (token: string): string | null => {
    const cleaned = token.replace(/^[`"'(\[<]+|[`"')\]>,;!?]+$/g, '').replace(/\.+$/, '').replaceAll('\\', '/');
    const rel = cleaned.startsWith(prefix) ? cleaned.slice(prefix.length) : cleaned;
    if (isBlockedIntentPath(cleaned, ws.id) || isBlockedIntentPath(rel, ws.id)) return null;
    return rel;
  };

  const runWorkspaceProjectCheck = () => {
    const visibleKeys = workspaceKeys.filter((rel) => checkPathAllowed(`${prefix}${rel}`));
    const visibleMap: Record<string, string> = {};
    for (const rel of visibleKeys) {
      visibleMap[rel] = files[rel];
    }
    const checked = visibleKeys.filter((k) => /\.(rs|ts|tsx|js|jsx|json|css)$/i.test(k));
    const issues = checked
      .map((rel) => verifyWorkspaceFileSyntax(rel, files[rel]))
      .filter((msg): msg is string => msg !== null);
    return {
      ok: true,
      reply: formatProjectCheckSummary({
        prompt: trimmed,
        filePaths: visibleKeys,
        activeFilePath: relActive,
        filesMap: visibleMap,
        passedCount: checked.length - issues.length,
        issues,
      }),
      affectedFiles: checked.length > 0 ? checked : visibleKeys.slice(0, 10),
      hasDiff: false,
    };
  };

  const runWorkspaceLearnWorkflow = () => {
    const visibleMap: Record<string, string> = {};
    const visibleKeys = workspaceKeys.filter((rel) => checkPathAllowed(`${prefix}${rel}`));
    for (const rel of visibleKeys) {
      visibleMap[rel] = files[rel];
    }
    const manifestsAndEntries = visibleKeys.filter((k) =>
      /(?:cargo\.toml|package\.json|tsconfig\.json|build\.gradle(?:\.kts)?|cmakelists\.txt|main\.rs|lib\.rs|app\.tsx|main\.tsx|index\.ts)$/i.test(
        k,
      ),
    );
    return {
      ok: true,
      reply: buildWorkflowSummary({
        prompt: trimmed,
        filePaths: visibleKeys,
        filesMap: visibleMap,
      }),
      affectedFiles: (manifestsAndEntries.length > 0 ? manifestsAndEntries : visibleKeys).slice(0, 12),
      hasDiff: false,
    };
  };

  const runWorkspaceCompileDiagnostics = () => {
    const visibleMap: Record<string, string> = {};
    for (const rel of workspaceKeys) {
      if (checkPathAllowed(`${prefix}${rel}`) && !isBlockedIntentPath(rel, ws.id)) {
        visibleMap[rel] = files[rel];
      }
    }
    const report = scanInMemoryProjectFiles(visibleMap);
    const affected: string[] = [];
    for (const item of [...report.errors, ...report.unresolved]) {
      if (!affected.includes(item.filePath) && affected.length < 15) {
        affected.push(item.filePath);
      }
    }
    const topArea = affected[0]?.split('/')[0];
    recordCompileFeedbackInternal(report, topArea);
    return {
      ok: true,
      reply: formatCompileDiagnosticsReply({ prompt: effectivePrompt, report }),
      affectedFiles: affected,
      hasDiff: false,
    };
  };

  const runWorkspaceAdvisor = (mode: 'improve' | 'brainstorm') => {
    const visibleKeys = workspaceKeys.filter(
      (rel) => checkPathAllowed(`${prefix}${rel}`) && !isBlockedIntentPath(rel, ws.id),
    );
    const visibleMap: Record<string, string> = {};
    for (const rel of visibleKeys) {
      visibleMap[rel] = files[rel];
    }
    const graph = buildRepoGraphFromFiles({
      workspaceName: ws.name || ws.id,
      filePaths: visibleKeys,
      filesMap: visibleMap,
    });
    const index = buildSymbolIndexFromFiles(visibleMap);
    const report = buildImprovementAdvisorReport({ graph, index, prompt: trimmed });
    const affected: string[] = [];
    for (const f of [...index.markers.map((m) => m.filePath), ...graph.entrypoints, ...visibleKeys]) {
      if (f && !affected.includes(f) && affected.length < 12) affected.push(f);
    }
    const docsNote = matchWebWorkflowsNote(trimmed);
    const baseReply = formatAdvisorReply({ prompt: trimmed, report, mode });
    let finalReply = docsNote ? `${baseReply}\n\n${docsNote}` : baseReply;
    if (mode === 'improve' && loadSelfImprovementEnabled()) {
      const siState = loadSelfImprovementsState();
      const summary = formatConciseThinkingSummaryForChat(
        siState.thinking_trace,
        siState.workflow_match_summary,
      );
      if (summary) {
        finalReply = `${finalReply}\n\n${summary}`;
      }
    }
    return {
      ok: true,
      reply: finalReply,
      affectedFiles: affected,
      hasDiff: false,
    };
  };

  const runWorkspaceDeepExplain = () => {
    if (isCodeLogicQuery(trimmed) || isNamedWorkflowQuery(trimmed)) {
      const learnedReply = matchLearnedWorkflowsReply(trimmed, locale);
      if (learnedReply) {
        return {
          ok: true,
          reply: learnedReply,
          affectedFiles: [],
          hasDiff: false,
        };
      }
    }
    const visibleKeys = workspaceKeys.filter(
      (rel) => checkPathAllowed(`${prefix}${rel}`) && !isBlockedIntentPath(rel, ws.id),
    );
    const visibleMap: Record<string, string> = {};
    for (const rel of visibleKeys) {
      visibleMap[rel] = files[rel];
    }
    const graph = buildRepoGraphFromFiles({
      workspaceName: ws.name || ws.id,
      filePaths: visibleKeys,
      filesMap: visibleMap,
    });
    const index = buildSymbolIndexFromFiles(visibleMap);
    const affected: string[] = [];
    for (const f of [...graph.entrypoints, ...graph.packages.map((p) => p.manifestPath), ...visibleKeys]) {
      if (f && !affected.includes(f) && affected.length < 12) affected.push(f);
    }
    const docsNote = matchWebWorkflowsNote(trimmed);
    const baseReply = formatDeepExplainReply({
      prompt: trimmed,
      graph,
      index,
      filesMap: visibleMap,
      activeFilePath: relActive,
    });
    return {
      ok: true,
      reply: docsNote ? `${baseReply}\n\n${docsNote}` : baseReply,
      affectedFiles: affected,
      hasDiff: false,
    };
  };

  const runClassifiedWorkbenchAction = (kind: WorkbenchIntentKind) => {
    if (kind === 'self_audit') {
      return {
        ok: true,
        reply: formatSelfLearningStatus(locale),
        affectedFiles: [],
        hasDiff: false,
      };
    }
    if (kind === 'tech_advice') {
      const visibleKeys = workspaceKeys.filter(
        (rel) => checkPathAllowed(`${prefix}${rel}`) && !isBlockedIntentPath(rel, ws.id),
      );
      const docsNote = matchWebWorkflowsNote(effectivePrompt);
      return {
        ok: true,
        reply: answerTechAdviceQuestion({
          prompt: effectivePrompt,
          workspaceName: ws.name || ws.id,
          filePaths: visibleKeys,
          learnedDocsNote: docsNote,
        }),
        affectedFiles: [],
        hasDiff: false,
      };
    }
    if (kind === 'deep_explain') return runWorkspaceDeepExplain();
    if (kind === 'idea_brainstorm' || kind === 'improve_project') {
      return runWorkspaceAdvisor(classifyAdvisorMode(effectivePrompt));
    }
    if (kind === 'learn_workflow') return runWorkspaceLearnWorkflow();
    if (kind === 'compile_diagnostics') return runWorkspaceCompileDiagnostics();
    return runWorkspaceProjectCheck();
  };

  if (isSelfAuditPrompt(effectivePrompt)) {
    const base = runClassifiedWorkbenchAction('self_audit');
    const siOn = loadSelfImprovementEnabled();
    rememberTurn('self_audit');
    let reply = `${base.reply}\n- Self-Improve toggle: ${
      siOn
        ? 'ON (proposals require user Apply/Dismiss)'
        : 'OFF (no background passes or auto-proposals)'
    }.`;
    if (siOn) {
      const siState = runSelfImprovementAuditInBrowser();
      const thinkingSummary = formatConciseThinkingSummaryForChat(
        siState.thinking_trace,
        siState.workflow_match_summary,
      );
      if (thinkingSummary) {
        reply = `${reply}\n\n${thinkingSummary}`;
      }
    }
    return {
      ...base,
      reply,
    };
  }

  if (isTechAdvicePrompt(effectivePrompt)) {
    rememberTurn('tech_advice');
    return runClassifiedWorkbenchAction('tech_advice');
  }

  const slashIntent = classifyWorkbenchPrompt(effectivePrompt);
  if (effectivePrompt.startsWith('/') && slashIntent) {
    return runClassifiedWorkbenchAction(slashIntent);
  }

  if (trimmed.startsWith('/batch ')) {
    if (pendingBatch) {
      return { ok: false, reply: 'Apply or cancel the pending batch first.', affectedFiles: [], hasDiff: false };
    }
    const rest = trimmed.slice('/batch '.length);
    const newlineIdx = rest.indexOf('\n');
    if (newlineIdx === -1) {
      return {
        ok: false,
        reply: 'Put the workspace file names on the first line and the edit request on the next.',
        affectedFiles: [],
        hasDiff: false,
      };
    }
    const names = rest.slice(0, newlineIdx).trim().split(/\s+/).filter(Boolean);
    const task = rest.slice(newlineIdx + 1).trim();
    if (names.length === 0 || !task) {
      return { ok: false, reply: 'Describe the requested edits on the next line.', affectedFiles: [], hasDiff: false };
    }
    const validPaths: string[] = [];
    const edits: Record<string, string> = {};
    for (const rawName of names) {
      const matched = matchWorkspaceTarget(rawName, files, ws.id);
      const rel = matched ?? resolveSafeRel(rawName);
      if (!rel || isBlockedIntentPath(rel, ws.id)) {
        return { ok: false, reply: 'That path is restricted and cannot be accessed.', affectedFiles: [], hasDiff: false };
      }
      if (rel in files) {
        validPaths.push(rel);
        edits[rel] = applySingleEditToContent(rel, files[rel], task);
      }
    }
    if (validPaths.length === 0) {
      return { ok: false, reply: 'Could not prepare a valid batch for these files.', affectedFiles: [], hasDiff: false };
    }
    batchRevision += 1;
    pendingBatch = { revision: batchRevision, workspace: ws.id, paths: validPaths, edits };
    return {
      ok: true,
      reply: 'Review the affected files before applying the batch.',
      affectedFiles: validPaths,
      hasDiff: true,
    };
  }

  // Extract explicit path tokens and check restrictions
  const pathCandidates: string[] = [];
  for (const tok of trimmed.split(/\s+/)) {
    const matched = matchWorkspaceTarget(tok, files, ws.id);
    if (matched) {
      if (!pathCandidates.includes(matched)) pathCandidates.push(matched);
    } else if (looksLikePathToken(tok)) {
      const rel = resolveSafeRel(tok);
      if (!rel) {
        return {
          ok: false,
          reply: 'That path is blocked by workspace security policy.',
          affectedFiles: [],
          hasDiff: false,
        };
      }
      if (!pathCandidates.includes(rel)) pathCandidates.push(rel);
    }
  }

  const lower = trimmed.toLowerCase();

  // Read shortcut
  if (trimmed.startsWith('/read ') || trimmed === '/read' || trimmed.startsWith('/open ')) {
    const arg = trimmed.replace(/^\/(read|open)\s*/, '').trim();
    const target = arg ? (matchWorkspaceTarget(arg, files, ws.id) ?? resolveSafeRel(arg)) : relActive;
    if (!target || isBlockedIntentPath(target, ws.id)) {
      return { ok: false, reply: 'That file is restricted or unavailable.', affectedFiles: [], hasDiff: false };
    }
    if (!(target in files)) {
      return { ok: false, reply: `File ${target} does not exist in the workspace.`, affectedFiles: [], hasDiff: false };
    }
    const role = describeFileRole(target);
    const lines = files[target].replace(/\r\n/g, '\n').split('\n');
    const preview = lines.slice(0, 60).join('\n');
    return {
      ok: true,
      reply: `${target} — ${role.roleLabel} (${lines.length} lines):\n\n${preview}${lines.length > 60 ? `\n... (${lines.length - 60} more lines)` : ''}`,
      affectedFiles: [target],
      hasDiff: false,
    };
  }

  // Search shortcut
  if (trimmed.startsWith('/search ') || trimmed.startsWith('/find ') || trimmed.startsWith('/grep ')) {
    const query = extractLiteralSearchQuery(trimmed);
    if (!query) {
      return { ok: false, reply: 'Enter a search term.', affectedFiles: [], hasDiff: false };
    }
    const qLower = query.toLowerCase();
    const hits: string[] = [];
    const matchedFiles: string[] = [];
    for (const rel of workspaceKeys) {
      if (!checkPathAllowed(`${prefix}${rel}`)) continue;
      const lines = files[rel].replace(/\r\n/g, '\n').split('\n');
      for (let i = 0; i < lines.length; i++) {
        if (lines[i].toLowerCase().includes(qLower)) {
          hits.push(`${rel}:${i + 1}: ${lines[i].trim().slice(0, 120)}`);
          if (!matchedFiles.includes(rel) && matchedFiles.length < 10) matchedFiles.push(rel);
          if (hits.length >= 15) break;
        }
      }
      if (hits.length >= 15) break;
    }
    return {
      ok: true,
      reply: hits.length > 0 ? `Found ${hits.length} match${hits.length === 1 ? '' : 'es'} for "${query}":\n${hits.join('\n')}` : `No matches found for "${query}".`,
      affectedFiles: matchedFiles,
      hasDiff: false,
    };
  }

  const lowerEff = effectivePrompt.toLowerCase();
  if (isBasicConversationalPrompt(effectivePrompt, pathCandidates.length > 0)) {
    const visibleKeys = workspaceKeys.filter((rel) => checkPathAllowed(`${prefix}${rel}`));
    const visibleMap: Record<string, string> = {};
    for (const rel of visibleKeys) {
      visibleMap[rel] = files[rel];
    }
    const activeRole = relActive ? describeFileRole(relActive) : null;
    const chatRes = buildBasicOrProjectChatReply({
      prompt: effectivePrompt,
      workspaceName: ws.name || ws.id,
      filePaths: visibleKeys,
      activeFilePath: relActive,
      activeFileRole: activeRole?.roleLabel ?? null,
      filesMap: visibleMap,
    });
    return {
      ok: true,
      reply: chatRes.reply,
      affectedFiles: chatRes.affectedFiles,
      hasDiff: false,
    };
  }

  // Explicit imperative file creation & repo scaffolding run BEFORE learned-workflow / deep-explain lookup,
  // while Question-First Guard strictly blocks how-to/advice questions from mutating workspace files.
  if (!isQuestionOrHowtoPrompt(effectivePrompt)) {
    if (
      effectivePrompt !== '/create' &&
      !effectivePrompt.startsWith('/create ') &&
      isMirrorLearnedRepoPrompt(effectivePrompt)
    ) {
      return mirrorLearnedRepoToWorkspace(effectivePrompt, ws.id, prefix, files, changes, persisted);
    }
    if (
      effectivePrompt !== '/create' &&
      !effectivePrompt.startsWith('/create ') &&
      pathCandidates.length === 0 &&
      isRepoScaffoldCreatePrompt(effectivePrompt)
    ) {
      return scaffoldFilesFromLearnedRepo(effectivePrompt, ws.id, prefix, files, changes, persisted);
    }
    if (
      effectivePrompt === '/create' ||
      effectivePrompt.startsWith('/create ') ||
      isCreateIntentPrompt(effectivePrompt, pathCandidates.length > 0)
    ) {
      let target: string | null = null;
      let isAutoDefault = false;

      if (trimmed === '/create') {
        isAutoDefault = true;
        target = pickAvailableDefaultName('notes.txt', files);
      } else if (trimmed.startsWith('/create ')) {
        const rawArg = trimmed.slice('/create '.length).trim().split(/\s+/)[0] ?? '';
        target = rawArg ? resolveSafeRel(rawArg) : pickAvailableDefaultName('notes.txt', files);
      } else if (pathCandidates.length > 0) {
        target = pathCandidates[0];
      } else {
        isAutoDefault = true;
        const defaultName = inferDefaultFilename(lowerEff);
        const explicitDir = extractExplicitCreateFolder(trimmed);
        const candidate = explicitDir ? `${explicitDir}/${defaultName}` : defaultName;
        const safe = resolveSafeRel(candidate);
        if (!safe) {
          return { ok: false, reply: 'That path is restricted and cannot be accessed.', affectedFiles: [], hasDiff: false };
        }
        target = pickAvailableDefaultName(safe, files);
      }

      if (!target || isBlockedIntentPath(target, ws.id)) {
        return { ok: false, reply: 'That path is restricted and cannot be accessed.', affectedFiles: [], hasDiff: false };
      }
      if (!isAutoDefault && target in files) {
        return { ok: false, reply: `${target} already exists. Ask to edit it instead.`, affectedFiles: [target], hasDiff: false };
      }

      const content = synthesizeContentForExtension(target, trimmed);
      files[target] = content;
      const fullPath = `${prefix}${target}`;
      changes[fullPath] = ['', content];
      savePersistedState(persisted);
      const added = content.replace(/\r\n/g, '\n').trimEnd().split('\n').length;
      const role = describeFileRole(target);
      return {
        ok: true,
        reply: `Created ${target} (${role.roleLabel}, +${added} line${added === 1 ? '' : 's'}).`,
        affectedFiles: [target],
        hasDiff: true,
      };
    }
  }

  const classifiedIntent = classifyWorkbenchPrompt(effectivePrompt, { hasFileTarget: pathCandidates.length > 0 });
  if (classifiedIntent) {
    const firstTarget = pathCandidates[0] ?? relActive ?? null;
    rememberTurn(classifiedIntent, firstTarget, classifiedIntent === 'learn_workflow' ? ws.name || ws.id : null);
    return runClassifiedWorkbenchAction(classifiedIntent);
  }

  // Question-First Guard: conceptual / how-to / advice questions MUST answer cleanly
  // without triggering CreateFile or mutating workspace files.
  if (isQuestionOrHowtoPrompt(effectivePrompt)) {
    const visibleKeys = workspaceKeys.filter((rel) => checkPathAllowed(`${prefix}${rel}`));
    const visibleMap: Record<string, string> = {};
    for (const rel of visibleKeys) {
      visibleMap[rel] = files[rel];
    }
    const activeRole = relActive ? describeFileRole(relActive) : null;
    const learnedWorkflowReply = matchLearnedWorkflowsReply(effectivePrompt, locale);
    const chatRes = buildBasicOrProjectChatReply({
      prompt: effectivePrompt,
      workspaceName: ws.name || ws.id,
      filePaths: visibleKeys,
      activeFilePath: relActive,
      activeFileRole: activeRole?.roleLabel ?? null,
      learnedWorkflowReply,
      filesMap: visibleMap,
    });
    const docsNote = learnedWorkflowReply ? null : matchWebWorkflowsNote(effectivePrompt);
    return {
      ok: true,
      reply: docsNote ? `${chatRes.reply}\n\n${docsNote}` : chatRes.reply,
      affectedFiles: chatRes.affectedFiles,
      hasDiff: false,
    };
  }

  if (
    /\b(across files|multiple files|all files|batch edit|every file|across the workspace)\b/i.test(lower) ||
    (/\b(edit|update|modify|change|refactor|fix|rename)\b/i.test(lower) && pathCandidates.length >= 2)
  ) {
    if (pendingBatch) {
      return { ok: false, reply: 'Apply or cancel the pending batch first.', affectedFiles: [], hasDiff: false };
    }
    const editable = (pathCandidates.length >= 2 ? pathCandidates : workspaceKeys).filter(
      (rel) => rel in files && !isBlockedIntentPath(rel, ws.id),
    );
    if (editable.length < 2) {
      return {
        ok: false,
        reply: 'Multi-file batch staging requires at least two editable workspace files.',
        affectedFiles: [],
        hasDiff: false,
      };
    }
    const chosen = editable.slice(0, 10);
    const edits: Record<string, string> = {};
    for (const rel of chosen) {
      edits[rel] = applySingleEditToContent(rel, files[rel], trimmed);
    }
    batchRevision += 1;
    pendingBatch = { revision: batchRevision, workspace: ws.id, paths: chosen, edits };
    return {
      ok: true,
      reply: `Staged ${chosen.length} files for batch review: ${chosen.join(', ')}.`,
      affectedFiles: chosen,
      hasDiff: true,
    };
  }

  if (
    !isQuotedOrWordLiteralSearch(trimmed) &&
    (trimmed.startsWith('/edit ') || /\b(edit|update|modify|change|refactor|fix|patch|append|insert|add)\b/i.test(lower))
  ) {
    const target = pathCandidates.find((p) => p in files) ?? relActive;
    if (target && target in files && !isBlockedIntentPath(target, ws.id)) {
      const before = files[target];
      const after = applySingleEditToContent(target, before, trimmed);
      if (before === after) {
        return {
          ok: true,
          reply: `No changes were needed for ${target}.`,
          affectedFiles: [target],
          hasDiff: false,
        };
      }
      files[target] = after;
      const fullPath = `${prefix}${target}`;
      changes[fullPath] = changes[fullPath] ? [changes[fullPath][0], after] : [before, after];
      savePersistedState(persisted);
      return {
        ok: true,
        reply: `Updated ${target}.`,
        affectedFiles: [target],
        hasDiff: true,
      };
    }
  }

  if (/\b(search|find|grep|where is|look for|locate)\b/i.test(lower) && pathCandidates.length === 0) {
    const query = extractLiteralSearchQuery(trimmed);
    if (query) {
      const qLower = query.toLowerCase();
      const hits: string[] = [];
      const matchedFiles: string[] = [];
      for (const rel of workspaceKeys) {
        if (!checkPathAllowed(`${prefix}${rel}`)) continue;
        const lines = files[rel].replace(/\r\n/g, '\n').split('\n');
        for (let i = 0; i < lines.length; i++) {
          if (lines[i].toLowerCase().includes(qLower)) {
            hits.push(`${rel}:${i + 1}: ${lines[i].trim().slice(0, 120)}`);
            if (!matchedFiles.includes(rel) && matchedFiles.length < 10) matchedFiles.push(rel);
            if (hits.length >= 15) break;
          }
        }
        if (hits.length >= 15) break;
      }
      return {
        ok: true,
        reply: hits.length > 0 ? `Found ${hits.length} match${hits.length === 1 ? '' : 'es'} for "${query}":\n${hits.join('\n')}` : `No matches found for "${query}".`,
        affectedFiles: matchedFiles,
        hasDiff: false,
      };
    }
  }

  if (/\b(read|open|show|inspect|view|print|contents of)\b/i.test(lower)) {
    const target = pathCandidates.find((p) => p in files) ?? relActive;
    if (target && target in files && !isBlockedIntentPath(target, ws.id)) {
      const role = describeFileRole(target);
      const lines = files[target].replace(/\r\n/g, '\n').split('\n');
      const preview = lines.slice(0, 60).join('\n');
      return {
        ok: true,
        reply: `${target} — ${role.roleLabel} (${lines.length} lines):\n\n${preview}${lines.length > 60 ? `\n... (${lines.length - 60} more lines)` : ''}`,
        affectedFiles: [target],
        hasDiff: false,
      };
    }
  }

  const visibleKeys = workspaceKeys.filter((rel) => checkPathAllowed(`${prefix}${rel}`));
  const visibleMap: Record<string, string> = {};
  for (const rel of visibleKeys) {
    visibleMap[rel] = files[rel];
  }
  const activeName = activeFilePath ? activeFilePath.split('/').at(-1) ?? activeFilePath : null;
  const activeContent = relActive ? files[relActive] : undefined;
  const activeRole = activeName ? describeFileRole(activeName) : null;

  const domainRef = extractDomainOrUrlReference(trimmed);
  if (domainRef && pathCandidates.length === 0) {
    const kindLabel =
      domainRef.kind === 'github_repo' ? 'GitHub repository/website' : 'website/domain';
    const reply =
      locale === 'hindi'
        ? `\`${domainRef.raw}\` एक ${kindLabel} संदर्भ है (कोई लोकल सोर्स फ़ाइल नहीं)। इसे इंडेक्स करने के लिए Settings → Training खोलें।`
        : locale === 'hinglish'
          ? `\`${domainRef.raw}\` ek ${kindLabel} reference hai (local source file nahi). Ise index karne ke liye Settings → Training kholein.`
          : `\`${domainRef.raw}\` is a ${kindLabel} reference, not a local workspace file. To index documentation or a GitHub repo from it, open Settings → Training.`;
    return {
      ok: true,
      reply,
      affectedFiles: [],
      hasDiff: false,
    };
  }

  const mentionedRole = findMentionedFileRole(lower);
  const mentionedCodeSummary = mentionedRole
    ? formatCodeContentsSummary(
        inspectCodeContents({
          filesMap: visibleMap,
          activeFilePath: mentionedRole.sample,
          prompt: trimmed,
          maxFiles: 3,
        }),
        locale,
      )
    : '';
  const mentionedFileDetail = mentionedRole
    ? `${mentionedRole.sample} is a ${mentionedRole.info.roleLabel} file. ${mentionedRole.info.workflowHint}${
        mentionedCodeSummary ? `\n\n${mentionedCodeSummary}` : ''
      }`
    : null;

  let activeFileDetail: string | null = null;
  if (
    activeName &&
    activeContent !== undefined &&
    activeRole &&
    /\b(explain|summary|summarize|overview|what is|describe|review|workflow|lines?|inside|how does|logic)\b/i.test(lower)
  ) {
    const lineCount = activeContent.replace(/\r\n/g, '\n').split('\n').length;
    let detail = `${activeName} is a ${activeRole.roleLabel} file (${lineCount} line${lineCount === 1 ? '' : 's'}). ${activeRole.workflowHint}`;
    if (activeName.endsWith('.json')) {
      try {
        const parsed = JSON.parse(activeContent) as Record<string, unknown>;
        const keys = Object.keys(parsed);
        if (keys.length > 0) detail += ` Top-level keys: ${keys.join(', ')}.`;
      } catch {
        // Non-JSON or partial draft content; keep role summary.
      }
    }
    const activeCodeSummary = formatCodeContentsSummary(
      inspectCodeContents({
        filesMap: { [relActive ?? activeName]: activeContent },
        activeFilePath: relActive ?? activeName,
        prompt: trimmed,
        maxFiles: 1,
      }),
      locale,
    );
    if (activeCodeSummary) {
      detail += `\n\n${activeCodeSummary}`;
    }
    activeFileDetail = detail;
  }

  const fallbackIntent = classifyWorkbenchPrompt(trimmed, { hasFileTarget: pathCandidates.length > 0 });
  if (fallbackIntent) {
    return runClassifiedWorkbenchAction(fallbackIntent);
  }

  const learnedWorkflowReply = matchLearnedWorkflowsReply(trimmed, locale);
  const chatReply = buildBasicOrProjectChatReply({
    prompt: trimmed,
    workspaceName: ws.name || ws.id,
    filePaths: visibleKeys,
    activeFilePath: relActive,
    activeFileRole: activeRole?.roleLabel ?? null,
    activeFileDetail,
    mentionedFileDetail,
    learnedWorkflowReply,
    filesMap: visibleMap,
  });

  return {
    ok: true,
    reply: chatReply.reply,
    affectedFiles: chatReply.affectedFiles,
    hasDiff: false,
  };
}

function resolveBatchReview(revision: number, apply: boolean, dirtyPaths: string[]): BatchReviewStatus {
  const wsId = activeWorkspace().id;
  if (!pendingBatch || pendingBatch.revision !== revision || pendingBatch.workspace !== wsId) {
    throw new Error('This batch is no longer available.');
  }
  const batch = pendingBatch;
  pendingBatch = null;
  if (!apply) {
    recordDiffDecisionInternal('rejected', wsId);
    return 'cancelled';
  }
  if (engineState !== 'RUNNING' || persisted.max_ram_mb < MODEL_RAM_MB) {
    pendingBatch = batch;
    return 'unavailable';
  }
  const dirtySet = new Set(dirtyPaths.map((p) => p.toLowerCase()));
  if (batch.paths.some((p) => dirtySet.has(p.toLowerCase()))) {
    pendingBatch = batch;
    return 'conflict';
  }

  const files = activeFiles();
  const changes = activeChanges();
  for (const rel of batch.paths) {
    const prev = files[rel];
    const next = batch.edits[rel];
    if (prev !== undefined && next !== undefined && prev !== next) {
      files[rel] = next;
      const fullPath = `local_paths/workspaces/${wsId}/${rel}`;
      changes[fullPath] = changes[fullPath] ? [changes[fullPath][0], next] : [prev, next];
    }
  }
  savePersistedState(persisted);
  recordDiffDecisionInternal('accepted', wsId);
  return 'applied';
}

function pickLocalFolderInBrowser(): Promise<{ name: string; tree: DesktopEntry[] } | null> {
  type DirHandle = {
    name: string;
    kind: 'directory' | 'file';
    values?: () => AsyncIterable<DirHandle | FileHandle>;
  };
  type FileHandle = {
    name: string;
    kind: 'file';
    getFile: () => Promise<File>;
  };

  const picker = (window as Window & { showDirectoryPicker?: () => Promise<DirHandle> }).showDirectoryPicker;
  if (picker) {
    return (async () => {
      try {
        const rootHandle = await picker();
        localFolderFiles.clear();
        let remaining = 5000;
        const walk = async (dir: DirHandle, relPrefix: string, depth: number): Promise<DesktopEntry[]> => {
          if (depth >= 32 || remaining <= 0 || !dir.values) return [];
          const entries: DesktopEntry[] = [];
          for await (const entry of dir.values()) {
            if (remaining <= 0) break;
            remaining--;
            const rel = relPrefix ? `${relPrefix}/${entry.name}` : entry.name;
            if (entry.kind === 'directory') {
              if (entry.name === '.git' || entry.name === 'node_modules') continue;
              const children = await walk(entry as DirHandle, rel, depth + 1);
              entries.push({ name: entry.name, path: rel, kind: 'dir', children });
            } else {
              const file = await (entry as FileHandle).getFile();
              localFolderFiles.set(rel, file);
              entries.push({ name: entry.name, path: rel, kind: 'file', children: [] });
            }
          }
          entries.sort((a, b) => (a.kind === b.kind ? a.name.localeCompare(b.name) : a.kind.localeCompare(b.kind)));
          return entries;
        };
        const tree = await walk(rootHandle, '', 0);
        return { name: rootHandle.name || 'Local folder', tree };
      } catch (err) {
        if (err instanceof DOMException && err.name === 'AbortError') return null;
        throw err;
      }
    })();
  }

  return new Promise((resolve) => {
    const input = document.createElement('input');
    input.type = 'file';
    input.setAttribute('webkitdirectory', '');
    input.multiple = true;
    input.onchange = () => {
      const fileList = Array.from(input.files ?? []);
      if (fileList.length === 0) {
        resolve(null);
        return;
      }
      localFolderFiles.clear();
      const firstRel = (fileList[0] as File & { webkitRelativePath?: string }).webkitRelativePath || fileList[0].name;
      const rootName = firstRel.split('/')[0] || 'Local folder';
      const rootChildren: DesktopEntry[] = [];
      const dirMap = new Map<string, DesktopEntry>();

      for (const file of fileList.slice(0, 5000)) {
        const fullRel = (file as File & { webkitRelativePath?: string }).webkitRelativePath || file.name;
        const parts = fullRel.split('/').slice(1);
        if (parts.length === 0) continue;
        const rel = parts.join('/');
        localFolderFiles.set(rel, file);
        let targetList = rootChildren;
        for (let i = 0; i < parts.length - 1; i++) {
          const dirPath = parts.slice(0, i + 1).join('/');
          let dirEntry = dirMap.get(dirPath);
          if (!dirEntry) {
            dirEntry = { name: parts[i], path: dirPath, kind: 'dir', children: [] };
            dirMap.set(dirPath, dirEntry);
            targetList.push(dirEntry);
          }
          targetList = dirEntry.children;
        }
        targetList.push({ name: parts[parts.length - 1], path: rel, kind: 'file', children: [] });
      }
      resolve({ name: rootName, tree: rootChildren });
    };
    input.click();
  });
}

async function readLocalFileInBrowser(relativePath: string): Promise<string> {
  const file = localFolderFiles.get(relativePath);
  if (!file) throw new Error('Could not open this file.');
  if (file.size > MAX_FILE_BYTES) throw new Error('This file cannot be opened in the editor.');
  const text = await file.text();
  if (text.includes('\0')) throw new Error('This file cannot be opened in the editor.');
  return text;
}

function isSensitiveScannerPath(rel: string, wsId: string): boolean {
  const lower = rel.trim().replaceAll('\\', '/').toLowerCase();
  if (!lower || lower.startsWith('/') || lower.split('/').some((seg) => seg === '..' || seg === '.')) {
    return true;
  }
  const segments = lower.split('/');
  if (
    segments.some(
      (seg) =>
        seg === '.git' ||
        seg === '.hg' ||
        seg === '.svn' ||
        seg === 'node_modules' ||
        seg === 'target' ||
        seg === 'dist' ||
        seg === 'build' ||
        seg === '.gradle' ||
        seg === '.env' ||
        seg.startsWith('.env.') ||
        seg === 'restricted_paths.json' ||
        seg === 'restricted_paths.override.json' ||
        seg === 'workspaces_registry.json' ||
        seg === 'plugins_registry.json',
    )
  ) {
    return true;
  }
  const privateAreas = [
    'local_paths/backups',
    'local_paths/batch_plans',
    'local_paths/chat_memory',
    'local_paths/journal',
    'local_paths/logs',
    'local_paths/models',
    'local_paths/mounts',
    'local_paths/plugins',
    'local_paths/quarantine',
    'local_paths/release_gates',
    'local_paths/rom_cache',
    'local_paths/terminals',
  ];
  if (privateAreas.some((area) => lower === area || lower.startsWith(`${area}/`))) {
    return true;
  }
  return isBlockedIntentPath(rel, wsId);
}

async function scanProjectDiagnosticsInBrowser(useLocalFolder: boolean): Promise<ProjectScanReport> {
  const wsId = activeWorkspace().id;
  if (useLocalFolder && localFolderFiles.size > 0) {
    const filesMap: Record<string, string> = {};
    let totalBytes = 0;
    const sortedEntries = Array.from(localFolderFiles.entries()).sort(([a], [b]) => a.localeCompare(b));
    for (const [rel, file] of sortedEntries) {
      if (Object.keys(filesMap).length >= 512 || totalBytes >= 4 * 1024 * 1024) break;
      if (isSensitiveScannerPath(rel, wsId) || !checkPathAllowed(rel)) continue;
      if (file.size > MAX_FILE_BYTES) continue;
      try {
        const text = await file.text();
        if (!text.includes('\0')) {
          filesMap[rel] = text;
          totalBytes += text.length;
        }
      } catch {
        // Ignore unreadable browser file entry
      }
    }
    const report = scanInMemoryProjectFiles(filesMap);
    const topArea = report.errors[0]?.filePath.split('/')[0] ?? report.unresolved[0]?.filePath.split('/')[0];
    recordCompileFeedbackInternal(report, topArea);
    return report;
  }

  const wsFiles = activeFiles();
  const prefix = `local_paths/workspaces/${wsId}/`;
  const filesMap: Record<string, string> = {};
  for (const [rel, content] of Object.entries(wsFiles)) {
    if (!isSensitiveScannerPath(rel, wsId) && checkPathAllowed(`${prefix}${rel}`)) {
      filesMap[rel] = content;
    }
  }
  const report = scanInMemoryProjectFiles(filesMap);
  const topArea = report.errors[0]?.filePath.split('/')[0] ?? report.unresolved[0]?.filePath.split('/')[0];
  recordCompileFeedbackInternal(report, topArea);
  return report;
}

const SELF_IMPROVEMENT_ENABLED_KEY = 'winengine_self_improvement_enabled_v1';
const SELF_IMPROVEMENTS_STATE_KEY = 'winengine_self_improvements_v1';
const MAX_SELF_PROPOSALS = 32;
const MAX_SELF_CORRECTIONS = 48;
const MAX_SHORT_TERM_TURNS = 5;
const shortTermTurns: ShortTermTurn[] = [];

function defaultSelfImprovementsState(enabled = false): SelfImprovementsState {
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
}

function loadSelfImprovementEnabled(): boolean {
  try {
    return typeof window !== 'undefined' &&
      window.localStorage.getItem(SELF_IMPROVEMENT_ENABLED_KEY) === 'true';
  } catch {
    return false;
  }
}

function loadSelfImprovementsState(): SelfImprovementsState {
  const enabled = loadSelfImprovementEnabled();
  try {
    if (typeof window === 'undefined') return defaultSelfImprovementsState(enabled);
    const raw = window.localStorage.getItem(SELF_IMPROVEMENTS_STATE_KEY);
    if (!raw) return defaultSelfImprovementsState(enabled);
    const parsed = JSON.parse(raw) as Partial<SelfImprovementsState>;
    if (!parsed || parsed.weights_frozen === false) {
      return defaultSelfImprovementsState(false);
    }
    const lastAudit = typeof parsed.last_audit_at_ms === 'number' ? parsed.last_audit_at_ms : null;
    const rawStatus = parsed.run_status;
    const runStatus = !enabled
      ? 'paused'
      : rawStatus === 'running' || rawStatus === 'completed' || rawStatus === 'idle' || rawStatus === 'paused'
        ? rawStatus
        : lastAudit !== null
          ? 'completed'
          : 'idle';
    return {
      schema_version: 1,
      weights_frozen: true,
      self_improvement_enabled: enabled,
      last_audit_at_ms: lastAudit,
      run_status: runStatus,
      progress_percent: typeof parsed.progress_percent === 'number' ? parsed.progress_percent : (runStatus === 'completed' ? 100 : 0),
      stage_label: typeof parsed.stage_label === 'string' ? parsed.stage_label : '',
      last_run_summary: typeof parsed.last_run_summary === 'string' ? parsed.last_run_summary : null,
      target_workflow: typeof parsed.target_workflow === 'string' ? parsed.target_workflow : null,
      workflow_match_summary:
        parsed.workflow_match_summary && typeof parsed.workflow_match_summary === 'object'
          ? (parsed.workflow_match_summary as WorkflowMatchSummary)
          : null,
      workflow_graph: parsed.workflow_graph && typeof parsed.workflow_graph === 'object' ? (parsed.workflow_graph as CompactWorkflowGraph) : null,
      workflow_graphs: Array.isArray(parsed.workflow_graphs) ? (parsed.workflow_graphs as CompactWorkflowGraph[]).slice(0, 6) : [],
      memory_matches: Array.isArray(parsed.memory_matches) ? (parsed.memory_matches as InternalMemoryMatch[]).slice(0, 8) : [],
      thinking_trace: parsed.thinking_trace && typeof parsed.thinking_trace === 'object' ? (parsed.thinking_trace as ThinkingTrace) : null,
      corrections: Array.isArray(parsed.corrections) ? parsed.corrections.slice(0, MAX_SELF_CORRECTIONS) : [],
      proposals: Array.isArray(parsed.proposals) ? parsed.proposals.slice(0, MAX_SELF_PROPOSALS) : [],
    };
  } catch {
    return defaultSelfImprovementsState(enabled);
  }
}

function saveSelfImprovementsState(state: SelfImprovementsState): SelfImprovementsState {
  const safe: SelfImprovementsState = {
    ...state,
    weights_frozen: true,
    workflow_graphs: (state.workflow_graphs ?? []).slice(0, 6),
    memory_matches: (state.memory_matches ?? []).slice(0, 8),
    corrections: state.corrections.slice(0, MAX_SELF_CORRECTIONS),
    proposals: state.proposals.slice(0, MAX_SELF_PROPOSALS),
  };
  try {
    if (typeof window !== 'undefined') {
      window.localStorage.setItem(SELF_IMPROVEMENT_ENABLED_KEY, String(Boolean(safe.self_improvement_enabled)));
      window.localStorage.setItem(SELF_IMPROVEMENTS_STATE_KEY, JSON.stringify(safe));
      window.dispatchEvent(
        new CustomEvent('winengine:self-improvement-changed', {
          detail: { enabled: Boolean(safe.self_improvement_enabled), state: safe },
        }),
      );
    }
  } catch {
    // Ignore storage quota errors in restricted previews
  }
  return safe;
}

function setSelfImprovementEnabledInBrowser(enabled: boolean): SelfImprovementsState {
  const current = loadSelfImprovementsState();
  const isEnabled = Boolean(enabled);
  if (!isEnabled && postCorrectionTimer !== null && typeof window !== 'undefined') {
    window.clearTimeout(postCorrectionTimer);
    postCorrectionTimer = null;
  }
  return saveSelfImprovementsState({
    ...current,
    self_improvement_enabled: isEnabled,
    run_status: isEnabled ? (current.last_audit_at_ms !== null ? 'completed' : 'idle') : 'paused',
    progress_percent: isEnabled ? (current.last_audit_at_ms !== null ? 100 : 0) : 0,
    stage_label: isEnabled && current.last_audit_at_ms !== null
      ? 'Synthesize Gated Action: proposals ready (gated behind Apply / Dismiss)'
      : '',
  });
}

function upsertSelfProposal(state: SelfImprovementsState, incoming: ProposedImprovement): void {
  const existing = state.proposals.find((p) => p.id === incoming.id);
  if (existing) {
    if (existing.status === 'dismissed' || existing.status === 'applied') return;
    existing.score = Math.max(existing.score, incoming.score);
    existing.rationale = incoming.rationale;
    existing.suggested_patch = incoming.suggested_patch;
    existing.draft_diff = incoming.draft_diff ?? existing.draft_diff ?? null;
    existing.memory_classification = incoming.memory_classification ?? existing.memory_classification ?? null;
    existing.line = incoming.line;
    return;
  }
  state.proposals.push(incoming);
  state.proposals.sort((a, b) => b.score - a.score || b.created_at_ms - a.created_at_ms);
  if (state.proposals.length > MAX_SELF_PROPOSALS) {
    state.proposals.length = MAX_SELF_PROPOSALS;
  }
}

function shortHashHex(text: string): string {
  let h = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) {
    h ^= text.charCodeAt(i);
    h = Math.imul(h, 0x01000193) >>> 0;
  }
  return h.toString(16).padStart(8, '0');
}

function collectAllowedWorkspaceFilesMap(): {
  ws: WorkspaceSummary;
  filesMap: Record<string, string>;
} {
  const ws = activeWorkspace();
  const files = activeFiles();
  const prefix = `local_paths/workspaces/${ws.id}/`;
  const filesMap: Record<string, string> = {};
  for (const [rel, content] of Object.entries(files)) {
    if (checkPathAllowed(`${prefix}${rel}`)) {
      filesMap[rel] = content;
    }
  }
  return { ws, filesMap };
}

function runSelfImprovementAuditInBrowser(): SelfImprovementsState {
  const state = loadSelfImprovementsState();
  if (!state.self_improvement_enabled || engineState === 'PAUSED') {
    return saveSelfImprovementsState({
      ...state,
      run_status: 'paused',
      progress_percent: 0,
      stage_label: '',
    });
  }
  const beforePendingIds = new Set(state.proposals.filter((p) => p.status === 'pending').map((p) => p.id));
  const now = Date.now();
  const { ws, filesMap } = collectAllowedWorkspaceFilesMap();

  const workspaceStackTags =
    ws.id === 'default_ws' || ws.platform === 'windows'
      ? ['rust', 'tauri', 'ipc', 'webview', 'desktop']
      : [];

  const passResult = runBoundedThinkingPass({
    enabled: state.self_improvement_enabled,
    paused: false,
    filesMap,
    workspaceId: ws.id,
    workspaceName: ws.name || ws.id,
    webWorkflows: loadWebWorkflowEntries(),
    existingProposals: state.proposals,
    corrections: state.corrections,
    learnedHints: learnedState.ranked_hints,
    workspaceStackTags,
    now,
  });

  if (passResult.stopped) {
    return state;
  }

  for (const proposal of passResult.generatedProposals) {
    upsertSelfProposal(state, proposal as ProposedImprovement);
  }

  const afterPendingIds = new Set(state.proposals.filter((p) => p.status === 'pending').map((p) => p.id));
  let newProposals = 0;
  for (const id of afterPendingIds) {
    if (!beforePendingIds.has(id)) newProposals++;
  }
  const reviewedCount = state.proposals.filter((p) => p.status !== 'pending').length;
  const summary =
    `${newProposals} new proposal${newProposals === 1 ? '' : 's'}` +
    (reviewedCount > 0 ? ` · Reviewed: ${reviewedCount}` : '');

  state.last_audit_at_ms = now;
  state.target_workflow = passResult.targetWorkflow;
  state.workflow_match_summary = passResult.workflowMatchSummary;
  state.workflow_graph = passResult.workflowGraph;
  state.workflow_graphs = passResult.workflowGraphs;
  state.memory_matches = passResult.memoryMatches;
  state.thinking_trace = passResult.thinkingTrace;
  state.run_status = 'completed';
  state.progress_percent = 100;
  state.stage_label = 'Synthesize Gated Action: proposals ready (gated behind Apply / Dismiss)';
  state.last_run_summary = summary;
  return saveSelfImprovementsState(state);
}

let postCorrectionTimer: number | null = null;

function recordSelfCorrectionInBrowser(
  promptPattern: string,
  wrongIntent: string,
  expectedIntent: string,
): SelfImprovementsState {
  const state = loadSelfImprovementsState();
  if (!state.self_improvement_enabled || engineState === 'PAUSED') {
    return state;
  }
  const pattern = promptPattern.trim().replace(/\s+/g, ' ').slice(0, 120).toLowerCase();
  const wrong = wrongIntent.trim().slice(0, 48);
  const expected = expectedIntent.trim().slice(0, 48);
  if (!pattern || !wrong || !expected) return state;

  const beforePendingIds = new Set(state.proposals.filter((p) => p.status === 'pending').map((p) => p.id));
  const now = Date.now();
  const existing = state.corrections.find(
    (c) => c.prompt_pattern === pattern && c.wrong_intent === wrong && c.expected_intent === expected,
  );
  let count = 1;
  if (existing) {
    existing.count += 1;
    existing.updated_at_ms = now;
    count = existing.count;
  } else {
    state.corrections.push({
      prompt_pattern: pattern,
      wrong_intent: wrong,
      expected_intent: expected,
      count: 1,
      updated_at_ms: now,
    });
    state.corrections.sort((a, b) => b.count - a.count || b.updated_at_ms - a.updated_at_ms);
  }

  if (count >= 2 || expected === 'AnswerOnly') {
    upsertSelfProposal(state, {
      id: `rule:${wrong.toLowerCase()}:${expected.toLowerCase()}:${shortHashHex(pattern)}`,
      kind: 'intent_rule',
      title: `Route "${pattern}" to ${expected} instead of ${wrong}`,
      target_path: 'local_paths/rom_cache/learned_patterns.json',
      line: null,
      rationale: `Recorded ${count} user correction(s) steering "${pattern}" away from ${wrong}.`,
      suggested_patch: `Add rejected-intent guard: pattern="${pattern}", block=${wrong}, prefer=${expected}.`,
      draft_diff: `--- a/local_paths/rom_cache/learned_patterns.json\n+++ b/local_paths/rom_cache/learned_patterns.json\n+  // Guard: pattern="${pattern}" block=${wrong} -> prefer=${expected}`,
      memory_classification: 'matched_existing',
      score: 85 + Math.min(5, count) * 3,
      status: 'pending',
      source: 'correction_loop',
      created_at_ms: now,
    });
  }

  const { ws, filesMap } = collectAllowedWorkspaceFilesMap();
  const workspaceStackTags =
    ws.id === 'default_ws' || ws.platform === 'windows'
      ? ['rust', 'tauri', 'ipc', 'webview', 'desktop']
      : [];
  const passResult = runBoundedThinkingPass({
    enabled: state.self_improvement_enabled,
    paused: false,
    filesMap,
    workspaceId: ws.id,
    workspaceName: ws.name || ws.id,
    webWorkflows: loadWebWorkflowEntries(),
    existingProposals: state.proposals,
    corrections: state.corrections,
    learnedHints: learnedState.ranked_hints,
    workspaceStackTags,
    now,
  });

  if (!passResult.stopped) {
    state.target_workflow = passResult.targetWorkflow;
    state.workflow_match_summary = passResult.workflowMatchSummary;
    state.workflow_graph = passResult.workflowGraph;
    state.workflow_graphs = passResult.workflowGraphs;
    state.memory_matches = passResult.memoryMatches;
    state.thinking_trace = passResult.thinkingTrace;
  }

  let newProposals = 0;
  for (const p of state.proposals) {
    if (p.status === 'pending' && !beforePendingIds.has(p.id)) newProposals++;
  }
  const reviewedCount = state.proposals.filter((p) => p.status !== 'pending').length;
  const finalSummary =
    `${newProposals} new proposal${newProposals === 1 ? '' : 's'}` +
    (reviewedCount > 0 ? ` · Reviewed: ${reviewedCount}` : '');

  state.last_audit_at_ms = now;
  state.run_status = 'running';
  state.progress_percent = 50;
  state.stage_label = 'Check Internal Memory: querying local workflows...';
  state.last_run_summary = finalSummary;
  const runningState = saveSelfImprovementsState(state);

  if (typeof window !== 'undefined') {
    if (postCorrectionTimer !== null) {
      window.clearTimeout(postCorrectionTimer);
    }
    postCorrectionTimer = window.setTimeout(() => {
      const mid = loadSelfImprovementsState();
      if (!mid.self_improvement_enabled || engineState === 'PAUSED') return;
      saveSelfImprovementsState({
        ...mid,
        run_status: 'running',
        progress_percent: 75,
        stage_label: 'Reason About Self-Transfer: evaluating workflow gains...',
      });
      postCorrectionTimer = window.setTimeout(() => {
        postCorrectionTimer = null;
        const latest = loadSelfImprovementsState();
        if (!latest.self_improvement_enabled || engineState === 'PAUSED') return;
        saveSelfImprovementsState({
          ...latest,
          last_audit_at_ms: Date.now(),
          run_status: 'completed',
          progress_percent: 100,
          stage_label: 'Synthesize Gated Action: proposals ready (gated behind Apply / Dismiss)',
          last_run_summary: finalSummary,
        });
      }, 280);
    }, 260);
  }

  return runningState;
}

function applySelfImprovementProposalInBrowser(proposalId: string): SelfImprovementsState {
  const state = loadSelfImprovementsState();
  const prop = state.proposals.find((p) => p.id === proposalId);
  if (!prop || prop.status !== 'pending') return state;

  if (prop.kind === 'intent_rule') {
    recordRejectedIntentInternal(prop.title, 'previous_intent', 'user_approved_rule');
  } else if (prop.target_path && prop.target_path !== 'local_paths/rom_cache/learned_patterns.json') {
    const ws = activeWorkspace();
    const files = activeFiles();
    const changes = activeChanges();
    const prefix = `local_paths/workspaces/${ws.id}/`;
    if (prop.target_path in files && checkPathAllowed(`${prefix}${prop.target_path}`)) {
      const fullPath = `${prefix}${prop.target_path}`;
      const before = files[prop.target_path];
      if (!changes[fullPath]) {
        changes[fullPath] = [before, before];
        savePersistedState(persisted);
      }
    }
  }

  prop.status = 'applied';
  const reviewedCount = state.proposals.filter((p) => p.status !== 'pending').length;
  state.last_run_summary = `0 new proposals · Reviewed: ${reviewedCount}`;
  return saveSelfImprovementsState(state);
}

function dismissSelfImprovementProposalInBrowser(proposalId: string): SelfImprovementsState {
  const state = loadSelfImprovementsState();
  const prop = state.proposals.find((p) => p.id === proposalId);
  if (!prop) return state;
  prop.status = 'dismissed';
  const reviewedCount = state.proposals.filter((p) => p.status !== 'pending').length;
  state.last_run_summary = `0 new proposals · Reviewed: ${reviewedCount}`;
  return saveSelfImprovementsState(state);
}

export async function invokeWebHost<T>(command: string, args: Record<string, unknown> = {}): Promise<T> {
  switch (command) {
    case 'get_snapshot':
      return getSnapshot() as T;

    case 'runtime_readiness': {
      const lang = activeWorkspace().default_lang;
      const ramOk = persisted.max_ram_mb >= MODEL_RAM_MB;
      const ready = engineState === 'RUNNING' && ramOk && SUPPORTED_LANGS.has(lang);
      const readiness: RuntimeReadiness = {
        weights_loaded: engineState !== 'OFF',
        vocab_ready: engineState !== 'OFF',
        rulebooks_present: SUPPORTED_LANGS.has(lang),
        ram_budget_ok: ramOk,
        ready,
        message: ready ? 'Ready' : 'Turn on the engine to enable local inference.',
      };
      return readiness as T;
    }

    case 'release_readiness_summary': {
      const lang = activeWorkspace().default_lang;
      const ramOk = persisted.max_ram_mb >= MODEL_RAM_MB;
      const ready = engineState === 'RUNNING' && ramOk && SUPPORTED_LANGS.has(lang);
      const summary: ReleaseReadinessSummary = {
        ready,
        notice: ready
          ? 'Windows build ready'
          : !SUPPORTED_LANGS.has(lang)
            ? 'No local rulebook is available for this workspace language.'
            : !ramOk
              ? 'Increase Max RAM to verify readiness.'
              : engineState === 'PAUSED'
                ? 'Engine paused'
                : 'Build checks passed · Engine off',
      };
      return summary as T;
    }

    case 'set_engine_power':
      return handleSetEnginePower(String(args.action ?? '')) as T;

    case 'set_engine_ram_cap':
      return handleSetEngineRamCap(Number(args.cap ?? 1024)) as T;

    case 'workspace_action':
      return handleWorkspaceAction((args.action as Record<string, unknown>) ?? {}) as T;

    case 'handle_chat_message':
      return (await handleChatMessage(
        Number(args.requestId ?? 0),
        String(args.prompt ?? ''),
        (args.activeFilePath as string | null) ?? null,
      )) as T;

    case 'cancel_chat_message':
      cancelledRequests.add(Number(args.requestId ?? 0));
      return undefined as T;

    case 'get_batch_review': {
      const wsId = activeWorkspace().id;
      const summary: BatchReviewSummary | null =
        pendingBatch && pendingBatch.workspace === wsId
          ? { revision: pendingBatch.revision, paths: [...pendingBatch.paths], workspace: pendingBatch.workspace }
          : null;
      return summary as T;
    }

    case 'resolve_batch_review':
      return resolveBatchReview(
        Number(args.revision ?? 0),
        Boolean(args.apply),
        Array.isArray(args.dirtyPaths) ? args.dirtyPaths.map(String) : [],
      ) as T;

    case 'pick_local_folder':
      return (await pickLocalFolderInBrowser()) as T;

    case 'read_local_file':
      return (await readLocalFileInBrowser(String(args.relativePath ?? ''))) as T;

    case 'scan_project_diagnostics':
      return (await scanProjectDiagnosticsInBrowser(Boolean(args.useLocalFolder))) as T;

    case 'self_learning_status': {
      const locale = detectReplyLocale(String(args.prompt ?? 'self learning status'));
      return {
        summary: getLearnedSummary(),
        message: formatSelfLearningStatus(locale),
      } as T;
    }

    case 'record_typo_correction':
      return recordTypoCorrectionInternal(
        String(args.typo ?? ''),
        String(args.canonical ?? ''),
        Boolean(args.confirmed ?? true),
      ) as T;

    case 'record_rejected_intent':
      return recordRejectedIntentInternal(
        String(args.promptPattern ?? ''),
        String(args.wrongIntent ?? ''),
        String(args.preferredIntent ?? ''),
      ) as T;

    case 'record_diff_decision':
      return recordDiffDecisionInternal(
        (String(args.decision ?? 'rejected') as DiffFeedbackDecision),
        String(args.scope ?? activeWorkspace().id),
      ) as T;

    case 'record_baseline_regression':
      return recordBaselineRegressionInternal(
        String(args.metricName ?? 'runtime'),
        String(args.detailNote ?? ''),
      ) as T;

    case 'get_self_improvement_enabled':
      return loadSelfImprovementEnabled() as T;

    case 'set_self_improvement_enabled':
      return setSelfImprovementEnabledInBrowser(Boolean(args.enabled)) as T;

    case 'get_self_improvements_state':
      return loadSelfImprovementsState() as T;

    case 'run_self_improvement_check':
      return runSelfImprovementAuditInBrowser() as T;

    case 'record_self_correction':
      return recordSelfCorrectionInBrowser(
        String(args.promptPattern ?? ''),
        String(args.wrongIntent ?? ''),
        String(args.expectedIntent ?? ''),
      ) as T;

    case 'apply_self_improvement_proposal':
      return applySelfImprovementProposalInBrowser(String(args.proposalId ?? '')) as T;

    case 'dismiss_self_improvement_proposal':
      return dismissSelfImprovementProposalInBrowser(String(args.proposalId ?? '')) as T;

    case 'get_training_internet_enabled':
      return loadTrainingInternetEnabled() as T;

    case 'set_training_internet_enabled':
      return saveTrainingInternetEnabled(Boolean(args.enabled)) as T;

    case 'list_web_workflows':
      return loadWebWorkflowEntries() as T;

    case 'learn_web_workflow':
      return (await learnWebWorkflowInBrowser(
        String(args.url ?? ''),
        args.excerpt ? String(args.excerpt) : undefined,
      )) as T;

    case 'reindex_web_workflow':
      return (await learnWebWorkflowInBrowser(String(args.url ?? ''))) as T;

    case 'remove_web_workflow':
      return removeWebWorkflowInBrowser(String(args.url ?? '')) as T;

    case 'research_web_topic':
      return (await researchTopicInBrowser(
        String(args.query ?? ''),
        args.notes ? String(args.notes) : undefined,
      )) as T;

    case 'learn_repo_snippets':
      return learnRepoSnippetsInBrowser(
        String(args.url ?? ''),
        Array.isArray(args.snippets) ? (args.snippets as RepoFileSnippet[]) : [],
      ) as T;

    case 'get_latest_thinking': {
      const si = loadSelfImprovementsState();
      if (!si.thinking_trace) return null as T;
      return {
        id: `think-web-${si.last_audit_at_ms ?? Date.now()}`,
        prompt_summary: si.stage_label || 'Latest workspace reasoning trace',
        locale: 'en',
        resolved_prompt: si.stage_label || '',
        intent_kind: 'SelfAudit',
        confidence: 80,
        risk_level: 'low',
        negated_or_guarded: false,
        blocked_reason: null,
        critique_notes: [si.thinking_trace.stopped_reason ?? 'No safety or policy conflicts detected.'],
        refined_plan: si.thinking_trace.steps.map((s) => s.title),
        reflection_lesson: si.last_run_summary ?? null,
        stages: si.thinking_trace.steps.map((s) => ({
          stage: s.step,
          key: s.key,
          title: s.title,
          summary: s.summary,
          highlights: s.highlights,
        })),
        created_at_ms: si.last_audit_at_ms ?? Date.now(),
      } as T;
    }

    case 'get_dataset_stats':
      return {
        verified_total: 0,
        rejected_total: 0,
        train_count: 0,
        val_count: 0,
        by_language: {},
        by_human_lang: {},
        malformed_lines: 0,
      } as T;

    case 'get_auto_learning_status': {
      const si = loadSelfImprovementsState();
      const summary = getLearnedSummary();
      return {
        weights_frozen: summary.weights_frozen,
        self_improvement_enabled: si.self_improvement_enabled,
        training_internet_enabled: loadTrainingInternetEnabled(),
        mined_rules_count: 0,
        session_turn_count: 0,
        active_file: null,
        last_error_code: null,
        dataset: {
          verified_total: 0,
          rejected_total: 0,
          train_count: 0,
          val_count: 0,
          by_language: {},
          by_human_lang: {},
          malformed_lines: 0,
        },
        recent_rules: [],
        latest_thinking_id: si.thinking_trace ? `think-web-${si.last_audit_at_ms ?? 0}` : null,
      } as T;
    }

    case 'run_self_search_upgrade': {
      const updated = runSelfImprovementAuditInBrowser();
      const summary = getLearnedSummary();
      return {
        internal_findings: updated.proposals.slice(0, 12).map((p) => ({
          id: p.id,
          category: p.kind,
          title: p.title,
          target_path: p.target_path,
          line: p.line ?? 1,
          rationale: p.rationale,
          old_snippet: null,
          new_snippet: null,
          score: p.score,
        })),
        staged_proposals: updated.proposals.filter((p) => p.status === 'pending').length,
        external_learn: {
          internet_enabled: loadTrainingInternetEnabled(),
          learned: [],
          skipped: [],
          errors: [],
          notes: [],
        },
        status: {
          weights_frozen: summary.weights_frozen,
          self_improvement_enabled: updated.self_improvement_enabled,
          training_internet_enabled: loadTrainingInternetEnabled(),
          mined_rules_count: 0,
          session_turn_count: 0,
          active_file: null,
          last_error_code: null,
          dataset: {
            verified_total: 0,
            rejected_total: 0,
            train_count: 0,
            val_count: 0,
            by_language: {},
            by_human_lang: {},
            malformed_lines: 0,
          },
          recent_rules: [],
          latest_thinking_id: updated.thinking_trace ? `think-web-${updated.last_audit_at_ms ?? 0}` : null,
        },
      } as T;
    }

    default:
      throw new Error(`Unsupported command: ${command}`);
  }
}
