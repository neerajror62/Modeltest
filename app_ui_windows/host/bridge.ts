/** Desktop workbench contract over embedded Tauri IPC with web fallback. */
import {
  STACK_ARCHITECTURE_TAGS,
  deduplicateWorkflowSteps,
  extractStackArchitectureTags,
  extractWorkspaceStackTags,
  type CompactWorkflowGraph,
  type InternalMemoryMatch,
  type MemoryMatchClassification,
  type StackArchitectureTag,
  type ThinkingTrace,
  type ThinkingTraceStep,
  type ThinkingTraceStepKey,
  type WorkflowMatchSummary,
} from '../src/state/selfImprovementReasoning';

export {
  STACK_ARCHITECTURE_TAGS,
  deduplicateWorkflowSteps,
  extractStackArchitectureTags,
  extractWorkspaceStackTags,
};

export type {
  CompactWorkflowGraph,
  InternalMemoryMatch,
  MemoryMatchClassification,
  StackArchitectureTag,
  ThinkingTrace,
  ThinkingTraceStep,
  ThinkingTraceStepKey,
  WorkflowMatchSummary,
};

export interface WorkspaceSummary {
  id: string;
  name: string;
  platform: string;
  default_lang: string;
  isolated: boolean;
}

export interface PluginSummary {
  id: string;
  name: string;
  version: string;
  enabled: boolean;
  capabilities: string[];
}

export interface HostSnapshot {
  engine_state: 'OFF' | 'RUNNING' | 'PAUSED';
  max_ram_mb: number;
  used_ram_mb: number;
  restricted_paths: string[];
  active_workspace_id: string;
  dirty_count: number;
  workspaces: WorkspaceSummary[];
  plugins: PluginSummary[];
}

export interface FileTreeNode {
  name: string;
  path: string;
  type: 'dir' | 'file';
  children?: FileTreeNode[];
}

export interface DiffLine {
  kind: 'context' | 'added' | 'removed';
  old_line: number | null;
  new_line: number | null;
  text: string;
}

export interface FileDiff {
  relative_path: string;
  created_at: string;
  additions: number;
  deletions: number;
  lines: DiffLine[];
}

export interface ExportManifest {
  workspace_id: string;
  generated_at: string;
  included_files: Array<{
    relative_path: string;
    bytes: number;
  }>;
  excluded_count: number;
  redacted_entries: number;
}

type DesktopInvoke = <T>(command: string, args?: Record<string, unknown>) => Promise<T>;

async function callWebHost<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  const { invokeWebHost } = await import('./webHostStub');
  return invokeWebHost<T>(command, args);
}

export async function invokeDesktop<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  const invoke = (window as Window & { __TAURI__?: { core?: { invoke: DesktopInvoke } } }).__TAURI__?.core?.invoke;
  return invoke ? invoke<T>(command, args) : callWebHost<T>(command, args);
}

export type DesktopEntry = Omit<FileTreeNode, 'type' | 'children'> & {
  kind: FileTreeNode['type'];
  children: DesktopEntry[];
};

export interface RuntimeReadiness {
  weights_loaded: boolean;
  vocab_ready: boolean;
  rulebooks_present: boolean;
  ram_budget_ok: boolean;
  ready: boolean;
  message: string;
}

export interface ReleaseReadinessSummary {
  ready: boolean;
  notice: string;
}

export interface BatchReviewSummary {
  revision: number;
  paths: string[];
  workspace: string;
}

export type BatchReviewStatus = 'applied' | 'cancelled' | 'conflict' | 'unavailable' | 'rolled_back' | 'recovery_required';

export type DiagnosticCategory = 'error' | 'unresolved';

export interface ProjectDiagnostic {
  category: DiagnosticCategory;
  filePath: string;
  line: number;
  reason: string;
}

export interface ProjectScanReport {
  scannedFiles: number;
  errors: ProjectDiagnostic[];
  unresolved: ProjectDiagnostic[];
}

export interface ProjectPurposeSummary {
  primaryDomain: string;
  domainTags: string[];
  subsystems: string[];
  dataFlow: string;
  summaryLine: string;
  readmeExcerpt: string | null;
  manifestNames: string[];
}

export interface FolderWorkflowSummary {
  manifests: string[];
  workflowCommands: string[];
  languageCounts: Record<string, number>;
  entrypoints: string[];
  keyDirectories: string[];
  purpose: ProjectPurposeSummary;
  totalFilesScanned: number;
  truncated: boolean;
}

export interface CratePackageNode {
  name: string;
  manifestPath: string;
  kind: string;
  dependencies: string[];
  members: string[];
}

export interface SubsystemNode {
  name: string;
  role: string;
  fileCount: number;
  sampleFiles: string[];
}

export interface DependencyEdge {
  from: string;
  to: string;
  reason: string;
}

export interface RepoGraph {
  workspaceName: string;
  packages: CratePackageNode[];
  subsystems: SubsystemNode[];
  entrypoints: string[];
  readmeExcerpt: string | null;
  edges: DependencyEdge[];
  purpose: ProjectPurposeSummary;
  languageCounts: Record<string, number>;
  scannedFiles: string[];
  totalFilesScanned: number;
  truncated: boolean;
}

export interface SymbolDecl {
  filePath: string;
  line: number;
  kind: string;
  name: string;
}

export interface CodeMarker {
  filePath: string;
  line: number;
  kind: string;
  excerpt: string;
}

export interface ModuleGap {
  filePath: string;
  kind: string;
  reason: string;
  metric: number;
}

export interface SymbolIndex {
  indexedFiles: number;
  declarations: SymbolDecl[];
  markers: CodeMarker[];
  oversizedFiles: ModuleGap[];
  thinStubs: ModuleGap[];
  missingTests: ModuleGap[];
  missingDocs: ModuleGap[];
  truncated: boolean;
}

export interface ImprovementItem {
  area: string;
  evidence: string;
  recommendation: string;
}

export interface DomainIdeaItem {
  title: string;
  targetArea: string;
  rationale: string;
}

export interface AdvisorReport {
  domain: string;
  evidenceFixes: ImprovementItem[];
  domainIdeas: DomainIdeaItem[];
}

type SettingsReply = { ok: boolean; message?: string; error?: string; snapshot: HostSnapshot };
const workspace = <T>(op: string, fields: Record<string, unknown> = {}) =>
  invokeDesktop<T>('workspace_action', { action: { op, ...fields } });

let requestSequence = 0;

export interface ChatTurnReply {
  ok: boolean;
  reply: string;
  affectedFiles: string[];
  hasDiff: boolean;
}

export type DiffFeedbackDecision = 'accepted' | 'rejected' | 'rolled_back';

export interface SelfLearningSummary {
  weights_frozen: boolean;
  active_typo_rules: number;
  active_rejected_guards: number;
  active_hints: number;
  quarantined_items: number;
  compile_scans: number;
  diffs_accepted: number;
  diffs_rejected: number;
  diff_rollbacks: number;
  baseline_regressions: number;
}

export interface SelfLearningStatusReply {
  summary: SelfLearningSummary;
  message: string;
}

export type WebWorkflowStatus =
  | 'idle'
  | 'fetching'
  | 'researching'
  | 'indexed'
  | 'blocked'
  | 'offline'
  | 'cors_blocked'
  | 'rate_limited';

export interface RepoFileSnapshot {
  path: string;
  language: string;
  imports: string[];
  keySymbols: string[];
  xmlIds: string[];
  codeExcerpt: string;
  content?: string;
}

export interface RepoWorkflowSummary {
  purpose?: string;
  stackLanguages: string[];
  workspaceModules: string[];
  entrypoints: string[];
  dependencyEdges: string[];
  pipelineStages: string[];
  executionFlow?: string[];
  publicSymbols: string[];
  markers: string[];
  filesAnalyzed: number;
  fileTree?: string[];
  fileSnapshots?: RepoFileSnapshot[];
  workflowGraph?: CompactWorkflowGraph | null;
  workflowGraphs?: CompactWorkflowGraph[];
}

export interface RepoFileSnippet {
  path: string;
  content: string;
}

export interface WebWorkflowEntry {
  id: string;
  url: string;
  host: string;
  title: string;
  summary: string;
  headings: string[];
  workflowSteps: string[];
  apiTerms: string[];
  sourceMode: 'web' | 'excerpt' | 'github_repo' | 'topic_research' | 'multi_file';
  repoWorkflow?: RepoWorkflowSummary | null;
  topicQuery?: string | null;
  updatedAtEpochMs: number;
}

export interface WebWorkflowActionReply {
  status: WebWorkflowStatus;
  message: string;
  entry: WebWorkflowEntry | null;
  entries: WebWorkflowEntry[];
  trainingInternetEnabled?: boolean;
}

export interface GitHubRepoTarget {
  owner: string;
  repo: string;
  branch: string | null;
  subpath: string | null;
  isBlob: boolean;
}

const SKIP_REPO_DIRS = new Set([
  'target',
  'node_modules',
  'dist',
  '.git',
  '.github',
  'build',
  'out',
  '.next',
  '.gradle',
  'vendor',
  '__pycache__',
  '.idea',
  '.vscode',
]);

const SKIP_REPO_FILES = new Set([
  'cargo.lock',
  'package-lock.json',
  'pnpm-lock.yaml',
  'yarn.lock',
  'bun.lockb',
  'poetry.lock',
  'composer.lock',
  'gradle.lockfile',
  'go.sum',
]);

const SKIP_REPO_EXTS = [
  '.png', '.jpg', '.jpeg', '.gif', '.webp', '.ico', '.svg', '.bmp',
  '.mp4', '.mov', '.mkv', '.avi', '.webm', '.mp3', '.wav', '.flac', '.ogg',
  '.zip', '.tar', '.gz', '.bz2', '.7z', '.so', '.dll', '.exe', '.dylib',
  '.a', '.lib', '.o', '.obj', '.bin', '.pdf', '.wasm', '.gguf', '.safetensors',
  '.onnx', '.ttf', '.otf', '.woff', '.woff2', '.jar', '.apk', '.aar',
];

const MANIFEST_NAMES = new Set([
  'cargo.toml',
  'package.json',
  'build.gradle',
  'build.gradle.kts',
  'settings.gradle',
  'settings.gradle.kts',
  'cmakelists.txt',
  'pyproject.toml',
  'go.mod',
]);

const ENTRYPOINT_NAMES = new Set([
  'main.rs',
  'lib.rs',
  'main.kt',
  'mainactivity.kt',
  'mainactivity.java',
  'main.java',
  'main.ts',
  'main.tsx',
  'app.tsx',
  'index.ts',
  'index.tsx',
  'index.js',
  'main.py',
  'main.go',
  'main.cpp',
  'main.c',
  'androidmanifest.xml',
  'readme.md',
]);

const SOURCE_EXTS = [
  '.rs', '.kt', '.kts', '.java', '.gradle', '.ts', '.tsx', '.js', '.py', '.c', '.cc', '.cpp', '.h', '.hpp', '.go', '.xml', '.json',
];

export const MAX_REPO_FILES = 64;
export const MAX_REPO_FILE_BYTES = 64 * 1024;
export const MAX_FILE_SNAPSHOTS = 64;
export const MAX_FILE_TREE_PATHS = 250;
export const MAX_SEARCH_RESULTS = 6;

export function stableWorkflowId(key: string): string {
  let hash = 0x811c9dc5;
  for (let i = 0; i < key.length; i++) {
    hash ^= key.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193) >>> 0;
  }
  return `wf_${hash.toString(16).padStart(8, '0')}`;
}

export function shouldSkipRepoPath(path: string): boolean {
  const lower = path.replace(/\\/g, '/').toLowerCase();
  const parts = lower.split('/').filter(Boolean);
  if (parts.length === 0 || parts.some((p) => p === '.' || p === '..')) return true;
  if (parts.slice(0, -1).some((d) => SKIP_REPO_DIRS.has(d))) return true;
  const fileName = parts[parts.length - 1];
  if (SKIP_REPO_FILES.has(fileName)) return true;
  return SKIP_REPO_EXTS.some((ext) => fileName.endsWith(ext));
}

export function repoFilePriority(path: string): number | null {
  if (shouldSkipRepoPath(path)) return null;
  const norm = path.replace(/\\/g, '/');
  const lower = norm.toLowerCase();
  const fileName = lower.split('/').pop() ?? lower;
  if (MANIFEST_NAMES.has(fileName)) return 0;
  if (ENTRYPOINT_NAMES.has(fileName)) return 1;
  if (SOURCE_EXTS.some((ext) => lower.endsWith(ext))) return 2;
  if (fileName.endsWith('.md')) return 3;
  return null;
}

export function parseGitHubRepoTarget(rawUrl: string): GitHubRepoTarget | null {
  const trimmed = rawUrl.trim();
  if (!trimmed.toLowerCase().startsWith('https://')) return null;
  const rawPath = (trimmed.slice('https://'.length).split(/[?#]/, 1)[0] ?? '');
  if (rawPath.includes('..') || rawPath.includes('\\')) return null;
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    return null;
  }
  if (parsed.protocol !== 'https:' || parsed.username || parsed.password) return null;
  const host = parsed.hostname.replace(/^\[|\]$/g, '').replace(/\.$/, '').toLowerCase();
  if (host !== 'github.com') return null;
  const segments = parsed.pathname.split('/').filter(Boolean);
  if (segments.length < 2 || segments.some((s) => s === '.' || s === '..')) return null;
  const owner = segments[0];
  const repo = segments[1].replace(/\.git$/i, '');
  if (!owner || !repo) return null;

  if (segments.length === 2) {
    return { owner, repo, branch: null, subpath: null, isBlob: false };
  }
  if (segments.length >= 4 && segments[2] === 'tree') {
    return {
      owner,
      repo,
      branch: segments[3],
      subpath: segments.length > 4 ? segments.slice(4).join('/') : null,
      isBlob: false,
    };
  }
  if (segments.length >= 5 && segments[2] === 'blob') {
    return {
      owner,
      repo,
      branch: segments[3],
      subpath: segments.slice(4).join('/'),
      isBlob: true,
    };
  }
  return null;
}

export function selectGitHubTreePaths(
  treeJson: string,
  subpath?: string | null,
  maxFiles = MAX_REPO_FILES,
): string[] {
  let parsed: { tree?: Array<{ path?: string; type?: string; size?: number }> };
  try {
    parsed = JSON.parse(treeJson) as { tree?: Array<{ path?: string; type?: string; size?: number }> };
  } catch {
    return [];
  }
  if (!Array.isArray(parsed.tree)) return [];
  const prefix = subpath?.replace(/^\/+|\/+$/g, '').toLowerCase() || null;
  const ranked: Array<{ priority: number; len: number; path: string }> = [];
  for (const item of parsed.tree) {
    if (item.type !== 'blob' || typeof item.path !== 'string') continue;
    if (typeof item.size === 'number' && item.size > MAX_REPO_FILE_BYTES * 3) continue;
    const clean = item.path.replace(/\\/g, '/');
    if (prefix) {
      const low = clean.toLowerCase();
      if (low !== prefix && !low.startsWith(`${prefix}/`)) continue;
    }
    const priority = repoFilePriority(clean);
    if (priority !== null) {
      ranked.push({ priority, len: clean.length, path: clean });
    }
  }
  ranked.sort((a, b) => a.priority - b.priority || a.len - b.len || a.path.localeCompare(b.path));
  return ranked.slice(0, maxFiles).map((r) => r.path);
}

/**
 * Extracts the filtered recursive file list from GitHub's git/trees JSON API
 * (excluding target/, node_modules/, .git/, build/, lockfiles, and binaries)
 * so the full folder structure is preserved even when some files are not fetched.
 */
export function selectGitHubFullFileTree(
  treeJson: string,
  subpath?: string | null,
  maxPaths = MAX_FILE_TREE_PATHS,
): string[] {
  let parsed: { tree?: Array<{ path?: string; type?: string }> };
  try {
    parsed = JSON.parse(treeJson) as { tree?: Array<{ path?: string; type?: string }> };
  } catch {
    return [];
  }
  if (!Array.isArray(parsed.tree)) return [];
  const prefix = subpath?.replace(/^\/+|\/+$/g, '').toLowerCase() || null;
  const out: string[] = [];
  for (const item of parsed.tree) {
    if (item.type !== 'blob' || typeof item.path !== 'string') continue;
    const clean = item.path.replace(/\\/g, '/').replace(/^\/+/, '');
    if (prefix) {
      const low = clean.toLowerCase();
      if (low !== prefix && !low.startsWith(`${prefix}/`)) continue;
    }
    if (shouldSkipRepoPath(clean)) continue;
    if (!out.includes(clean)) {
      out.push(clean);
      if (out.length >= maxPaths) break;
    }
  }
  out.sort((a, b) => a.localeCompare(b));
  return out;
}

function repoLanguageForPath(path: string): string {
  const lower = path.toLowerCase();
  if (lower.endsWith('.rs') || lower.endsWith('cargo.toml')) return 'rust';
  if (lower.endsWith('.kt') || lower.endsWith('.kts') || lower.endsWith('.gradle')) return 'kotlin/gradle';
  if (lower.endsWith('.java')) return 'java';
  if (lower.endsWith('.ts') || lower.endsWith('.tsx')) return 'typescript';
  if (lower.endsWith('.js') || lower.endsWith('package.json')) return 'javascript';
  if (lower.endsWith('.py') || lower.endsWith('pyproject.toml')) return 'python';
  if (
    lower.endsWith('.c') ||
    lower.endsWith('.cc') ||
    lower.endsWith('.cpp') ||
    lower.endsWith('.h') ||
    lower.endsWith('.hpp') ||
    lower.endsWith('cmakelists.txt')
  ) {
    return 'c/c++';
  }
  if (lower.endsWith('.go') || lower.endsWith('go.mod')) return 'go';
  if (lower.endsWith('.xml')) return 'xml';
  return 'docs';
}

function pushUniqueCapped(list: string[], value: string, maxLen: number): void {
  const trimmed = value.trim();
  if (!trimmed || list.length >= maxLen) return;
  if (!list.some((x) => x.toLowerCase() === trimmed.toLowerCase())) {
    list.push(trimmed.length > 120 ? `${trimmed.slice(0, 120)}…` : trimmed);
  }
}

const MAX_SNAPSHOT_LINES = 120;
const MAX_SNAPSHOT_CHARS = 3200;
const MAX_SNAPSHOT_IMPORTS = 10;
const MAX_SNAPSHOT_SYMBOLS = 10;
const MAX_SNAPSHOT_XML_IDS = 12;

const ANDROID_LAYOUT_TAGS = new Set([
  'LinearLayout',
  'ConstraintLayout',
  'RelativeLayout',
  'FrameLayout',
  'ScrollView',
  'CoordinatorLayout',
  'RecyclerView',
  'SurfaceView',
  'TextureView',
  'VideoView',
  'activity',
  'manifest',
  'application',
  'service',
]);

function boundedLineExcerpt(text: string, maxLines = MAX_SNAPSHOT_LINES, maxChars = MAX_SNAPSHOT_CHARS): string {
  const lines = text.split(/\r?\n/).slice(0, maxLines);
  const out: string[] = [];
  let used = 0;
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    const sep = i > 0 ? 1 : 0;
    if (i > 0 && used + sep + line.length > maxChars) break;
    if (used + sep + line.length > maxChars) {
      out.push(line.slice(0, Math.max(0, maxChars - used - sep)));
      break;
    }
    out.push(line);
    used += sep + line.length;
  }
  return out.join('\n');
}

function extractXmlAndLayoutRefs(line: string, lowerPath: string, out: string[]): void {
  if (lowerPath.endsWith('.xml')) {
    const tagMatch = line.match(/^<([A-Za-z0-9_.:]+)/);
    if (tagMatch) {
      const shortTag = tagMatch[1].split('.').pop() ?? tagMatch[1];
      if (ANDROID_LAYOUT_TAGS.has(shortTag)) {
        pushUniqueCapped(out, `layout:${shortTag}`, MAX_SNAPSHOT_XML_IDS);
      }
    }
    const idMatches = line.matchAll(/@\+?id\/([A-Za-z0-9_]+)/g);
    for (const m of idMatches) {
      if (m[1]) pushUniqueCapped(out, `@id/${m[1]}`, MAX_SNAPSHOT_XML_IDS);
    }
    if (lowerPath.endsWith('androidmanifest.xml')) {
      const nameMatch = line.match(/android:name="([^"]{1,64})"/);
      if (nameMatch?.[1]) {
        pushUniqueCapped(out, nameMatch[1], MAX_SNAPSHOT_XML_IDS);
      }
    }
  } else {
    const rMatches = line.matchAll(/R\.(layout|id)\.([A-Za-z0-9_]+)/g);
    for (const m of rMatches) {
      if (m[1] && m[2]) pushUniqueCapped(out, `R.${m[1]}.${m[2]}`, MAX_SNAPSHOT_XML_IDS);
    }
  }
}

function extractReadmePurposeAndHeadings(files: RepoFileSnippet[]): {
  purpose: string;
  readmeHeadings: string[];
} {
  const readme = files.find((f) => {
    const base = f.path.replace(/\\/g, '/').toLowerCase().split('/').pop() ?? '';
    return base === 'readme.md' || base === 'readme.markdown' || base === 'readme.txt';
  });
  if (!readme) return { purpose: '', readmeHeadings: [] };

  const lines = readme.content.slice(0, MAX_REPO_FILE_BYTES).split(/\r?\n/);
  const readmeHeadings: string[] = [];
  let purpose = '';

  for (const raw of lines) {
    const line = raw.trim();
    if (!line || line.startsWith('![') || line.startsWith('[![') || line.startsWith('<img') || line.startsWith('<p align')) {
      continue;
    }
    if (line.startsWith('#')) {
      const heading = line.replace(/^#+\s*/, '').replace(/[`*_~]/g, '').trim();
      if (heading.length >= 3 && heading.length <= 64) {
        const lower = heading.toLowerCase();
        if (!['table of contents', 'license', 'contributing', 'badges', 'sponsor', 'sponsors'].includes(lower)) {
          pushUniqueCapped(readmeHeadings, heading, 6);
        }
      }
      continue;
    }
    if (!purpose && !line.startsWith('```') && !line.startsWith('|') && !line.startsWith('---') && line.length >= 24) {
      const cleaned = line
        .replace(/\[([^\]]+)\]\([^)]+\)/g, '$1')
        .replace(/[`*_~]/g, '')
        .replace(/<[^>]+>/g, '')
        .replace(/\s+/g, ' ')
        .trim();
      if (cleaned.length >= 20 && !cleaned.toLowerCase().startsWith('license')) {
        purpose = cleaned.length > 160 ? `${cleaned.slice(0, 160)}…` : cleaned;
      }
    }
  }
  return { purpose, readmeHeadings };
}

export function extractRepoWorkflowSummary(
  files: RepoFileSnippet[],
  fullFileTree?: string[],
): {
  repoWorkflow: RepoWorkflowSummary;
  headings: string[];
  workflowSteps: string[];
  apiTerms: string[];
} {
  const langCounts = new Map<string, number>();
  const workspaceModules: string[] = [];
  const entrypoints: string[] = [];
  const dependencyEdges: string[] = [];
  const pipelineStages: string[] = [];
  const publicSymbols: string[] = [];
  const markers: string[] = [];
  const apiTerms: string[] = [];
  const snapshotCandidates: Array<{ rank: number; snapshot: RepoFileSnapshot }> = [];

  let hasIngest = false;
  let hasDecode = false;
  let hasTransform = false;
  let hasOutput = false;

  const limited = files.slice(0, MAX_REPO_FILES);
  for (const file of limited) {
    const path = file.path.replace(/\\/g, '/');
    const lowerPath = path.toLowerCase();
    const fileName = lowerPath.split('/').pop() ?? lowerPath;
    const lang = repoLanguageForPath(path);
    if (lang !== 'docs') {
      langCounts.set(lang, (langCounts.get(lang) ?? 0) + 1);
    }

    const parts = path.split('/').filter(Boolean);
    if (parts.length >= 2) {
      if (['crates', 'packages', 'modules', 'app'].includes(parts[0])) {
        pushUniqueCapped(workspaceModules, `${parts[0]}/${parts[1]}`, 10);
      } else if (parts[0] !== 'src') {
        pushUniqueCapped(workspaceModules, parts[0], 10);
      }
    }
    const isEntrypoint = repoFilePriority(path) === 1 && !fileName.endsWith('.md');
    if (isEntrypoint) {
      pushUniqueCapped(entrypoints, path, 8);
    }

    const bounded = file.content.slice(0, MAX_REPO_FILE_BYTES);
    const lowerContent = bounded.toLowerCase();
    if (
      lowerPath.includes('ingest') ||
      lowerPath.includes('input') ||
      lowerPath.includes('loader') ||
      lowerContent.includes('read_to_string') ||
      lowerContent.includes('mediaextractor') ||
      lowerContent.includes('fetch(')
    ) {
      hasIngest = true;
    }
    if (
      lowerPath.includes('codec') ||
      lowerPath.includes('demux') ||
      lowerPath.includes('decode') ||
      lowerPath.includes('parse') ||
      lowerContent.includes('mediacodec') ||
      lowerContent.includes('serde_json')
    ) {
      hasDecode = true;
    }
    if (
      lowerPath.includes('render') ||
      lowerPath.includes('timeline') ||
      lowerPath.includes('shader') ||
      lowerPath.includes('transform') ||
      lowerContent.includes('wgpu') ||
      lowerContent.includes('vulkan') ||
      lowerContent.includes('surface')
    ) {
      hasTransform = true;
    }
    if (
      lowerPath.includes('export') ||
      lowerPath.includes('mux') ||
      lowerPath.includes('ui') ||
      lowerPath.includes('activity') ||
      lowerPath.includes('screen') ||
      lowerContent.includes('mediamuxer') ||
      lowerContent.includes('invoke(')
    ) {
      hasOutput = true;
    }

    const fileImports: string[] = [];
    const fileSymbols: string[] = [];
    const fileXmlIds: string[] = [];

    const lines = bounded.split(/\r?\n/);
    for (let i = 0; i < lines.length; i++) {
      const line = lines[i].trim();
      const lowerLine = line.toLowerCase();

      if (line.startsWith('mod ')) {
        const modName = line.slice(4).replace(/[;{\s].*$/, '').trim();
        if (modName) {
          pushUniqueCapped(dependencyEdges, `${path} -> ${modName} (mod)`, 10);
          pushUniqueCapped(fileImports, modName, MAX_SNAPSHOT_IMPORTS);
        }
      } else if (line.startsWith('use ') && line.includes('::')) {
        const target = line
          .slice(4)
          .split('::')
          .slice(0, 2)
          .join('::')
          .replace(/[;{*\s].*$/, '');
        if (target) {
          pushUniqueCapped(dependencyEdges, `${path} -> ${target} (use)`, 10);
          pushUniqueCapped(fileImports, target, MAX_SNAPSHOT_IMPORTS);
        }
      } else if (line.startsWith('import ')) {
        const fromMatch = line.match(/from\s+['"]([^'"]+)['"]/);
        const rawTarget = (fromMatch?.[1] ?? line.slice(7)).replace(/['";]/g, '').trim();
        if (rawTarget.length >= 2 && rawTarget.length <= 64) {
          pushUniqueCapped(dependencyEdges, `${path} -> ${rawTarget} (import)`, 10);
          pushUniqueCapped(fileImports, rawTarget, MAX_SNAPSHOT_IMPORTS);
        }
      } else if (lowerLine.startsWith('package ') && !line.includes('{')) {
        const pkg = line.slice(8).replace(/[;\s]+$/g, '').trim();
        if (pkg.length >= 2 && pkg.length <= 64) {
          pushUniqueCapped(fileImports, `pkg:${pkg}`, MAX_SNAPSHOT_IMPORTS);
        }
      }
      if (
        lowerLine.includes('external fun ') ||
        lowerLine.includes('system.loadlibrary') ||
        lowerLine.includes('java_') ||
        lowerLine.includes('jni')
      ) {
        pushUniqueCapped(dependencyEdges, `${path} -> native bridge (JNI)`, 10);
        pushUniqueCapped(apiTerms, 'JNI', 10);
        pushUniqueCapped(fileImports, 'JNI', MAX_SNAPSHOT_IMPORTS);
      }
      if (
        lowerLine.includes('tauri::command') ||
        lowerLine.includes('invoke(') ||
        lowerLine.includes('invokedesktop')
      ) {
        pushUniqueCapped(dependencyEdges, `${path} -> host bridge (IPC)`, 10);
        pushUniqueCapped(fileImports, 'IPC', MAX_SNAPSHOT_IMPORTS);
      }

      extractXmlAndLayoutRefs(line, lowerPath, fileXmlIds);

      const symMatch = line.match(
        /^(?:pub\s+(?:async\s+)?(?:struct|fn|enum|trait)|export\s+(?:default\s+)?(?:async\s+)?(?:function|class|interface|const)|(?:override|private|suspend)\s+fun|struct|enum|class|interface|object|fun|fn|def)\s+([A-Za-z_][A-Za-z0-9_]*)/,
      );
      if (symMatch) {
        const tokens = line.split(/\s+/);
        const isPublicOrMajor =
          line.startsWith('pub ') ||
          line.startsWith('export ') ||
          ['class', 'interface', 'object', 'fun', 'def'].includes(tokens[0] ?? '') ||
          ['override', 'private', 'suspend'].includes(tokens[0] ?? '');
        const kind =
          tokens.filter((w) => !['pub', 'async', 'export', 'default', 'override', 'private', 'suspend'].includes(w))[0] ??
          'symbol';
        const name = symMatch[1];
        if (name.length >= 2) {
          pushUniqueCapped(fileSymbols, `${kind} ${name}`, MAX_SNAPSHOT_SYMBOLS);
          if (isPublicOrMajor) {
            pushUniqueCapped(publicSymbols, `${kind} ${name} (${path}:${i + 1})`, 12);
            pushUniqueCapped(apiTerms, name, 10);
          }
        }
      }

      const marker = extractCommentCodeMarker(line, path);
      if (marker) {
        pushUniqueCapped(
          markers,
          `${path}:${i + 1}: ${marker.excerpt.length > 64 ? `${marker.excerpt.slice(0, 64)}…` : marker.excerpt}`,
          8,
        );
      }
    }

    const snapRank =
      isEntrypoint ||
      lowerPath.includes('activity.') ||
      lowerPath.includes('res/layout/') ||
      fileName === 'androidmanifest.xml' ||
      ['main.rs', 'lib.rs', 'main.kt', 'index.ts', 'app.tsx'].includes(fileName)
        ? 0
        : lang !== 'docs' && repoFilePriority(path) !== 0
          ? 1
          : repoFilePriority(path) === 0
            ? 2
            : 3;
    snapshotCandidates.push({
      rank: snapRank,
      snapshot: {
        path,
        language: lang,
        imports: fileImports,
        keySymbols: fileSymbols,
        xmlIds: fileXmlIds,
        codeExcerpt: boundedLineExcerpt(bounded),
        content: bounded,
      },
    });
  }

  snapshotCandidates.sort((a, b) => a.rank - b.rank || a.snapshot.path.length - b.snapshot.path.length || a.snapshot.path.localeCompare(b.snapshot.path));
  const fileSnapshots = snapshotCandidates.slice(0, MAX_FILE_SNAPSHOTS).map((c) => c.snapshot);

  if (hasIngest) pipelineStages.push('input/ingest');
  if (hasDecode) pipelineStages.push('decode/parse');
  if (hasTransform) pipelineStages.push('transform/render');
  if (hasOutput) pipelineStages.push('output/export/UI');

  const stackLanguages = Array.from(langCounts.entries())
    .sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]))
    .slice(0, 6)
    .map(([lang, count]) => `${lang} (${count})`);

  const { purpose: rawReadmePurpose, readmeHeadings } = extractReadmePurposeAndHeadings(limited);

  const rawExecutionFlow: string[] = [];
  if (entrypoints.length > 0) {
    pushUniqueCapped(rawExecutionFlow, `entry (${entrypoints[0]})`, 6);
  }
  for (const stage of pipelineStages) {
    pushUniqueCapped(rawExecutionFlow, stage, 6);
  }
  if (rawExecutionFlow.length < 3 && dependencyEdges.length > 0) {
    for (const edge of dependencyEdges.slice(0, 3)) {
      const cleanEdge = edge.replace(/\s*\([^)]+\)\s*$/, '').trim();
      pushUniqueCapped(rawExecutionFlow, cleanEdge, 6);
    }
  }
  if (rawExecutionFlow.length < 3 && readmeHeadings.length > 0) {
    for (const h of readmeHeadings.slice(0, 4)) {
      pushUniqueCapped(rawExecutionFlow, h, 6);
    }
  }
  const executionFlow = deduplicateWorkflowSteps(rawExecutionFlow, { maxSteps: 6 });

  const flowChainText = executionFlow.join(' -> ').toLowerCase();
  const stageChainText = pipelineStages.join(' -> ').toLowerCase();
  const cleanReadmePurpose = rawReadmePurpose.trim();
  const readmeLower = cleanReadmePurpose.toLowerCase();
  const readmeRepeatsChain =
    Boolean(cleanReadmePurpose) &&
    (readmeLower.startsWith('how it works:') ||
      (flowChainText.length > 0 && readmeLower.includes(flowChainText)) ||
      (stageChainText.length > 0 && readmeLower.includes(stageChainText)));

  const fallbackPurpose =
    entrypoints.length > 0 || workspaceModules.length > 0
      ? `${stackLanguages[0]?.split(' ')[0] ?? 'Source'} project organized around ${(workspaceModules.slice(0, 3).join(', ') || entrypoints[0] || 'core modules')}.`
      : '';
  const purpose = (!readmeRepeatsChain && cleanReadmePurpose) || fallbackPurpose;

  const headings: string[] = [];
  if (purpose) headings.push(`Purpose: ${purpose}`);
  if (stackLanguages.length > 0) headings.push(`Stack: ${stackLanguages.join(', ')}`);
  if (executionFlow.length > 0) headings.push(`How it works: ${executionFlow.join(' -> ')}`);
  if (entrypoints.length > 0) headings.push(`Entrypoints: ${entrypoints.join(', ')}`);
  for (const h of readmeHeadings.slice(0, 3)) {
    pushUniqueCapped(headings, h, 8);
  }

  const workflowSteps: string[] = [];
  if (purpose) workflowSteps.push(`Purpose: ${purpose}`);
  if (executionFlow.length > 0) workflowSteps.push(`How it works: ${executionFlow.join(' -> ')}`);
  else if (pipelineStages.length > 0) workflowSteps.push(`Pipeline: ${pipelineStages.join(' -> ')}`);
  if (workspaceModules.length > 0) workflowSteps.push(`Modules: ${workspaceModules.join(', ')}`);
  if (dependencyEdges.length > 0) workflowSteps.push(`Key links: ${dependencyEdges.slice(0, 3).join('; ')}`);
  if (publicSymbols.length > 0) workflowSteps.push(`Symbols: ${publicSymbols.slice(0, 3).join(', ')}`);
  if (markers.length > 0) workflowSteps.push(`Markers: ${markers.slice(0, 2).join('; ')}`);

  const fileTree = (fullFileTree && fullFileTree.length > 0
    ? fullFileTree
    : limited.map((f) => f.path.replace(/\\/g, '/').replace(/^\/+/, ''))
  ).slice(0, MAX_FILE_TREE_PATHS);

  const flowSteps = deduplicateWorkflowSteps(
    pipelineStages.length > 0 ? pipelineStages : executionFlow,
    { excludePurpose: purpose, maxSteps: 4 },
  );
  const workflowGraph: CompactWorkflowGraph | null =
    entrypoints.length > 0 || workspaceModules.length > 0 || dependencyEdges.length > 0
      ? {
          entrypoint: entrypoints[0] ?? fileTree[0] ?? '',
          key_modules: workspaceModules.slice(0, 10),
          edges: dependencyEdges.slice(0, 10),
          flow_steps: flowSteps,
        }
      : null;
  const workflowGraphs: CompactWorkflowGraph[] = entrypoints.slice(0, 4).map((ep) => ({
    entrypoint: ep,
    key_modules: workspaceModules.slice(0, 6),
    edges: dependencyEdges.filter((e) => e.startsWith(`${ep} ->`)).slice(0, 6),
    flow_steps: flowSteps,
  }));
  if (workflowGraphs.length === 0 && workflowGraph) {
    workflowGraphs.push(workflowGraph);
  }

  return {
    repoWorkflow: {
      purpose,
      stackLanguages,
      workspaceModules,
      entrypoints,
      dependencyEdges,
      pipelineStages,
      executionFlow,
      publicSymbols,
      markers,
      filesAnalyzed: limited.length,
      fileTree,
      fileSnapshots,
      workflowGraph,
      workflowGraphs,
    },
    headings,
    workflowSteps,
    apiTerms,
  };
}

export const RESEARCH_TIMEOUT_MS = 5000;

/**
 * Classifies whether an improvement/advisor prompt should be Idea-first (`brainstorm`)
 * or Health-first (`improve`).
 * - Pure new-feature prompts ("new features", "kya add kar sakta hoon", "ideas", "next features")
 *   return `'brainstorm'` so New Feature Ideas appear FIRST.
 * - Explicit audit/fix/improve/review prompts return `'improve'` so Real Code Health appears FIRST.
 */
export function isIdeaFirstAdvisorPrompt(prompt: string): boolean {
  return classifyAdvisorMode(prompt) === 'brainstorm';
}

export function classifyAdvisorMode(prompt: string): 'improve' | 'brainstorm' {
  const trimmed = prompt.trim();
  const lower = trimmed.toLowerCase();
  if (!lower) return 'improve';

  const hasHealthIntent =
    [
      'audit',
      'fix',
      'fixes',
      'bug',
      'bugs',
      'error',
      'errors',
      'review',
      'improve',
      'improvement',
      'improvements',
      'health',
      'refactor',
      'cleanup',
      'clean up',
      'sudhar',
      'sudharo',
      'sudharein',
      'behtar',
      'lint',
      'issue',
      'issues',
      'broken',
      'crash',
      'warning',
      'warnings',
      'tighten',
      'diagnose',
      'scan',
    ].some((kw) => new RegExp(`\\b${kw.replace(/\s+/g, '\\s+')}\\b`, 'i').test(lower)) ||
    ['सुधार', 'बग', 'गलती', 'ऑडिट', 'समीक्षा'].some((kw) => trimmed.includes(kw));

  const hasIdeaIntent =
    [
      'new feature',
      'new features',
      'next feature',
      'next features',
      'feature idea',
      'feature ideas',
      'new idea',
      'new ideas',
      'project idea',
      'project ideas',
      'what can i add',
      'what else can i add',
      'what should i add',
      'what could i add',
      'what can we add',
      'what to add',
      'suggest feature',
      'suggest features',
      'suggest idea',
      'suggest ideas',
      'brainstorm',
      'kya add kar',
      'kya naya add',
      'kya jodein',
      'kya jodo',
      'ideas do',
      'idea do',
    ].some((p) => lower.includes(p)) ||
    ['नए फीचर', 'नया फीचर', 'आइडिया दो', 'आइडिया', 'क्या जोड़ें', 'क्या ऐड कर'].some((p) =>
      trimmed.includes(p),
    ) ||
    /\bideas?\b/i.test(lower);

  if (hasHealthIntent) return 'improve';
  if (hasIdeaIntent) return 'brainstorm';
  return 'improve';
}

export function buildTopicResearchUrl(query: string): string | null {
  const clean = query.trim().slice(0, 200);
  if (clean.length < 3) return null;
  return `https://api.duckduckgo.com/?q=${encodeURIComponent(clean)}&format=json&no_html=1&skip_disambig=1`;
}

export function buildGitHubRepoSearchUrl(query: string): string | null {
  const clean = stripTopicCommandPrefixes(query).slice(0, 160);
  if (clean.length < 2) return null;
  return `https://api.github.com/search/repositories?q=${encodeURIComponent(clean)}&per_page=5&sort=stars&order=desc`;
}

const CORS_BLOCKED_SEARCH_ENGINE_HOSTS = new Set([
  'bing.com',
  'www.bing.com',
  'google.com',
  'www.google.com',
  'search.yahoo.com',
]);

/**
 * Returns true for search-engine HTML hosts that block browser `fetch()` via CORS
 * (e.g. `bing.com`, `google.com`). Browser preview must never raw-fetch these directly.
 */
export function isCorsBlockedSearchEngineHost(rawUrlOrHost: string): boolean {
  const trimmed = rawUrlOrHost.trim().toLowerCase();
  if (!trimmed) return false;
  let host = trimmed;
  if (trimmed.includes('://')) {
    try {
      host = new URL(trimmed).hostname.toLowerCase();
    } catch {
      return false;
    }
  } else {
    host = trimmed.split(/[/?#]/)[0] ?? trimmed;
  }
  return (
    CORS_BLOCKED_SEARCH_ENGINE_HOSTS.has(host) ||
    host.endsWith('.bing.com') ||
    host.endsWith('.google.com')
  );
}

export function buildWikipediaSummaryUrl(query: string): string | null {
  const clean = query.trim().slice(0, 120);
  if (clean.length < 3) return null;
  const slug = clean.replace(/\s+/g, '_');
  return `https://en.wikipedia.org/api/rest_v1/page/summary/${encodeURIComponent(slug)}`;
}

export function buildWikipediaSearchUrl(query: string): string | null {
  const clean = query.trim().slice(0, 160);
  if (clean.length < 3) return null;
  return `https://en.wikipedia.org/w/api.php?action=query&list=search&srsearch=${encodeURIComponent(clean)}&srlimit=4&format=json&origin=*`;
}

export function distillWikipediaSummaryToEntry(
  query: string,
  summaryUrl: string,
  jsonRaw: string,
): WebWorkflowEntry | null {
  let val: {
    type?: string;
    title?: string;
    description?: string;
    extract?: string;
  };
  try {
    val = JSON.parse(jsonRaw) as typeof val;
  } catch {
    return null;
  }
  if (val.type === 'disambiguation' || val.type === 'https://mediawiki.org/wiki/HyperSwitch/errors/not_found') {
    return null;
  }
  const extract = typeof val.extract === 'string' ? val.extract.trim() : '';
  const title = typeof val.title === 'string' ? val.title.trim() : query.trim();
  const description = typeof val.description === 'string' ? val.description.trim() : '';
  if (extract.length < 40) return null;

  const sentences = extract
    .split(/(?<=[.!?])\s+/)
    .map((s) => s.trim())
    .filter((s) => s.length >= 16)
    .slice(0, 5);
  const headings = [title, description].filter((h) => h.length > 0).slice(0, 8);
  const rawSummary = extract.length > 600 ? `${extract.slice(0, 600)}…` : extract;
  const qClean = query.trim().slice(0, 120);

  return {
    id: stableWorkflowId(`topic:${qClean.toLowerCase()}`),
    url: summaryUrl,
    host: 'en.wikipedia.org',
    title: title || qClean,
    summary: rawSummary,
    headings,
    workflowSteps: sentences.slice(0, 6),
    apiTerms: extractApiTermsFromLines([title, description, extract]),
    sourceMode: 'topic_research',
    repoWorkflow: null,
    topicQuery: query.trim().slice(0, 200),
    updatedAtEpochMs: Date.now(),
  };
}

function extractApiTermsFromLines(lines: string[]): string[] {
  const joined = lines.join('\n');
  const apiTerms: string[] = [];
  for (const tok of joined.split(/[^A-Za-z0-9_:.-]+/)) {
    const clean = tok.replace(/^[._-]+|[._-]+$/g, '');
    if (clean.length < 4 || clean.length > 42) continue;
    if (
      clean.includes('::') ||
      clean.includes('_') ||
      (/[A-Z]/.test(clean.slice(1)) && /[a-z]/.test(clean))
    ) {
      pushUniqueCapped(apiTerms, clean, 10);
    }
  }
  return apiTerms;
}

export function distillSearchJsonToEntry(
  query: string,
  searchUrl: string,
  jsonRaw: string,
): WebWorkflowEntry | null {
  let val: {
    Heading?: string;
    AbstractText?: string;
    RelatedTopics?: Array<{ Text?: string; Topics?: Array<{ Text?: string }> }>;
  };
  try {
    val = JSON.parse(jsonRaw) as typeof val;
  } catch {
    return null;
  }
  const lines: string[] = [];
  const headings: string[] = [];
  const workflowSteps: string[] = [];
  if (typeof val.Heading === 'string' && val.Heading.trim()) {
    pushUniqueCapped(headings, val.Heading.trim(), 8);
  }
  if (typeof val.AbstractText === 'string' && val.AbstractText.trim()) {
    lines.push(val.AbstractText.trim());
  }
  if (Array.isArray(val.RelatedTopics)) {
    for (const item of val.RelatedTopics) {
      if (lines.length >= MAX_SEARCH_RESULTS + 1) break;
      if (typeof item.Text === 'string' && item.Text.trim().length >= 12) {
        const clean = item.Text.trim();
        lines.push(clean);
        pushUniqueCapped(workflowSteps, clean, 6);
      } else if (Array.isArray(item.Topics)) {
        for (const nested of item.Topics) {
          if (typeof nested.Text === 'string' && nested.Text.trim().length >= 12) {
            const clean = nested.Text.trim();
            lines.push(clean);
            pushUniqueCapped(workflowSteps, clean, 6);
            if (lines.length >= MAX_SEARCH_RESULTS + 1) break;
          }
        }
      }
    }
  }
  if (lines.length === 0) return null;
  const apiTerms = extractApiTermsFromLines([...headings, ...lines]);
  const qClean = query.trim().slice(0, 120);
  const rawSummary = lines.join(' · ');
  return {
    id: stableWorkflowId(`topic:${qClean.toLowerCase()}`),
    url: searchUrl,
    host: 'web-research',
    title: qClean,
    summary: rawSummary.length > 600 ? `${rawSummary.slice(0, 600)}…` : rawSummary,
    headings,
    workflowSteps,
    apiTerms,
    sourceMode: 'topic_research',
    repoWorkflow: null,
    topicQuery: query.trim().slice(0, 200),
    updatedAtEpochMs: Date.now(),
  };
}

export function distillGitHubSearchToEntry(
  query: string,
  searchUrl: string,
  jsonRaw: string,
): WebWorkflowEntry | null {
  let val: {
    items?: Array<{
      full_name?: string;
      html_url?: string;
      description?: string | null;
      language?: string | null;
      topics?: string[];
    }>;
  };
  try {
    val = JSON.parse(jsonRaw) as typeof val;
  } catch {
    return null;
  }
  if (!Array.isArray(val.items) || val.items.length === 0) return null;
  const top = val.items.slice(0, MAX_SEARCH_RESULTS);
  const headings: string[] = [];
  const workflowSteps: string[] = [];
  const lines: string[] = [];
  const stackLanguages: string[] = [];
  const apiTerms: string[] = [];

  for (const item of top) {
    const name = typeof item.full_name === 'string' ? item.full_name.trim() : '';
    if (!name) continue;
    const desc = typeof item.description === 'string' ? item.description.trim() : '';
    const lang = typeof item.language === 'string' ? item.language.trim() : '';
    if (lang) pushUniqueCapped(stackLanguages, lang.toLowerCase(), 8);
    pushUniqueCapped(headings, name, 8);
    pushUniqueCapped(apiTerms, name, 10);
    if (Array.isArray(item.topics)) {
      for (const topic of item.topics) {
        if (typeof topic === 'string' && topic.trim().length >= 3) {
          pushUniqueCapped(apiTerms, topic.trim(), 10);
        }
      }
    }
    const line = desc
      ? `${name}${lang ? ` [${lang}]` : ''}: ${desc}`
      : `${name}${lang ? ` [${lang}]` : ''}`;
    lines.push(line);
    pushUniqueCapped(workflowSteps, line.slice(0, 160), 6);
  }
  if (lines.length === 0) return null;
  const firstItem = top[0];
  const entryUrl =
    typeof firstItem.html_url === 'string' && firstItem.html_url.startsWith('https://github.com/')
      ? firstItem.html_url
      : searchUrl;
  const qClean = query.trim().slice(0, 120);
  const rawSummary = lines.join(' · ');
  return {
    id: stableWorkflowId(`topic:${qClean.toLowerCase()}`),
    url: entryUrl,
    host: 'github.com',
    title: typeof firstItem.full_name === 'string' && firstItem.full_name.trim()
      ? firstItem.full_name.trim().slice(0, 120)
      : qClean,
    summary: rawSummary.length > 600 ? `${rawSummary.slice(0, 600)}…` : rawSummary,
    headings,
    workflowSteps,
    apiTerms,
    sourceMode: 'topic_research',
    repoWorkflow: null,
    topicQuery: query.trim().slice(0, 200),
    updatedAtEpochMs: Date.now(),
  };
}

export interface GitHubSearchRepoTarget {
  fullName: string;
  htmlUrl: string;
  description: string | null;
  language: string | null;
  topics: string[];
  relevanceScore: number;
}

export function extractGitHubRepoTargetsFromSearch(
  jsonRaw: string,
  maxRepos = 3,
  topicQuery?: string,
): GitHubSearchRepoTarget[] {
  let val: {
    items?: Array<{
      full_name?: string;
      html_url?: string;
      description?: string | null;
      language?: string | null;
      topics?: string[];
      archived?: boolean;
    }>;
  };
  try {
    val = JSON.parse(jsonRaw) as typeof val;
  } catch {
    return [];
  }
  if (!Array.isArray(val.items) || val.items.length === 0) return [];
  const results: GitHubSearchRepoTarget[] = [];
  for (const item of val.items) {
    if (item.archived) continue;
    const htmlUrl = typeof item.html_url === 'string' ? item.html_url.trim() : '';
    const fullName = typeof item.full_name === 'string' ? item.full_name.trim() : '';
    if (!htmlUrl.startsWith('https://github.com/') || !fullName.includes('/')) continue;
    const description = typeof item.description === 'string' ? item.description.trim() : null;
    const language = typeof item.language === 'string' ? item.language.trim() : null;
    const topics = Array.isArray(item.topics)
      ? item.topics.filter((t): t is string => typeof t === 'string' && t.trim().length > 0)
      : [];
    let relevanceScore = 1;
    if (topicQuery && topicQuery.trim().length > 0) {
      const candidateText = `${fullName.replace(/[/_-]+/g, ' ')} ${description ?? ''} ${topics.join(' ')} ${language ?? ''}`;
      const score = scoreTopicRelevance(topicQuery, candidateText);
      if (!score.isRelevant) continue;
      relevanceScore = score.ratio;
    }
    results.push({
      fullName,
      htmlUrl,
      description,
      language,
      topics,
      relevanceScore,
    });
  }
  results.sort((a, b) => b.relevanceScore - a.relevanceScore);
  return results.slice(0, maxRepos);
}

const TOPIC_STOPWORDS = new Set([
  'how', 'many', 'much', 'in', 'the', 'of', 'for', 'and', 'or', 'to', 'a', 'an', 'on', 'at', 'by',
  'with', 'from', 'about', 'into', 'is', 'are', 'was', 'were', 'be', 'been', 'being', 'do', 'does',
  'did', 'can', 'could', 'should', 'would', 'will', 'what', 'which', 'who', 'whom', 'where', 'when',
  'why', 'me', 'my', 'your', 'our', 'their', 'this', 'that', 'these', 'those', 'tell', 'explain',
  'show', 'list', 'give', 'need', 'want', 'all', 'some', 'any', 'more', 'most', 'best', 'good',
  'app', 'apps', 'software', 'program', 'tool', 'tools', 'system', 'application', 'applications',
  'feature', 'features', 'guide', 'overview', 'difference', 'differences', 'compare', 'comparison',
  'vs', 'versus', 'tutorial', 'learn', 'basics', 'basic', 'intro', 'introduction', 'type', 'types',
  'kind', 'kinds', 'way', 'ways', 'use', 'using', 'used', 'work', 'works', 'working', 'make', 'makes',
  'kya', 'h', 'ha', 'hai', 'hain', 'kaise', 'kaun', 'kitne', 'kitna', 'kitni', 'kuch', 'batao',
  'bataiye', 'bare', 'mein', 'me', 'par', 'pe', 'se', 'ke', 'ki', 'ka', 'ko', 'ya', 'aur', 'kyaa',
  'repo', 'repository', 'github', 'code', 'library', 'sdk', 'crate', 'package', 'source',
  'implementation', 'example', 'examples', 'sample', 'samples', 'opensource', 'open', 'project',
]);

const EXPLICIT_REPO_CODE_RE =
  /(?:https?:\/\/(?:www\.)?github\.com\/\S+|\b(?:github\.com|github|repo|repos|repository|repositories|source\s+code|codebase|code\s+example|code\s+sample|library|libraries|sdk|crate|crates|package|packages|npm\s+package|pip\s+package|implementation|open[\s-]?source|api\s+client|bindings?|wrapper|module|plugin)\b|\bcode\b)/i;

const CONCEPTUAL_OR_FEATURE_QUERY_RE =
  /\b(?:kya\s+h(?:ai|a)?|kya\s+hota|what\s+is|what\s+are|who\s+is|how\s+many|features?|guide|overview|difference|differences|compare|comparison|vs\.?|versus|explain|meaning\s+of|definition\s+of)\b/i;

export interface TopicRelevanceScore {
  matchedTokens: string[];
  totalTokens: number;
  ratio: number;
  isRelevant: boolean;
}

const LEADING_TOPIC_COMMAND_PATTERNS: RegExp[] = [
  /^(?:please|pls|kindly)\s+/i,
  /^go\s+to\s+github(?:\.com)?(?:\s+and|\s+to)?\s+(?:research|search|find|look\s*up|explore|check|learn)(?:\s+(?:about|for|on))?\s+/i,
  /^go\s+to\s+github(?:\.com)?(?:\s+(?:for|about|on))?\s+/i,
  /^(?:research|search|find|look\s*up|explore|learn)\s+(?:on\s+|in\s+|from\s+)?github(?:\.com)?(?:\s+repos?(?:itor(?:y|ies))?)?(?:\s+(?:about|for|on))?\s+/i,
  /^on\s+github(?:\.com)?[,\s:-]+(?:(?:research|search|find|look\s*up)(?:\s+(?:about|for|on))?\s+)?/i,
  /^(?:research|search|look\s*up|learn)\s+(?:about|for|on)\s+/i,
  /^(?:research|search)\s+/i,
];

const TRAILING_GITHUB_PHRASE_RE = /\s+(?:on|from|in|via|at)\s+github(?:\.com)?\s*$/i;
const INLINE_ON_GITHUB_RE = /\s+\b(?:on|from|in|via)\s+github(?:\.com)?\b/gi;

/**
 * Strips conversational command prefixes/suffixes like
 * `"go to github and research about"`, `"search github for"`, `"research about"`, `"on github"`
 * before issuing outbound search queries. Always evaluate `isExplicitRepoCodeQuery(raw)`
 * on the original query before stripping.
 */
export function stripTopicCommandPrefixes(query: string): string {
  let clean = query.trim().replace(/\s+/g, ' ');
  if (!clean) return '';

  // Remove multiple chained prefixes (e.g. "please go to github and research about ...")
  for (let i = 0; i < 4; i++) {
    const before = clean;
    for (const re of LEADING_TOPIC_COMMAND_PATTERNS) {
      clean = clean.replace(re, '');
    }
    clean = clean.replace(TRAILING_GITHUB_PHRASE_RE, '');
    clean = clean.replace(/^[,:;\-–—\s]+|[,:;\-–—\s]+$/g, '');
    if (clean === before) break;
  }

  clean = clean.replace(INLINE_ON_GITHUB_RE, ' ').replace(/\s+/g, ' ').trim();
  clean = clean.replace(/^(?:about|for|on)\s+/i, '').trim();
  return clean.length >= 2 ? clean : query.trim().replace(/\s+/g, ' ');
}

/**
 * Returns true when the raw query explicitly mentions GitHub (e.g. "github", "github.com",
 * "on github", "go to github").
 */
export function isExplicitGitHubQuery(query: string): boolean {
  const trimmed = query.trim();
  if (!trimmed) return false;
  return /(?:https?:\/\/(?:www\.)?github\.com\/\S+|\bgithub(?:\.com)?\b)/i.test(trimmed);
}

/**
 * Returns true only when the user explicitly requests a repository, code, library,
 * SDK, package, implementation, example, or pastes a GitHub URL.
 */
export function isExplicitRepoCodeQuery(query: string): boolean {
  const trimmed = query.trim();
  if (!trimmed) return false;
  return EXPLICIT_REPO_CODE_RE.test(trimmed);
}

/**
 * Returns true for general conceptual or feature-list questions (e.g. "Google kya h",
 * "how many features in video editing software/app", "what is ...", "guide", "compare")
 * unless the user explicitly asked for a repo/code/library/GitHub source.
 */
export function isConceptualOrFeatureQuery(query: string): boolean {
  const trimmed = query.trim();
  if (!trimmed || isExplicitRepoCodeQuery(trimmed)) return false;
  return CONCEPTUAL_OR_FEATURE_QUERY_RE.test(trimmed);
}

/**
 * Extracts lowercased meaningful topic tokens after stripping common English/Hinglish
 * stopwords and generic words such as `how`, `many`, `in`, `the`, `kya`, `h`, `app`, `software`.
 */
export function extractMeaningfulTopicTokens(query: string): string[] {
  const rawTokens = query
    .toLowerCase()
    .split(/[^a-z0-9]+/)
    .filter((tok) => tok.length >= 2);
  const seen = new Set<string>();
  const out: string[] = [];
  for (const tok of rawTokens) {
    if (TOPIC_STOPWORDS.has(tok)) continue;
    if (seen.has(tok)) continue;
    seen.add(tok);
    out.push(tok);
  }
  return out;
}

/**
 * Scores how strongly candidate text matches the meaningful tokens of `query`.
 * Rejects low-overlap or unrelated results.
 */
export function scoreTopicRelevance(query: string, candidateText: string): TopicRelevanceScore {
  const tokens = extractMeaningfulTopicTokens(query);
  if (tokens.length === 0) {
    return { matchedTokens: [], totalTokens: 0, ratio: 0, isRelevant: false };
  }
  const haystack = candidateText.toLowerCase();
  const hayWords = new Set(haystack.split(/[^a-z0-9]+/).filter((w) => w.length >= 2));
  const matchedTokens: string[] = [];
  for (const tok of tokens) {
    if (hayWords.has(tok) || (tok.length >= 4 && haystack.includes(tok))) {
      matchedTokens.push(tok);
    }
  }
  const ratio = matchedTokens.length / tokens.length;
  const requiredMatches = tokens.length === 1 ? 1 : Math.max(2, Math.ceil(tokens.length * 0.5));
  const isRelevant = matchedTokens.length >= requiredMatches && ratio >= 0.5;
  return {
    matchedTokens,
    totalTokens: tokens.length,
    ratio,
    isRelevant,
  };
}

/**
 * Returns a concise structured local breakdown for common conceptual/feature questions
 * (such as video editing software/app features) so Research & Train responds directly
 * instead of searching GitHub for unrelated repositories.
 */
export function buildLocalTopicFeatureBreakdown(query: string): string | null {
  const q = query.trim().toLowerCase();
  if (!q || isExplicitRepoCodeQuery(q)) return null;

  const isVideoEditing = /\bvideo\b/.test(q) && /\b(edit|editing|editor)\b/.test(q);
  const asksFeatures = /\b(how\s+many|features?|what\s+are|guide|overview|list|capabilities)\b/.test(q);
  if (isVideoEditing && asksFeatures) {
    return [
      'Typical video editing software/app includes ~10 core feature groups (not saved as a repo):',
      '• Timeline & trimming: multi-track timeline, split, ripple delete, snapping, and slip/slide edits',
      '• Codecs & containers: decoding/encoding MP4, MOV, MKV, H.264, H.265/HEVC, AV1, and ProRes',
      '• Audio & waveform: waveform display, volume envelopes, fades, noise reduction, sync, and ducking',
      '• Transitions & effects: crossfades, wipes, blurs, stabilization, speed ramps, and masking/chroma key',
      '• Keyframes: time-based interpolation for position, scale, rotation, opacity, and effect parameters',
      '• Color & LUTs: exposure, contrast, white balance, color wheels/curves, scopes, and 3D LUT support',
      '• Titles, captions & graphics: animated text, lower thirds, subtitles/SRT import, and auto-captions',
      '• Export & proxy rendering: low-res proxy workflows, hardware acceleration, presets, and batch queue',
      '• Undo/redo & project safety: non-destructive edit history, autosave, and crash recovery',
      '• Media management: bins/folders, metadata tags, favorites, and search/filtering',
      'To index specific specs or architecture notes locally, paste them below.',
    ].join('\n');
  }

  return null;
}

export interface CodeFileExcerpt {
  path: string;
  language: string;
  lineCount: number;
  imports: string[];
  declarations: string[];
  xmlIds: string[];
  behaviors: string[];
  excerptLines: string[];
  isActive: boolean;
}

export interface CodeInspectionReport {
  filesInspected: number;
  totalFilesAvailable: number;
  totalBytesRead: number;
  truncated: boolean;
  excerpts: CodeFileExcerpt[];
}

const MAX_CODE_EXCERPT_FILES = 8;
const MAX_CODE_EXCERPT_FILE_BYTES = 24 * 1024;
const MAX_CODE_EXCERPT_TOTAL_BYTES = 192 * 1024;
const MAX_CODE_EXCERPT_LINES = 18;
const MAX_CODE_EXCERPT_ITEMS = 8;

const BINARY_OR_LOCK_EXT_RE =
  /\.(png|jpe?g|gif|webp|ico|bmp|svgz|mp4|mov|mkv|avi|mp3|wav|ogg|flac|zip|tar|gz|7z|rar|pdf|exe|dll|so|dylib|bin|dat|o|a|class|jar|apk|aab|dex|wasm|ttf|otf|woff2?|db|sqlite|gguf|safetensors|pt|onnx|bak)$/i;

const INSPECTABLE_EXT_RE =
  /\.(rs|ts|tsx|js|jsx|mts|cts|mjs|cjs|kt|kts|java|xml|gradle|py|go|c|cc|cpp|cxx|h|hpp|css|html|toml|json|md)$/i;

const LOCKFILE_BASENAMES = new Set([
  'package-lock.json',
  'cargo.lock',
  'yarn.lock',
  'pnpm-lock.yaml',
  'bun.lock',
  'bun.lockb',
  'composer.lock',
  'poetry.lock',
  'gemfile.lock',
]);

function isInspectableCodePath(relPath: string): boolean {
  const lower = relPath.replaceAll('\\', '/').toLowerCase();
  const base = lower.split('/').at(-1) ?? lower;
  if (LOCKFILE_BASENAMES.has(base) || BINARY_OR_LOCK_EXT_RE.test(lower)) return false;
  return (
    INSPECTABLE_EXT_RE.test(lower) ||
    lower.endsWith('.gradle.kts') ||
    ['cargo.toml', 'package.json', 'tsconfig.json', 'cmakelists.txt', 'readme', 'readme.txt'].includes(base)
  );
}

function detectCodeLanguageLabel(relPath: string): string {
  const lower = relPath.toLowerCase();
  if (lower.endsWith('.rs')) return 'rust';
  if (lower.endsWith('.kt') || lower.endsWith('.kts')) return 'kotlin';
  if (lower.endsWith('.java')) return 'java';
  if (lower.endsWith('.xml')) return 'xml';
  if (lower.endsWith('.tsx')) return 'tsx';
  if (lower.endsWith('.ts') || lower.endsWith('.mts') || lower.endsWith('.cts')) return 'typescript';
  if (lower.endsWith('.jsx')) return 'jsx';
  if (lower.endsWith('.js') || lower.endsWith('.mjs') || lower.endsWith('.cjs')) return 'javascript';
  if (lower.endsWith('.py')) return 'python';
  if (lower.endsWith('.go')) return 'go';
  if (/\.(c|cc|cpp|cxx|h|hpp)$/i.test(lower)) return 'cpp';
  if (lower.endsWith('.gradle')) return 'gradle';
  if (lower.endsWith('.css')) return 'css';
  if (lower.endsWith('.html')) return 'html';
  if (lower.endsWith('.toml')) return 'toml';
  if (lower.endsWith('.json')) return 'json';
  if (lower.endsWith('.md')) return 'markdown';
  return 'text';
}

function extractXmlFactsForInspection(line: string, relLower: string, xmlIds: string[]): void {
  if (relLower.endsWith('.xml')) {
    const trimmed = line.trim();
    const tagMatch = /^<([A-Za-z][A-Za-z0-9_.:-]*)/.exec(trimmed);
    if (tagMatch) {
      const shortTag = tagMatch[1].split('.').at(-1) ?? tagMatch[1];
      if (
        /^(manifest|application|activity|service|receiver|provider|uses-permission|ConstraintLayout|LinearLayout|FrameLayout|RelativeLayout|ScrollView|RecyclerView|SurfaceView|TextureView|PlayerView|Button|ImageButton|TextView|EditText|SeekBar|ProgressBar|Toolbar|FragmentContainerView|ComposeView)$/.test(
          shortTag,
        )
      ) {
        pushUniqueCapped(xmlIds, `<${shortTag}>`, MAX_CODE_EXCERPT_ITEMS);
      }
    }
    const nameMatch = /android:name="([^"]{1,64})"/.exec(line);
    if (nameMatch) pushUniqueCapped(xmlIds, nameMatch[1], MAX_CODE_EXCERPT_ITEMS);
    const idMatches = line.matchAll(/@\+?(?:id)\/([A-Za-z0-9_]+)/g);
    for (const m of idMatches) {
      pushUniqueCapped(xmlIds, `@id/${m[1]}`, MAX_CODE_EXCERPT_ITEMS);
    }
    const ctxMatch = /tools:context="([^"]{1,64})"/.exec(line);
    if (ctxMatch) pushUniqueCapped(xmlIds, `ctx:${ctxMatch[1]}`, MAX_CODE_EXCERPT_ITEMS);
  }
  const rMatches = line.matchAll(/\bR\.(id|layout)\.([A-Za-z0-9_]+)/g);
  for (const m of rMatches) {
    pushUniqueCapped(xmlIds, `R.${m[1]}.${m[2]}`, MAX_CODE_EXCERPT_ITEMS);
  }
}

function summarizeCodeFileExcerpt(
  relPath: string,
  rawContent: string,
  isActive: boolean,
): CodeFileExcerpt {
  const rel = relPath.replaceAll('\\', '/');
  const relLower = rel.toLowerCase();
  const bounded = rawContent.slice(0, MAX_CODE_EXCERPT_FILE_BYTES);
  const allLines = rawContent.replace(/\r\n/g, '\n').split('\n');
  const imports: string[] = [];
  const declarations: string[] = [];
  const xmlIds: string[] = [];
  const behaviors: string[] = [];
  const excerptLines: string[] = [];

  const lowerAll = bounded.toLowerCase();
  if (lowerAll.includes('setcontentview(')) pushUniqueCapped(behaviors, 'binds Activity UI layout', 4);
  if (lowerAll.includes('findviewbyid') || lowerAll.includes('viewbinding') || lowerAll.includes('binding.')) {
    pushUniqueCapped(behaviors, 'wires view references', 4);
  }
  if (lowerAll.includes('setonclicklistener') || lowerAll.includes('onclick')) {
    pushUniqueCapped(behaviors, 'handles click actions', 4);
  }
  if (lowerAll.includes('mediaextractor') || lowerAll.includes('mediacodec')) {
    pushUniqueCapped(behaviors, 'demuxes/decodes media frames', 4);
  }
  if (lowerAll.includes('mediamuxer') || lowerAll.includes('ffmpeg')) {
    pushUniqueCapped(behaviors, 'muxes/exports media', 4);
  }
  if (lowerAll.includes('external fun') || lowerAll.includes('system.loadlibrary') || lowerAll.includes('jni')) {
    pushUniqueCapped(behaviors, 'bridges to native layer via JNI', 4);
  }
  if (lowerAll.includes('tauri::command') || lowerAll.includes('invoke(') || lowerAll.includes('invokedesktop')) {
    pushUniqueCapped(behaviors, 'communicates over host IPC', 4);
  }
  if (lowerAll.includes('suspend fun') || lowerAll.includes('async fn') || lowerAll.includes('async function')) {
    pushUniqueCapped(behaviors, 'runs async work', 4);
  }
  if (lowerAll.includes('intent(') || lowerAll.includes('startactivity')) {
    pushUniqueCapped(behaviors, 'launches Android Intents/screens', 4);
  }

  for (const rawLine of bounded.replace(/\r\n/g, '\n').split('\n')) {
    const line = rawLine.trim();
    if (!line) continue;
    extractXmlFactsForInspection(line, relLower, xmlIds);

    const rustUse = /^use\s+([^;]+);/.exec(line);
    if (rustUse && rustUse[1].includes('::')) {
      pushUniqueCapped(imports, rustUse[1].trim().slice(0, 80), MAX_CODE_EXCERPT_ITEMS);
    } else if (/^mod\s+([A-Za-z_][A-Za-z0-9_]*)\s*[;{]/.test(line)) {
      const m = /^mod\s+([A-Za-z_][A-Za-z0-9_]*)/.exec(line);
      if (m) pushUniqueCapped(imports, `mod ${m[1]}`, MAX_CODE_EXCERPT_ITEMS);
    } else if (line.startsWith('import ')) {
      const cleaned = line
        .slice('import '.length)
        .split('from ')
        .at(-1)
        ?.replace(/['";]/g, '')
        .trim();
      if (cleaned && cleaned.length >= 2 && cleaned.length <= 80) {
        pushUniqueCapped(imports, cleaned, MAX_CODE_EXCERPT_ITEMS);
      }
    } else if (line.startsWith('#include ')) {
      pushUniqueCapped(imports, line.slice('#include '.length).trim().slice(0, 64), MAX_CODE_EXCERPT_ITEMS);
    }

    const declMatch =
      /^(?:export\s+(?:default\s+)?|pub(?:\([^)]*\))?\s+|public\s+|private\s+|internal\s+|open\s+|data\s+|sealed\s+|override\s+|suspend\s+|async\s+|const\s+|unsafe\s+)*(class|interface|object|struct|enum|trait|fun|fn|function|func|def)\s+([A-Za-z_][A-Za-z0-9_]*)/.exec(
        line,
      );
    if (declMatch && !/^(new|if|for|while|match)$/.test(declMatch[2])) {
      pushUniqueCapped(declarations, `${declMatch[1]} ${declMatch[2]}`, MAX_CODE_EXCERPT_ITEMS);
    }

    if (
      excerptLines.length < MAX_CODE_EXCERPT_LINES &&
      !line.startsWith('//') &&
      !line.startsWith('/*') &&
      !line.startsWith('*') &&
      line.length >= 3
    ) {
      excerptLines.push(line.slice(0, 110));
    }
  }

  if (relLower.endsWith('.json')) {
    try {
      const parsed = JSON.parse(bounded) as unknown;
      if (parsed && typeof parsed === 'object' && !Array.isArray(parsed)) {
        for (const key of Object.keys(parsed as Record<string, unknown>).slice(0, MAX_CODE_EXCERPT_ITEMS)) {
          pushUniqueCapped(declarations, `key:${key}`, MAX_CODE_EXCERPT_ITEMS);
        }
      }
    } catch {
      // Partial or non-strict JSON
    }
  }

  return {
    path: rel,
    language: detectCodeLanguageLabel(relLower),
    lineCount: allLines.length,
    imports,
    declarations,
    xmlIds,
    behaviors,
    excerptLines,
    isActive,
  };
}

function tokenizePromptForInspection(prompt: string): string[] {
  const stop = new Set([
    'the', 'and', 'for', 'with', 'this', 'that', 'what', 'how', 'does', 'inside',
    'file', 'files', 'code', 'project', 'workspace', 'explain', 'show', 'read',
    'tell', 'about', 'work', 'works', 'from',
  ]);
  return prompt
    .toLowerCase()
    .split(/[^a-z0-9_.-]+/)
    .filter((tok) => tok.length >= 3 && !stop.has(tok))
    .slice(0, 12);
}

function inspectionPriority(
  relLower: string,
  activeLower: string | null,
  queryTokens: string[],
): number {
  if (activeLower && (relLower === activeLower || relLower.endsWith(activeLower))) return 0;
  const base = relLower.split('/').at(-1) ?? relLower;
  if (queryTokens.some((tok) => relLower.includes(tok) || base.includes(tok))) return 1;
  if (
    base === 'androidmanifest.xml' ||
    base.startsWith('mainactivity.') ||
    ['main.rs', 'lib.rs', 'main.kt', 'app.tsx', 'main.tsx', 'index.ts'].includes(base)
  ) {
    return 2;
  }
  if (relLower.includes('res/layout/') && relLower.endsWith('.xml')) return 3;
  if (['cargo.toml', 'package.json', 'build.gradle', 'build.gradle.kts', 'cmakelists.txt'].includes(base)) {
    return 4;
  }
  if (INSPECTABLE_EXT_RE.test(relLower) && !relLower.endsWith('.json') && !relLower.endsWith('.md')) {
    return 5;
  }
  if (/^readme(\.|$)/.test(base)) return 6;
  return 7;
}

export function inspectCodeContents(opts: {
  filesMap: Record<string, string>;
  activeFilePath?: string | null;
  prompt?: string;
  maxFiles?: number;
}): CodeInspectionReport {
  const capFiles = Math.max(1, Math.min(opts.maxFiles ?? 6, MAX_CODE_EXCERPT_FILES));
  const activeLower = opts.activeFilePath?.trim().replaceAll('\\', '/').toLowerCase() || null;
  const queryTokens = tokenizePromptForInspection(opts.prompt ?? '');

  const ranked: Array<{ priority: number; rel: string; content: string }> = [];
  for (const [rawPath, content] of Object.entries(opts.filesMap)) {
    const rel = rawPath.replaceAll('\\', '/');
    if (!content || !content.trim() || content.includes('\0') || !isInspectableCodePath(rel)) {
      continue;
    }
    ranked.push({
      priority: inspectionPriority(rel.toLowerCase(), activeLower, queryTokens),
      rel,
      content,
    });
  }
  ranked.sort((a, b) => (a.priority !== b.priority ? a.priority - b.priority : a.rel.localeCompare(b.rel)));

  const excerpts: CodeFileExcerpt[] = [];
  let totalBytesRead = 0;
  let truncated = ranked.length > capFiles;

  for (const item of ranked.slice(0, capFiles)) {
    if (totalBytesRead >= MAX_CODE_EXCERPT_TOTAL_BYTES) {
      truncated = true;
      break;
    }
    const remaining = MAX_CODE_EXCERPT_TOTAL_BYTES - totalBytesRead;
    const bounded = item.content.slice(0, Math.min(MAX_CODE_EXCERPT_FILE_BYTES, remaining));
    totalBytesRead += bounded.length;
    excerpts.push(summarizeCodeFileExcerpt(item.rel, bounded, item.priority === 0));
  }

  return {
    filesInspected: excerpts.length,
    totalFilesAvailable: ranked.length,
    totalBytesRead,
    truncated,
    excerpts,
  };
}

export function readFileExcerpts(opts: {
  filesMap: Record<string, string>;
  activeFilePath?: string | null;
  prompt?: string;
  maxFiles?: number;
}): CodeFileExcerpt[] {
  return inspectCodeContents(opts).excerpts;
}

export function formatCodeContentsSummary(
  report: CodeInspectionReport,
  locale: 'english' | 'hinglish' | 'hindi' = 'english',
): string {
  if (report.excerpts.length === 0) return '';
  const lines: string[] = [];
  if (locale === 'hindi') {
    lines.push(`वास्तविक कोड निरीक्षण (${report.filesInspected} फ़ाइलें पढ़ी गईं):`);
  } else if (locale === 'hinglish') {
    lines.push(
      `Actual code highlights (${report.filesInspected} file${report.filesInspected === 1 ? '' : 's'} inspected):`,
    );
  } else {
    lines.push(
      `Code highlights (${report.filesInspected} file${report.filesInspected === 1 ? '' : 's'} inspected):`,
    );
  }
  for (const ex of report.excerpts.slice(0, MAX_CODE_EXCERPT_FILES)) {
    const activeTag = ex.isActive ? ' [active]' : '';
    lines.push(`- ${ex.path} [${ex.language}, ${ex.lineCount} lines]${activeTag}`);
    if (ex.declarations.length > 0) {
      lines.push(`  Symbols: ${ex.declarations.slice(0, 8).join(', ')}`);
    }
    if (ex.xmlIds.length > 0) {
      lines.push(`  XML/IDs: ${ex.xmlIds.slice(0, 8).join(', ')}`);
    }
    if (ex.imports.length > 0) {
      lines.push(`  Imports: ${ex.imports.slice(0, 6).join(', ')}`);
    }
    if (ex.behaviors.length > 0) {
      lines.push(`  Logic: ${ex.behaviors.join('; ')}`);
    }
    if (ex.declarations.length === 0 && ex.xmlIds.length === 0 && ex.behaviors.length === 0 && ex.excerptLines[0]) {
      lines.push(`  Starts with: \`${ex.excerptLines[0]}\``);
    }
  }
  return lines.join('\n');
}

const KNOWN_WEB_TLDS = new Set([
  'com', 'org', 'net', 'io', 'dev', 'app', 'edu', 'gov', 'co', 'uk', 'de', 'fr',
  'in', 'ai', 'me', 'info', 'biz', 'xyz', 'cloud', 'tech', 'site', 'online', 'store',
  'gg', 'tv', 'so', 'sh', 'to', 'us', 'ca', 'au', 'jp', 'cn', 'ru', 'eu', 'nl',
  'me', 'page', 'link', 'build', 'docs', 'run',
]);

const STRICT_FILE_EXT_RE =
  /\.(c|cc|cpp|cxx|h|hpp|rs|kt|kts|java|ts|tsx|js|jsx|mts|cts|mjs|cjs|py|go|sql|xml|html|css|json|toml|yaml|yml|md|txt|gradle)$/i;

function cleanProbeToken(raw: string): string {
  return raw.replace(/^[`"'(\[<]+|[`"')\]>,;!?]+$/g, '').replace(/\.+$/, '');
}

/**
 * Returns true when `token` is a web URL or bare domain (e.g. `github.com`, `google.com`,
 * `kotlinlang.org`, `https://github.com/owner/repo`), so it is never mistaken for a `.c`
 * or other source file extension.
 */
export function isDomainOrUrlToken(rawToken: string): boolean {
  const token = cleanProbeToken(rawToken);
  if (!token) return false;
  if (/^https?:\/\//i.test(token) || /^www\./i.test(token)) return true;
  if (token.includes('://') || token.startsWith('/')) return false;
  const hostPart = token.split(/[/?#]/)[0]?.toLowerCase() ?? '';
  if (!hostPart || !hostPart.includes('.') || hostPart.startsWith('.') || hostPart.includes('\\')) {
    return false;
  }
  const labels = hostPart.split('.');
  if (labels.length < 2) return false;
  const tld = labels[labels.length - 1] ?? '';
  const hasValidLabels = labels.every((l) => /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/i.test(l));
  if (!hasValidLabels) return false;
  return KNOWN_WEB_TLDS.has(tld);
}

/**
 * Detects a bare domain or URL reference inside user text and classifies it as a
 * GitHub repository/site or general website domain.
 */
export function extractDomainOrUrlReference(
  text: string,
): { raw: string; host: string; kind: 'github_repo' | 'website'; normalizedUrl: string } | null {
  for (const rawTok of text.trim().split(/\s+/)) {
    const token = cleanProbeToken(rawTok);
    if (!token || !isDomainOrUrlToken(token)) continue;
    const withScheme = /^https?:\/\//i.test(token) ? token : `https://${token}`;
    try {
      const parsed = new URL(withScheme);
      const host = parsed.hostname.toLowerCase();
      if (!host || !host.includes('.')) continue;
      const isGitHub = host === 'github.com' || host.endsWith('.github.com');
      return {
        raw: token,
        host,
        kind: isGitHub ? 'github_repo' : 'website',
        normalizedUrl: parsed.toString(),
      };
    } catch {
      continue;
    }
  }
  return null;
}

/**
 * Returns true for Android manifest, layout, values/strings, drawable, or any XML resource file.
 * Unit-test, doc-comment, and stub-logic checks must NEVER apply to these files.
 */
export function isAndroidXmlOrResourcePath(path: string): boolean {
  const lower = path.replace(/\\/g, '/').toLowerCase();
  const base = lower.split('/').pop() ?? lower;
  return (
    lower.endsWith('.xml') ||
    base === 'androidmanifest.xml' ||
    lower.includes('/res/layout/') ||
    lower.startsWith('res/layout/') ||
    lower.includes('/res/values') ||
    lower.startsWith('res/values') ||
    lower.includes('/res/drawable') ||
    lower.startsWith('res/drawable')
  );
}

/**
 * Returns true ONLY for real source-code logic files eligible for oversized, stub,
 * and missing-test health checks (never XML, manifests, drawables, strings, or build scripts).
 */
export function isHealthCheckedCodeFile(path: string): boolean {
  if (isAndroidXmlOrResourcePath(path)) return false;
  const lower = path.replace(/\\/g, '/').toLowerCase();
  return /\.(kt|java|rs|ts|tsx|js|jsx|mts|cts|mjs|cjs|py|go|c|cc|cpp|cxx)$/i.test(lower);
}

function stripQuotedStringLiterals(line: string): string {
  return line.replace(/"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'/g, '""');
}

function extractLineCommentSegment(trimmed: string, relLower: string): string | null {
  if (isAndroidXmlOrResourcePath(relLower)) {
    const xmlComment = trimmed.match(/<!--([\s\S]*?)-->/);
    if (xmlComment) return xmlComment[1];
    if (trimmed.startsWith('<!--')) return trimmed.slice(4);
    return null;
  }
  if (relLower.endsWith('.py') || relLower.endsWith('.sh') || relLower.endsWith('.yml') || relLower.endsWith('.yaml')) {
    const stripped = stripQuotedStringLiterals(trimmed);
    const hashIdx = stripped.indexOf('#');
    return hashIdx >= 0 ? stripped.slice(hashIdx + 1) : null;
  }
  if (trimmed.startsWith('//') || trimmed.startsWith('/*') || trimmed.startsWith('*')) {
    return trimmed;
  }
  const stripped = stripQuotedStringLiterals(trimmed);
  const slashIdx = stripped.indexOf('//');
  if (slashIdx >= 0) return stripped.slice(slashIdx + 2);
  const blockIdx = stripped.indexOf('/*');
  if (blockIdx >= 0) return stripped.slice(blockIdx + 2);
  return null;
}

/**
 * Detects real placeholder markers ONLY in comment segments (`//`, `/*`, `#`, `<!-- -->`)
 * or non-string code macro calls (`todo!()`, `unimplemented!()`).
 * Never flags normal strings like `<string name="str_apply_to_all">`.
 */
export function extractCommentCodeMarker(
  rawLine: string,
  relPath: string,
): { kind: string; excerpt: string } | null {
  const trimmed = rawLine.trim();
  if (!trimmed) return null;
  const relLower = relPath.replace(/\\/g, '/').toLowerCase();

  if (isHealthCheckedCodeFile(relLower)) {
    const codeNoStrings = stripQuotedStringLiterals(trimmed);
    if (!trimmed.startsWith('//') && !trimmed.startsWith('/*') && !trimmed.startsWith('*')) {
      if (codeNoStrings.includes('unimplemented!(')) {
        return { kind: 'unimplemented!', excerpt: trimmed.slice(0, 100) };
      }
      if (codeNoStrings.includes('todo!(')) {
        return { kind: 'todo!', excerpt: trimmed.slice(0, 100) };
      }
    }
  }

  const commentText = extractLineCommentSegment(trimmed, relLower);
  if (!commentText) return null;
  const match = /\b(FIXME|TODO|XXX)\b/i.exec(commentText);
  if (!match) return null;
  return {
    kind: match[1].toUpperCase(),
    excerpt: trimmed.slice(0, 100),
  };
}

/**
 * Returns true only when the user explicitly asks for a localization, XML resource,
 * doc-comment, or lint audit.
 */
export function isLocalizationOrLintAuditPrompt(prompt: string): boolean {
  const lower = prompt.trim().toLowerCase();
  if (!lower) return false;
  return /\b(localization|localisation|i18n|l10n|translations?|strings\.xml|drawable|xml\s+audit|resource\s+audit|lint\s+audit|doc\s+comments?|missing\s+docs?)\b/.test(
    lower,
  );
}

/**
 * Matches a valid source/config file extension ONLY at the end of a non-domain token
 * (never substring matching like `.includes('.c')` which falsely matches `.com`).
 */
export function matchStrictFileExtension(rawToken: string): string | null {
  const token = cleanProbeToken(rawToken);
  if (!token || isDomainOrUrlToken(token)) return null;
  const match = STRICT_FILE_EXT_RE.exec(token);
  return match ? `.${match[1].toLowerCase()}` : null;
}

function stripInlineHtmlTags(input: string): string {
  return input
    .replace(/<[^>]+>/g, ' ')
    .replace(/&quot;/g, '"')
    .replace(/&#0?39;/g, "'")
    .replace(/&amp;/g, '&')
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/\s+/g, ' ')
    .trim();
}

export function distillWikipediaSearchToEntry(
  query: string,
  searchUrl: string,
  jsonRaw: string,
): WebWorkflowEntry | null {
  let val: {
    query?: {
      search?: Array<{ title?: string; snippet?: string }>;
    };
  };
  try {
    val = JSON.parse(jsonRaw) as typeof val;
  } catch {
    return null;
  }
  const items = val.query?.search;
  if (!Array.isArray(items) || items.length === 0) return null;
  const headings: string[] = [];
  const workflowSteps: string[] = [];
  const lines: string[] = [];

  for (const item of items.slice(0, MAX_SEARCH_RESULTS)) {
    const title = typeof item.title === 'string' ? item.title.trim() : '';
    const snippet = typeof item.snippet === 'string' ? stripInlineHtmlTags(item.snippet) : '';
    if (!title && !snippet) continue;
    if (title) pushUniqueCapped(headings, title, 8);
    const line = title && snippet ? `${title}: ${snippet}` : title || snippet;
    lines.push(line);
    pushUniqueCapped(workflowSteps, line.slice(0, 160), 6);
  }
  if (lines.length === 0) return null;
  const qClean = query.trim().slice(0, 120);
  const rawSummary = lines.join(' · ');
  return {
    id: stableWorkflowId(`topic:${qClean.toLowerCase()}`),
    url: searchUrl,
    host: 'en.wikipedia.org',
    title: qClean,
    summary: rawSummary.length > 600 ? `${rawSummary.slice(0, 600)}…` : rawSummary,
    headings,
    workflowSteps,
    apiTerms: extractApiTermsFromLines([...headings, ...lines]),
    sourceMode: 'topic_research',
    repoWorkflow: null,
    topicQuery: query.trim().slice(0, 200),
    updatedAtEpochMs: Date.now(),
  };
}

const WORKFLOW_STOPWORDS = new Set([
  'the', 'and', 'for', 'with', 'how', 'can', 'what', 'which', 'best', 'this', 'that',
  'from', 'into', 'does', 'will', 'would', 'could', 'should', 'tell', 'about', 'explain',
  'describe', 'show', 'give', 'more', 'info', 'detail', 'details', 'please', 'pls',
  'project', 'repo', 'repository', 'code', 'codes', 'workflow', 'summary', 'overview',
  'copy', 'same', 'create', 'make', 'generate', 'mirror', 'clone', 'here', 'folder',
  'folders', 'file', 'files', 'github', 'name', 'named', 'all', 'full', 'real', 'exact',
  'like', 'using', 'into', 'inside', 'workspace',
  'kya', 'kaise', 'konsi', 'kaunsi', 'hai', 'hain', 'karo', 'karna', 'karein',
  'batao', 'batayein', 'bataiye', 'samjhao', 'samjho', 'mujhe', 'mera', 'mere',
  'baare', 'bare', 'mein', 'aur', 'par', 'yeh', 'ye', 'iss',
]);

function damerauLevenshtein(a: string, b: string, maxDist: number): number {
  if (a === b) return 0;
  const la = a.length;
  const lb = b.length;
  if (Math.abs(la - lb) > maxDist) return maxDist + 1;
  const dp: number[][] = Array.from({ length: la + 1 }, () => new Array<number>(lb + 1).fill(0));
  for (let i = 0; i <= la; i++) dp[i][0] = i;
  for (let j = 0; j <= lb; j++) dp[0][j] = j;
  for (let i = 1; i <= la; i++) {
    let rowMin = maxDist + 1;
    for (let j = 1; j <= lb; j++) {
      const cost = a[i - 1] === b[j - 1] ? 0 : 1;
      let val = Math.min(dp[i - 1][j] + 1, dp[i][j - 1] + 1, dp[i - 1][j - 1] + cost);
      if (i > 1 && j > 1 && a[i - 1] === b[j - 2] && a[i - 2] === b[j - 1]) {
        val = Math.min(val, dp[i - 2][j - 2] + 1);
      }
      dp[i][j] = val;
      if (val < rowMin) rowMin = val;
    }
    if (rowMin > maxDist) return maxDist + 1;
  }
  return dp[la][lb];
}

function tokenizeAlphaNum(text: string): string[] {
  return text
    .toLowerCase()
    .split(/[^a-z0-9]+/)
    .filter((t) => t.length >= 3);
}

function maxFuzzyDistance(tokenLen: number): number {
  if (tokenLen <= 3) return 0;
  if (tokenLen <= 6) return 1;
  return 2;
}

function hasFuzzyTokenMatch(queryTok: string, targetTokens: string[]): boolean {
  const maxDist = maxFuzzyDistance(queryTok.length);
  if (maxDist === 0) return false;
  for (const cand of targetTokens) {
    if (Math.abs(cand.length - queryTok.length) > maxDist) continue;
    if (damerauLevenshtein(queryTok, cand, maxDist) <= maxDist) return true;
  }
  return false;
}

function extractOwnerRepoFromUrl(rawUrl: string): string {
  try {
    const u = new URL(rawUrl);
    if (u.hostname.toLowerCase().includes('github.com') || u.hostname.toLowerCase().includes('gitlab.com')) {
      const parts = u.pathname.split('/').filter(Boolean);
      if (parts.length >= 2) {
        return `${parts[0]} ${parts[1].replace(/\.git$/i, '')}`;
      }
    }
  } catch {
    // Ignore invalid URL strings.
  }
  return '';
}

/** Case-insensitive + typo-tolerant matcher across all learned workflow & research entries. */
export function matchLearnedWorkflows<T extends WebWorkflowEntry>(
  entries: T[],
  prompt: string,
  maxResults = 3,
): T[] {
  if (entries.length === 0 || maxResults <= 0) return [];
  const rawTokens = tokenizeAlphaNum(prompt);
  const queryTokens = rawTokens.filter((t) => !WORKFLOW_STOPWORDS.has(t));
  if (queryTokens.length === 0) return [];

  const scored: Array<{ score: number; entry: T }> = [];
  for (const entry of entries) {
    const rw = entry.repoWorkflow;
    const ownerRepo = extractOwnerRepoFromUrl(entry.url);
    const identityText = `${entry.title} ${ownerRepo} ${entry.topicQuery ?? ''}`.toLowerCase();
    const identityTokens = tokenizeAlphaNum(identityText);

    const snapText = (rw?.fileSnapshots ?? [])
      .map(
        (s) =>
          `${s.path} ${s.language} ${(s.imports ?? []).join(' ')} ${(s.keySymbols ?? []).join(' ')} ${(s.xmlIds ?? []).join(' ')}`,
      )
      .join(' ');
    const techText = [
      entry.host,
      ...(entry.headings ?? []),
      ...(entry.apiTerms ?? []),
      ...(rw?.stackLanguages ?? []),
      ...(rw?.workspaceModules ?? []),
      ...(rw?.entrypoints ?? []),
      ...(rw?.pipelineStages ?? []),
      ...(rw?.publicSymbols ?? []),
      snapText,
    ]
      .join(' ')
      .toLowerCase();
    const techTokens = tokenizeAlphaNum(techText);

    const bodyText = [
      entry.summary,
      ...(entry.workflowSteps ?? []),
      ...(rw?.dependencyEdges ?? []),
      ...(rw?.markers ?? []),
    ]
      .join(' ')
      .toLowerCase();

    let score = 0;
    for (const tok of queryTokens) {
      if (identityText.includes(tok)) {
        score += 6;
      } else if (hasFuzzyTokenMatch(tok, identityTokens)) {
        score += 4;
      } else if (techText.includes(tok)) {
        score += 3;
      } else if (hasFuzzyTokenMatch(tok, techTokens)) {
        score += 2;
      } else if (bodyText.includes(tok)) {
        score += 1;
      }
    }
    if (score > 0) {
      scored.push({ score, entry });
    }
  }

  return scored
    .sort((a, b) => b.score - a.score || (b.entry.updatedAtEpochMs ?? 0) - (a.entry.updatedAtEpochMs ?? 0))
    .slice(0, maxResults)
    .map((x) => x.entry);
}

/** Detects prompts asking about actual code logic / internals inside a learned repo. */
export function isCodeLogicQuery(prompt: string): boolean {
  const trimmed = prompt.trim();
  const lower = trimmed.toLowerCase();
  if (!trimmed || lower.startsWith('/')) return false;
  return (
    [
      'what inside code',
      "what's inside code",
      'whats inside code',
      'what is inside code',
      'what inside ',
      "what's inside ",
      'inside the code',
      'code logic',
      'how does ',
      'kaise kaam karta',
      'kaise kam karta',
      'andar ka code',
      'code samjhao',
      'code explain',
    ].some((p) => lower.includes(p)) ||
    ['अंदर का कोड', 'कोड लॉजिक', 'कैसे काम करता'].some((p) => trimmed.includes(p))
  );
}

/**
 * Detects explicit requests to mirror a learned GitHub repo's real folder structure,
 * filenames, and cached source code into the active workspace.
 */
export function isMirrorLearnedRepoPrompt(prompt: string): boolean {
  const trimmed = prompt.trim();
  const lower = trimmed.toLowerCase();
  if (!trimmed || lower.startsWith('/')) return false;
  if (
    trimmed.endsWith('?') ||
    /^(how|what|why|when|where|can you explain|kaise|kya|kyun|batao|guide|steps)\b/i.test(lower)
  ) {
    return false;
  }
  const explicitPhrases = [
    'copy same workflow',
    'create same here',
    'mirror repo',
    'mirror learned repo',
    'mirror github',
    'same folder files and codes',
    'same folder files and code',
    'same folder files',
    'same files and codes',
    'same files and code',
    'same folder and files',
    'copy same repo',
    'create same repo',
    'clone same',
  ];
  if (explicitPhrases.some((p) => lower.includes(p))) return true;
  const hasActionVerb = /\b(copy|create|mirror|clone|recreate)\b/i.test(lower);
  const hasSame = /\b(same|exact)\b/i.test(lower);
  const hasTarget = /\b(workflow|repo|repository|folder|folders|files?|codes?)\b/i.test(lower);
  return hasActionVerb && hasSame && hasTarget;
}

/**
 * Extracts a clean repo name hint (e.g. `LibreCuts` or `tharunbirla/LibreCuts`) from
 * a mirroring prompt like "Copy same workflow to GitHub repository name LibreCuts and create same here folder files and codes".
 */
export function extractMirrorRepoHint(prompt: string): string {
  const trimmed = prompt.trim();
  const ownerRepoMatch = trimmed.match(/\b([A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+)\b/);
  if (ownerRepoMatch && !ownerRepoMatch[1].includes('..') && !/^(folder|file|code)/i.test(ownerRepoMatch[1])) {
    return ownerRepoMatch[1];
  }
  const namedMatch = trimmed.match(
    /\b(?:repo(?:sitory)?\s+name(?:d)?|github\s+repo(?:sitory)?|mirror\s+repo(?:sitory)?|mirror|from)\s+([A-Za-z0-9_.-]{2,})/i,
  );
  if (namedMatch?.[1] && !WORKFLOW_STOPWORDS.has(namedMatch[1].toLowerCase())) {
    return namedMatch[1];
  }
  return trimmed;
}

/**
 * Picks the primary entrypoint file to open in the Code Editor after mirroring a repo.
 */
export function pickPrimaryMirrorEntrypoint(created: string[], entrypoints?: string[]): string | null {
  if (created.length === 0) return null;
  const createdLower = new Map<string, string>();
  for (const path of created) {
    createdLower.set(path.toLowerCase(), path);
  }
  for (const ep of entrypoints ?? []) {
    const match = createdLower.get(ep.replace(/\\/g, '/').toLowerCase());
    if (match) return match;
  }
  const preferredNames = [
    'mainactivity.kt', 'mainactivity.java', 'main.kt', 'main.rs', 'lib.rs',
    'app.tsx', 'main.tsx', 'main.ts', 'index.tsx', 'index.ts', 'index.js',
    'main.py', 'main.go', 'main.cpp', 'main.c', 'androidmanifest.xml', 'readme.md',
  ];
  for (const name of preferredNames) {
    const found = created.find((p) => (p.toLowerCase().split('/').pop() ?? p.toLowerCase()) === name);
    if (found) return found;
  }
  const firstCode = created.find((p) => /\.(kt|java|rs|tsx|ts|js|py|go|cpp|c|xml)$/i.test(p));
  return firstCode ?? created[0];
}

/** Detects explicit commands to scaffold/create files from a learned repo (respecting Question-First Guard). */
export function isRepoScaffoldCreatePrompt(prompt: string): boolean {
  if (isMirrorLearnedRepoPrompt(prompt)) return true;
  const trimmed = prompt.trim();
  const lower = trimmed.toLowerCase();
  if (!trimmed || lower.startsWith('/')) return false;
  if (
    trimmed.endsWith('?') ||
    /^(how|what|why|when|where|can you explain|kaise|kya|kyun|batao|guide|steps)\b/i.test(lower)
  ) {
    return false;
  }
  if (
    [
      'create same ',
      'create files from ',
      'create file from ',
      'copy files from ',
      'copy same ',
      'scaffold from ',
      'scaffold ',
      'jaisi file',
      'jaisi files',
      'ki file banao',
      'ki files banao',
      'ka file banao',
      'ke files banao',
      'same file banao',
      'same files banao',
    ].some((p) => lower.includes(p))
  ) {
    return true;
  }
  const hasCreateVerb = /\b(create|make|generate|scaffold|banao)\b/i.test(lower);
  const hasFileWord = /\b(file|files|code|project)\b/i.test(lower);
  const hasHereOrSame = /\b(same|here|yahan|yaha)\b/i.test(lower);
  return hasCreateVerb && hasFileWord && hasHereOrSame;
}

/** Detects prompts like "tell me about <name>", "<name> ka workflow samjhao", or code-logic queries. */
export function isNamedWorkflowQuery(prompt: string): boolean {
  const trimmed = prompt.trim();
  const lower = trimmed.toLowerCase();
  if (!trimmed || lower.startsWith('/')) return false;
  if (isRepoScaffoldCreatePrompt(trimmed) || isMirrorLearnedRepoPrompt(trimmed)) return false;
  if (lower.includes('tell me about yourself')) return false;
  if (isCodeLogicQuery(trimmed)) return true;
  return (
    /\btell me about\s+[a-z0-9_.-]{2,}/i.test(lower) ||
    /\bwhat (?:is|does)\s+[a-z0-9_.-]{3,}/i.test(lower) ||
    /\b[a-z0-9_.-]{3,}\s+(?:ka|ke|ki)\s+workflow(?:\s+samjhao|\s+samjho|\s+batao|\s+batayein)?\b/i.test(lower) ||
    /\b[a-z0-9_.-]{3,}\s+workflow\s+(?:samjhao|samjho|batao|batayein|explain)\b/i.test(lower) ||
    /\b[a-z0-9_.-]{3,}\s+ke\s+baare?\s+mein(?:\s+batao|\s+batayein|\s+samjhao)?\b/i.test(lower) ||
    /\bexplain\s+[a-z0-9_.-]{3,}\b/i.test(lower) ||
    /(?:का\s+वर्क[फफ़्]*लो|के\s+बारे\s+में\s+बताओ|को\s+समझाओ)/.test(trimmed)
  );
}

function summarizeExcerptBehaviors(excerpt: string): string[] {
  const notes: string[] = [];
  const lower = excerpt.toLowerCase();
  if (lower.includes('setcontentview(')) notes.push('binds Activity UI layout');
  if (lower.includes('findviewbyid') || lower.includes('binding')) notes.push('wires layout view references');
  if (lower.includes('setonclicklistener') || lower.includes('onclick')) notes.push('handles button click actions');
  if (lower.includes('mediaextractor') || lower.includes('mediacodec')) {
    notes.push('demuxes/decodes media frames via MediaCodec');
  }
  if (lower.includes('mediamuxer') || lower.includes('ffmpeg')) notes.push('muxes or exports output media');
  if (lower.includes('external fun') || lower.includes('jni') || lower.includes('system.loadlibrary')) {
    notes.push('bridges to native C/C++/Rust layer via JNI');
  }
  if (lower.includes('coroutine') || lower.includes('suspend fun') || lower.includes('async fn')) {
    notes.push('runs asynchronous background work');
  }
  if (lower.includes('intent(') || lower.includes('startactivity') || lower.includes('activityresult')) {
    notes.push('opens picker/secondary Android screens via Intent');
  }
  if (notes.length === 0) {
    for (const rawLine of excerpt.split(/\r?\n/)) {
      const t = rawLine.trim();
      if (
        !t ||
        t.startsWith('//') ||
        t.startsWith('/*') ||
        t.startsWith('*') ||
        t.startsWith('import ') ||
        t.startsWith('package ') ||
        t.startsWith('use ')
      ) {
        continue;
      }
      if (t.length >= 12) {
        notes.push(`starts with \`${t.length > 72 ? `${t.slice(0, 72)}…` : t}\``);
        break;
      }
    }
  }
  return notes.slice(0, 4);
}

/** Narrates actual code behavior and call flow from bounded per-file snapshots. */
export function formatCodeLogicExplanation(
  entry: WebWorkflowEntry,
  locale: 'english' | 'hinglish' | 'hindi' = 'english',
): string {
  const snapshots = entry.repoWorkflow?.fileSnapshots ?? [];
  if (snapshots.length === 0) {
    return formatLearnedWorkflowDetail(entry, locale);
  }

  const lines: string[] = [];
  lines.push(
    locale === 'hindi'
      ? `कोड लॉजिक और फ़्लो (${entry.title}):`
      : `Code logic & call flow (${entry.title}):`,
  );

  const entryNodes: string[] = [];
  const handlerNodes: string[] = [];
  const coreNodes: string[] = [];
  const outputNodes: string[] = [];

  for (const snap of snapshots) {
    const lp = snap.path.toLowerCase();
    const le = (snap.codeExcerpt ?? '').toLowerCase();
    if (
      lp.includes('activity') ||
      lp.includes('manifest') ||
      lp.includes('res/layout/') ||
      lp.endsWith('main.rs') ||
      lp.endsWith('main.kt') ||
      lp.endsWith('index.ts') ||
      lp.endsWith('app.tsx')
    ) {
      pushUniqueCapped(entryNodes, snap.path, 3);
    }
    if (
      le.includes('onclick') ||
      le.includes('oncreate(') ||
      le.includes('setcontentview') ||
      le.includes('handler') ||
      le.includes('invoke(') ||
      le.includes('external fun')
    ) {
      pushUniqueCapped(handlerNodes, snap.path, 3);
    }
    if (
      lp.includes('codec') ||
      lp.includes('core') ||
      lp.includes('engine') ||
      lp.includes('timeline') ||
      lp.includes('render') ||
      lp.includes('lib.rs') ||
      le.includes('mediacodec') ||
      le.includes('mediaextractor')
    ) {
      pushUniqueCapped(coreNodes, snap.path, 3);
    }
    if (
      lp.includes('export') ||
      lp.includes('mux') ||
      lp.includes('save') ||
      le.includes('mediamuxer') ||
      le.includes('write')
    ) {
      pushUniqueCapped(outputNodes, snap.path, 3);
    }
  }

  const flowChain: string[] = [];
  if (entryNodes.length > 0) flowChain.push(`Entry/UI (${entryNodes.join(', ')})`);
  if (handlerNodes.length > 0) flowChain.push(`Handlers (${handlerNodes.join(', ')})`);
  if (coreNodes.length > 0) flowChain.push(`Core logic (${coreNodes.join(', ')})`);
  if (outputNodes.length > 0) flowChain.push(`Output (${outputNodes.join(', ')})`);
  if (flowChain.length > 0) {
    lines.push(
      locale === 'hindi'
        ? `कॉल फ़्लो: ${flowChain.join(' -> ')}`
        : `Call flow: ${flowChain.join(' -> ')}`,
    );
  }

  for (const snap of snapshots.slice(0, 6)) {
    lines.push(`- ${snap.path} [${snap.language}]`);
    if (snap.xmlIds.length > 0) {
      lines.push(
        locale === 'hindi'
          ? `  लेआउट / IDs: ${snap.xmlIds.slice(0, 8).join(', ')}`
          : `  Layouts / IDs: ${snap.xmlIds.slice(0, 8).join(', ')}`,
      );
    }
    if (snap.imports.length > 0) {
      lines.push(
        locale === 'hindi'
          ? `  इम्पोर्ट्स / ब्रिज: ${snap.imports.slice(0, 6).join(', ')}`
          : `  Imports / bridge: ${snap.imports.slice(0, 6).join(', ')}`,
      );
    }
    if (snap.keySymbols.length > 0) {
      lines.push(
        locale === 'hindi'
          ? `  मुख्य सिंबल्स: ${snap.keySymbols.slice(0, 8).join(', ')}`
          : `  Key symbols: ${snap.keySymbols.slice(0, 8).join(', ')}`,
      );
    }
    const behaviors = summarizeExcerptBehaviors(snap.codeExcerpt ?? '');
    if (behaviors.length > 0) {
      lines.push(
        locale === 'hindi'
          ? `  क्या करता है: ${behaviors.join('; ')}`
          : `  Behavior: ${behaviors.join('; ')}`,
      );
    }
  }

  return lines.join('\n');
}

/** Renders a full, localized summary of an indexed learned workflow / GitHub repo / research note. */
export function formatLearnedWorkflowDetail(
  entry: WebWorkflowEntry,
  locale: 'english' | 'hinglish' | 'hindi' = 'english',
): string {
  const rw = entry.repoWorkflow;
  const sourceLabel =
    entry.sourceMode === 'github_repo'
      ? 'GitHub Repo'
      : entry.sourceMode === 'multi_file'
        ? 'Multi-file snippets'
        : entry.sourceMode === 'topic_research'
          ? 'Web Research'
          : entry.sourceMode === 'excerpt'
            ? 'Saved excerpt'
            : entry.host;

  const lines: string[] = [];
  if (locale === 'hindi') {
    lines.push(`सीखे गए वर्कफ़्लो का सारांश — ${entry.title} (${sourceLabel})`);
  } else if (locale === 'hinglish') {
    lines.push(`Learned workflow summary — ${entry.title} (${sourceLabel})`);
  } else {
    lines.push(`Learned workflow summary — ${entry.title} (${sourceLabel})`);
  }

  if (entry.url && entry.sourceMode !== 'topic_research') {
    lines.push(locale === 'hindi' ? `स्रोत: ${entry.url}` : `Source: ${entry.url}`);
  } else if (entry.topicQuery) {
    lines.push(locale === 'hindi' ? `विषय: ${entry.topicQuery}` : `Topic: ${entry.topicQuery}`);
  }

  if (rw) {
    if (rw.filesAnalyzed > 0) {
      lines.push(
        locale === 'hindi'
          ? `इंडेक्स की गई सोर्स फ़ाइलें: ${rw.filesAnalyzed}`
          : locale === 'hinglish'
            ? `Indexed source files: ${rw.filesAnalyzed}`
            : `Indexed source files: ${rw.filesAnalyzed}`,
      );
    }
    if (rw.purpose) {
      lines.push(
        locale === 'hindi'
          ? `उद्देश्य (Purpose): ${rw.purpose}`
          : `Purpose: ${rw.purpose}`,
      );
    }
    if (rw.stackLanguages.length > 0) {
      lines.push(
        locale === 'hindi'
          ? `टेक स्टैक: ${rw.stackLanguages.join(', ')}`
          : `Detected stack: ${rw.stackLanguages.join(', ')}`,
      );
    }
    if (rw.entrypoints.length > 0 || rw.workspaceModules.length > 0) {
      const entryPart = rw.entrypoints.length > 0 ? rw.entrypoints.slice(0, 3).join(', ') : '';
      const modPart = rw.workspaceModules.length > 0 ? rw.workspaceModules.slice(0, 5).join(', ') : '';
      const combined = [entryPart, modPart].filter(Boolean).join(' · ');
      lines.push(
        locale === 'hindi'
          ? `एंट्री पॉइंट और मॉड्यूल: ${combined}`
          : `Entry Point & Modules: ${combined}`,
      );
    }
    const rawFlow =
      (rw.executionFlow?.length ?? 0) > 0 ? rw.executionFlow! : rw.pipelineStages;
    const flow = deduplicateWorkflowSteps(rawFlow, { excludePurpose: rw.purpose, maxSteps: 6 });
    if (flow.length > 0) {
      lines.push(
        locale === 'hindi'
          ? `कैसे काम करता है (How it works): ${flow.join(' -> ')}`
          : `How it works: ${flow.join(' -> ')}`,
      );
    }
    if (rw.dependencyEdges.length > 0) {
      lines.push(
        locale === 'hindi'
          ? `डिपेंडेंसी लिंक्स: ${rw.dependencyEdges.slice(0, 4).join('; ')}`
          : `Dependencies: ${rw.dependencyEdges.slice(0, 4).join('; ')}`,
      );
    }
    const symbols = rw.publicSymbols.length > 0 ? rw.publicSymbols : entry.apiTerms;
    if (symbols.length > 0) {
      lines.push(
        locale === 'hindi'
          ? `मुख्य सिंबल्स / APIs: ${symbols.slice(0, 8).join(', ')}`
          : `Main symbols / APIs: ${symbols.slice(0, 8).join(', ')}`,
      );
    }
    if (rw.markers.length > 0) {
      lines.push(
        locale === 'hindi'
          ? `नोट्स (TODO/stub): ${rw.markers.length}`
          : `Markers (TODO/stub): ${rw.markers.length}`,
      );
    }
    if ((rw.fileSnapshots?.length ?? 0) > 0) {
      lines.push('');
      lines.push(formatCodeLogicExplanation(entry, locale));
    }
  } else {
    if (entry.summary) {
      lines.push(entry.summary);
    }
    if (entry.headings.length > 0) {
      lines.push(
        locale === 'hindi'
          ? `मुख्य शीर्षक: ${entry.headings.slice(0, 5).join(' · ')}`
          : `Key sections: ${entry.headings.slice(0, 5).join(' · ')}`,
      );
    }
    if (entry.workflowSteps.length > 0) {
      lines.push(
        locale === 'hindi' ? 'मुख्य कदम:' : locale === 'hinglish' ? 'Key steps:' : 'Key steps:',
      );
      for (const step of entry.workflowSteps.slice(0, 4)) {
        lines.push(`- ${step}`);
      }
    }
    if (entry.apiTerms.length > 0) {
      lines.push(
        locale === 'hindi'
          ? `मुख्य APIs / शब्द: ${entry.apiTerms.slice(0, 8).join(', ')}`
          : `Main symbols / APIs: ${entry.apiTerms.slice(0, 8).join(', ')}`,
      );
    }
  }

  return lines.join('\n');
}

export type NormalizedFetchKind = 'standard' | 'base64_text' | 'maven_xml';

export interface NormalizedDocCandidate {
  url: string;
  kind: NormalizedFetchKind;
}

function hasSafePathSegments(parts: string[]): boolean {
  return (
    parts.length > 0 &&
    parts.every((p) => p.length > 0 && p !== '.' && p !== '..' && !p.includes('\\'))
  );
}

function pushHttpsCandidate(
  out: NormalizedDocCandidate[],
  url: string,
  kind: NormalizedFetchKind,
): void {
  if (!url.startsWith('https://')) return;
  if (!out.some((c) => c.url === url)) {
    out.push({ url, kind });
  }
}

/**
 * Auto-normalizes public GitHub, GitLab, Bitbucket, googlesource, and Maven URLs
 * to raw HTTPS endpoints. Callers MUST still validate every candidate against
 * public-host/private-IP blocking and the `trainingInternetEnabled` gate before fetching.
 */
export function normalizeDocSourceUrls(rawUrl: string): NormalizedDocCandidate[] {
  const trimmed = rawUrl.trim();
  if (!trimmed.toLowerCase().startsWith('https://')) {
    return [];
  }
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    return [];
  }
  if (parsed.protocol !== 'https:' || parsed.username || parsed.password) {
    return [];
  }
  const rawAfterScheme = trimmed.slice('https://'.length);
  const rawPathPart = rawAfterScheme.split(/[?#]/, 1)[0] ?? '';
  const decodedRawPath = (() => {
    try {
      return decodeURIComponent(rawPathPart);
    } catch {
      return rawPathPart;
    }
  })();
  if (
    rawPathPart.includes('..') ||
    decodedRawPath.includes('..') ||
    rawPathPart.includes('\\') ||
    decodedRawPath.includes('\\')
  ) {
    return [];
  }

  const host = parsed.hostname.replace(/^\[|\]$/g, '').replace(/\.$/, '').toLowerCase();
  const segments = parsed.pathname.split('/').filter(Boolean);
  const out: NormalizedDocCandidate[] = [];

  // GitHub
  if (host === 'github.com' && hasSafePathSegments(segments)) {
    if (segments.length === 2) {
      const owner = segments[0];
      const repo = segments[1].replace(/\.git$/i, '');
      if (repo) {
        pushHttpsCandidate(out, `https://raw.githubusercontent.com/${owner}/${repo}/main/README.md`, 'standard');
        pushHttpsCandidate(out, `https://raw.githubusercontent.com/${owner}/${repo}/master/README.md`, 'standard');
        return out;
      }
    } else if (segments.length >= 5 && segments[2] === 'blob') {
      const owner = segments[0];
      const repo = segments[1].replace(/\.git$/i, '');
      const branch = segments[3];
      const filePath = segments.slice(4).join('/');
      pushHttpsCandidate(out, `https://raw.githubusercontent.com/${owner}/${repo}/${branch}/${filePath}`, 'standard');
      return out;
    }
  }

  // GitLab
  if (host === 'gitlab.com' && hasSafePathSegments(segments)) {
    if (segments.length === 2) {
      const owner = segments[0];
      const repo = segments[1].replace(/\.git$/i, '');
      if (repo) {
        pushHttpsCandidate(out, `https://gitlab.com/${owner}/${repo}/-/raw/main/README.md`, 'standard');
        pushHttpsCandidate(out, `https://gitlab.com/${owner}/${repo}/-/raw/master/README.md`, 'standard');
        return out;
      }
    } else if (segments.length >= 6 && segments[2] === '-' && segments[3] === 'blob') {
      const owner = segments[0];
      const repo = segments[1].replace(/\.git$/i, '');
      const branch = segments[4];
      const filePath = segments.slice(5).join('/');
      pushHttpsCandidate(out, `https://gitlab.com/${owner}/${repo}/-/raw/${branch}/${filePath}`, 'standard');
      return out;
    }
  }

  // Bitbucket
  if (host === 'bitbucket.org' && hasSafePathSegments(segments)) {
    if (segments.length >= 5 && segments[2] === 'src') {
      const owner = segments[0];
      const repo = segments[1].replace(/\.git$/i, '');
      const branch = segments[3];
      const filePath = segments.slice(4).join('/');
      pushHttpsCandidate(out, `https://bitbucket.org/${owner}/${repo}/raw/${branch}/${filePath}`, 'standard');
      return out;
    }
  }

  // Google / Android Git Repos (*.googlesource.com)
  if (host.endsWith('.googlesource.com') && host.length > '.googlesource.com'.length && hasSafePathSegments(segments)) {
    const plusIdx = segments.indexOf('+');
    if (plusIdx >= 1 && segments.length > plusIdx + 2) {
      const nextUrl = new URL(parsed.toString());
      nextUrl.hash = '';
      if (!nextUrl.searchParams.has('format')) {
        nextUrl.searchParams.set('format', 'TEXT');
      }
      pushHttpsCandidate(out, nextUrl.toString(), 'base64_text');
      return out;
    }
    const repoPath = segments.join('/');
    pushHttpsCandidate(out, `https://${host}/${repoPath}/+/HEAD/README.md?format=TEXT`, 'base64_text');
    return out;
  }

  // Maven Central & MvnRepository artifact pages
  if (
    (host === 'central.sonatype.com' || host === 'mvnrepository.com') &&
    segments.length === 4 &&
    segments[0] === 'artifact' &&
    hasSafePathSegments(segments)
  ) {
    const group = segments[1];
    const artifact = segments[2];
    const version = segments[3];
    if (!group.includes('..') && /^[a-zA-Z0-9._-]+$/.test(group)) {
      const groupPath = group.replace(/\./g, '/');
      pushHttpsCandidate(
        out,
        `https://repo1.maven.org/maven2/${groupPath}/${artifact}/${version}/${artifact}-${version}.pom`,
        'maven_xml',
      );
      if (host === 'mvnrepository.com') {
        pushHttpsCandidate(
          out,
          `https://dl.google.com/dl/android/maven2/${groupPath}/${artifact}/${version}/${artifact}-${version}.pom`,
          'maven_xml',
        );
      }
      return out;
    }
  }

  // Direct .pom / maven-metadata.xml links on repo1.maven.org or dl.google.com
  const lowerPath = parsed.pathname.toLowerCase();
  if (
    (host === 'repo1.maven.org' || host === 'dl.google.com') &&
    (lowerPath.endsWith('.pom') || lowerPath.endsWith('maven-metadata.xml'))
  ) {
    pushHttpsCandidate(out, parsed.toString(), 'maven_xml');
    return out;
  }

  pushHttpsCandidate(out, parsed.toString(), 'standard');
  return out;
}

/** Safely decodes bounded UTF-8 base64 text (for `googlesource.com?format=TEXT`). */
export function safeDecodeBase64Text(raw: string, maxBytes = 512 * 1024): string | null {
  const cleaned = raw.replace(/\s+/g, '');
  if (!cleaned || cleaned.length > maxBytes || cleaned.length % 4 !== 0) return null;
  if (!/^[A-Za-z0-9+/]+={0,2}$/.test(cleaned)) return null;
  try {
    const bin = atob(cleaned);
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) {
      const code = bin.charCodeAt(i);
      if (code === 0) return null;
      bytes[i] = code;
    }
    return new TextDecoder('utf-8', { fatal: true }).decode(bytes);
  } catch {
    return null;
  }
}

function firstXmlTagValue(xml: string, tag: string): string | null {
  const re = new RegExp(`<${tag}(?:\\s[^>]*)?>([\\s\\S]*?)</${tag}>`, 'i');
  const match = xml.match(re);
  if (!match) return null;
  return match[1].replace(/<[^>]+>/g, ' ').replace(/\s+/g, ' ').trim() || null;
}

/** Extracts `<name>`, `<description>`, `<dependencies>`, and `<versioning>` summary from Maven XML. */
export function extractMavenXmlSummary(
  originalUrl: string,
  host: string,
  xml: string,
  sourceMode: 'web' | 'excerpt',
): WebWorkflowEntry {
  const bounded = xml.slice(0, 512 * 1024);
  const groupId = firstXmlTagValue(bounded, 'groupId');
  const artifactId = firstXmlTagValue(bounded, 'artifactId');
  const version = firstXmlTagValue(bounded, 'version');
  const name = firstXmlTagValue(bounded, 'name');
  const description = firstXmlTagValue(bounded, 'description');
  const latest = firstXmlTagValue(bounded, 'latest');
  const release = firstXmlTagValue(bounded, 'release');

  const headings: string[] = [];
  const workflowSteps: string[] = [];
  const apiTerms: string[] = [];
  const summaryParts: string[] = [];

  const title =
    name ??
    (groupId && artifactId ? `${groupId}:${artifactId}` : artifactId ?? host);

  if (groupId && artifactId) {
    const coord = version ? `${groupId}:${artifactId}:${version}` : `${groupId}:${artifactId}`;
    headings.push(coord);
    apiTerms.push(`${groupId}:${artifactId}`);
    summaryParts.push(`Artifact: ${coord}`);
  }
  if (description) summaryParts.push(description);

  const versionMatches = [...bounded.matchAll(/<version>([^<]+)<\/version>/gi)]
    .map((m) => m[1].trim())
    .filter(Boolean);
  if (latest || release || /<versioning\b/i.test(bounded)) {
    const bits: string[] = [];
    if (latest) bits.push(`latest=${latest}`);
    if (release) bits.push(`release=${release}`);
    if (versionMatches.length > 0) bits.push(`${versionMatches.length} versions`);
    if (bits.length > 0) {
      const line = `Versioning: ${bits.join(', ')}`;
      headings.push('Versioning');
      workflowSteps.push(line);
      summaryParts.push(line);
    }
  }

  const depItems: string[] = [];
  for (const match of bounded.matchAll(/<dependency>([\s\S]*?)<\/dependency>/gi)) {
    if (depItems.length >= 8) break;
    const block = match[1];
    const dg = firstXmlTagValue(block, 'groupId') ?? '';
    const da = firstXmlTagValue(block, 'artifactId') ?? '';
    const dv = firstXmlTagValue(block, 'version');
    if (da) {
      const label = dg ? (dv ? `${dg}:${da}:${dv}` : `${dg}:${da}`) : (dv ? `${da}:${dv}` : da);
      depItems.push(label);
      if (apiTerms.length < 10) apiTerms.push(label);
    }
  }
  if (depItems.length > 0) {
    headings.push('Dependencies');
    const line = `Dependencies: ${depItems.join(', ')}`;
    workflowSteps.push(line.length > 160 ? `${line.slice(0, 160)}…` : line);
    summaryParts.push(line);
  }

  const rawSummary = summaryParts.join(' · ') || title;
  let hash = 0x811c9dc5;
  for (let i = 0; i < originalUrl.length; i++) {
    hash ^= originalUrl.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193) >>> 0;
  }

  return {
    id: `wf_${hash.toString(16).padStart(8, '0')}`,
    url: originalUrl,
    host,
    title: title.length > 120 ? `${title.slice(0, 120)}…` : title,
    summary: rawSummary.length > 600 ? `${rawSummary.slice(0, 600)}…` : rawSummary,
    headings,
    workflowSteps,
    apiTerms,
    sourceMode,
    updatedAtEpochMs: Date.now(),
  };
}

export type ProposalStatus = 'pending' | 'applied' | 'dismissed';

export interface CorrectionLesson {
  prompt_pattern: string;
  wrong_intent: string;
  expected_intent: string;
  count: number;
  updated_at_ms: number;
}

export interface ProposedImprovement {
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
  status: ProposalStatus;
  source: string;
  created_at_ms: number;
}

export type SelfImprovementRunStatus = 'idle' | 'running' | 'paused' | 'completed';

export interface SelfImprovementsState {
  schema_version: number;
  weights_frozen: boolean;
  self_improvement_enabled: boolean;
  last_audit_at_ms: number | null;
  run_status?: SelfImprovementRunStatus;
  progress_percent?: number;
  stage_label?: string;
  last_run_summary?: string | null;
  target_workflow?: string | null;
  workflow_match_summary?: WorkflowMatchSummary | null;
  workflow_graph?: CompactWorkflowGraph | null;
  workflow_graphs?: CompactWorkflowGraph[];
  memory_matches?: InternalMemoryMatch[];
  thinking_trace?: ThinkingTrace | null;
  corrections: CorrectionLesson[];
  proposals: ProposedImprovement[];
}

export interface ShortTermTurn {
  prompt: string;
  intentKind: string;
  targetFile: string | null;
  topic: string | null;
}

export function detectCorrectionIntent(
  prompt: string,
): { wrongIntent: string; expectedIntent: string; instruction: string } | null {
  const trimmed = prompt.trim();
  if (!trimmed) return null;
  const cleaned = trimmed
    .toLowerCase()
    .replace(/[.!?।]+$/g, '')
    .trim();

  if (
    [
      'nahi, file mat banao',
      'nahi file mat banao',
      'file mat banao',
      "no, don't create a file",
      "don't create a file",
      'dont create a file',
      'do not create a file',
      'sirf samjhao',
      'just explain',
      'only explain',
    ].some((p) => cleaned.includes(p)) ||
    ['फ़ाइल मत बनाओ', 'सिर्फ समझाओ', 'केवल समझाओ'].some((p) => trimmed.includes(p))
  ) {
    return { wrongIntent: 'CreateFile', expectedIntent: 'AnswerOnly', instruction: trimmed };
  }

  if (
    ['galat repo uthaya', 'galat repo', 'wrong repo', 'wrong repository'].some((p) =>
      cleaned.includes(p),
    ) ||
    trimmed.includes('गलत रेपो')
  ) {
    return { wrongIntent: 'ResearchRepo', expectedIntent: 'ResearchTopic', instruction: trimmed };
  }

  if (
    [
      'complete code chahiye',
      'poora code chahiye',
      'full code chahiye',
      'incomplete mirror',
      'need complete code',
    ].some((p) => cleaned.includes(p)) ||
    trimmed.includes('पूरा कोड चाहिए')
  ) {
    return {
      wrongIntent: 'PartialMirror',
      expectedIntent: 'MirrorLearnedRepo',
      instruction: trimmed,
    };
  }

  if (
    ['nahi yeh nahi', 'nahi ye nahi', 'galat', 'galat hai', 'wrong', 'not that'].includes(
      cleaned,
    ) ||
    ['नहीं यह नहीं', 'गलत', 'गलत है'].includes(trimmed.replace(/[।.!?]+$/g, '').trim())
  ) {
    return { wrongIntent: 'PreviousIntent', expectedIntent: 'AnswerOnly', instruction: trimmed };
  }

  return null;
}

export function detectResearchTopicRequest(
  prompt: string,
): { query: string; preferGitHub: boolean; sourceHint: 'github' | 'bing' | 'general' } | null {
  const trimmed = prompt.trim();
  if (!trimmed) return null;
  const cleaned = trimmed.toLowerCase().replace(/[.!?]+$/g, '').trim();

  const isGitHub =
    cleaned.includes('github pe ') ||
    cleaned.includes('github par ') ||
    cleaned.includes('on github') ||
    cleaned.includes('search github for ');
  const isBing =
    cleaned.includes('bing pe ') ||
    cleaned.includes('bing par ') ||
    cleaned.includes('bing search');
  const isResearch =
    cleaned.startsWith('research about ') ||
    cleaned.startsWith('research on ') ||
    ((cleaned.includes('search karke notes banao') || cleaned.includes('notes banao')) &&
      (isBing || isGitHub));

  if (!isGitHub && !isBing && !isResearch) return null;

  const query = trimmed
    .replace(/\b(?:github|bing)\s+(?:pe|par)\s+/gi, '')
    .replace(/\bsearch\s+github\s+for\s+/gi, '')
    .replace(/\bresearch\s+(?:about|on)\s+/gi, '')
    .replace(/\bsearch\s+karke\s+notes\s+banao\b/gi, '')
    .replace(/\bnotes\s+banao\b/gi, '')
    .replace(/\bsearch\s+karo\b/gi, '')
    .replace(/\bon\s+github\b/gi, '')
    .replace(/\s+/g, ' ')
    .trim();

  if (!query) return null;
  return {
    query,
    preferGitHub: isGitHub,
    sourceHint: isGitHub ? 'github' : isBing ? 'bing' : 'general',
  };
}

export function resolveFollowUpPrompt(
  prompt: string,
  history: ShortTermTurn[],
): string {
  const trimmed = prompt.trim();
  if (!trimmed || history.length === 0) return trimmed;
  const lower = trimmed.toLowerCase();
  const last = history[history.length - 1];

  if (
    [
      'isko fix karo',
      'isse fix karo',
      'isey fix karo',
      'fix it',
      'fix this',
      'isko theek karo',
      'isko sudharo',
    ].some((p) => lower.includes(p)) &&
    last.targetFile
  ) {
    return `fix ${last.targetFile}`;
  }

  if (
    ['aur add karo', 'or add karo', 'more ideas', 'aur ideas', 'aur batao', 'add more'].some((p) =>
      lower.includes(p),
    ) &&
    (last.intentKind === 'idea_brainstorm' || last.intentKind === 'improve_project')
  ) {
    return 'suggest new features';
  }

  if (
    ['same pattern yahan lagao', 'same pattern here', 'yahi pattern lagao', 'apply same pattern'].some(
      (p) => lower.includes(p),
    ) &&
    last.topic
  ) {
    return `copy same workflow from ${last.topic}`;
  }

  return trimmed;
}

export type RiskLevel = 'low' | 'medium' | 'high';

export interface ReasoningStage {
  stage: number;
  key: string;
  title: string;
  summary: string;
  highlights: string[];
}

export interface ThinkingReport {
  id: string;
  prompt_summary: string;
  locale: string;
  resolved_prompt: string;
  intent_kind: string;
  confidence: number;
  risk_level: RiskLevel;
  negated_or_guarded: boolean;
  blocked_reason: string | null;
  critique_notes: string[];
  refined_plan: string[];
  reflection_lesson: string | null;
  stages: ReasoningStage[];
  created_at_ms: number;
}

export interface DatasetStats {
  verified_total: number;
  rejected_total: number;
  train_count: number;
  val_count: number;
  by_language: Record<string, number>;
  by_human_lang: Record<string, number>;
  malformed_lines: number;
}

export interface MinedRepairRule {
  id: string;
  language: string;
  pattern: string;
  replacement: string;
  source_prompt: string;
  verified_hits: number;
  confidence: number;
  created_at_ms: number;
}

export interface AutoLearningStatus {
  weights_frozen: boolean;
  self_improvement_enabled: boolean;
  training_internet_enabled: boolean;
  mined_rules_count: number;
  session_turn_count: number;
  active_file: string | null;
  last_error_code: string | null;
  dataset: DatasetStats;
  recent_rules: MinedRepairRule[];
  latest_thinking_id: string | null;
}

export interface SelfSearchFinding {
  id: string;
  category: string;
  title: string;
  target_path: string;
  line: number;
  rationale: string;
  old_snippet: string | null;
  new_snippet: string | null;
  score: number;
}

export interface AutoLearnReport {
  internet_enabled: boolean;
  learned: string[];
  skipped: string[];
  errors: string[];
  notes: string[];
}

export interface SelfSearchUpgradeReport {
  internal_findings: SelfSearchFinding[];
  staged_proposals: number;
  external_learn: AutoLearnReport;
  status: AutoLearningStatus;
}

export const hostBridge = {
  getSnapshot: () => invokeDesktop<HostSnapshot>('get_snapshot'),
  pickLocalFolder: () =>
    invokeDesktop<{ name: string; tree: DesktopEntry[] } | null>('pick_local_folder'),
  readLocalFile: (relativePath: string) => invokeDesktop<string>('read_local_file', { relativePath }),
  scanProjectDiagnostics: (useLocalFolder = false) =>
    invokeDesktop<ProjectScanReport>('scan_project_diagnostics', { useLocalFolder }),
  getReadiness: () => invokeDesktop<RuntimeReadiness>('runtime_readiness'),
  releaseReadinessSummary: () => invokeDesktop<ReleaseReadinessSummary>('release_readiness_summary'),
  lifecycle: (action: 'ON' | 'PAUSE' | 'RESUME' | 'SHUTDOWN') =>
    invokeDesktop<SettingsReply>('set_engine_power', { action }),
  setMaxRam: (cap: number) =>
    invokeDesktop<SettingsReply>('set_engine_ram_cap', { cap: Math.max(256, Math.min(32768, Math.round(cap))) }),
  getBatchReview: () => invokeDesktop<BatchReviewSummary | null>('get_batch_review'),
  resolveBatchReview: (revision: number, apply: boolean, dirtyPaths: string[]) =>
    invokeDesktop<BatchReviewStatus>('resolve_batch_review', { revision, apply, dirtyPaths }),

  getSelfLearningStatus: (prompt = 'self learning status') =>
    invokeDesktop<SelfLearningStatusReply>('self_learning_status', { prompt }),
  recordTypoCorrection: (typo: string, canonical: string, confirmed = true) =>
    invokeDesktop<SelfLearningSummary>('record_typo_correction', { typo, canonical, confirmed }),
  recordRejectedIntent: (promptPattern: string, wrongIntent: string, preferredIntent: string) =>
    invokeDesktop<SelfLearningSummary>('record_rejected_intent', {
      promptPattern,
      wrongIntent,
      preferredIntent,
    }),
  recordDiffDecision: (decision: DiffFeedbackDecision, scope: string) =>
    invokeDesktop<SelfLearningSummary>('record_diff_decision', { decision, scope }),
  recordBaselineRegression: (metricName: string, detailNote: string) =>
    invokeDesktop<SelfLearningSummary>('record_baseline_regression', { metricName, detailNote }),

  getSelfImprovementEnabled: () =>
    invokeDesktop<boolean>('get_self_improvement_enabled'),
  setSelfImprovementEnabled: (enabled: boolean) =>
    invokeDesktop<SelfImprovementsState>('set_self_improvement_enabled', { enabled }),
  getSelfImprovementsState: () =>
    invokeDesktop<SelfImprovementsState>('get_self_improvements_state'),
  runSelfImprovementCheck: () =>
    invokeDesktop<SelfImprovementsState>('run_self_improvement_check'),
  recordSelfCorrection: (promptPattern: string, wrongIntent: string, expectedIntent: string) =>
    invokeDesktop<SelfImprovementsState>('record_self_correction', {
      promptPattern,
      wrongIntent,
      expectedIntent,
    }),
  applySelfImprovementProposal: (proposalId: string) =>
    invokeDesktop<SelfImprovementsState>('apply_self_improvement_proposal', { proposalId }),
  dismissSelfImprovementProposal: (proposalId: string) =>
    invokeDesktop<SelfImprovementsState>('dismiss_self_improvement_proposal', { proposalId }),

  getLatestThinking: () =>
    invokeDesktop<ThinkingReport | null>('get_latest_thinking'),
  getAutoLearningStatus: () =>
    invokeDesktop<AutoLearningStatus>('get_auto_learning_status'),
  runSelfSearchUpgrade: (extraKeywords?: string[]) =>
    invokeDesktop<SelfSearchUpgradeReport>('run_self_search_upgrade', { extraKeywords }),
  getDatasetStats: () =>
    invokeDesktop<DatasetStats>('get_dataset_stats'),

  getTrainingInternetEnabled: () =>
    invokeDesktop<boolean>('get_training_internet_enabled'),
  setTrainingInternetEnabled: (enabled: boolean) =>
    invokeDesktop<boolean>('set_training_internet_enabled', { enabled }),
  listWebWorkflows: () => invokeDesktop<WebWorkflowEntry[]>('list_web_workflows'),
  learnWebWorkflow: (url: string, excerpt?: string) =>
    invokeDesktop<WebWorkflowActionReply>('learn_web_workflow', { url, excerpt }),
  reindexWebWorkflow: (url: string) =>
    invokeDesktop<WebWorkflowActionReply>('reindex_web_workflow', { url }),
  removeWebWorkflow: (url: string) =>
    invokeDesktop<WebWorkflowActionReply>('remove_web_workflow', { url }),
  researchWebTopic: (query: string, notes?: string) =>
    invokeDesktop<WebWorkflowActionReply>('research_web_topic', { query, notes }),
  learnRepoSnippets: (url: string, snippets: RepoFileSnippet[]) =>
    invokeDesktop<WebWorkflowActionReply>('learn_repo_snippets', { url, snippets }),

  addRestrictedPath: (path: string) => workspace<SettingsReply>('add_restricted', { path }),
  removeRestrictedPath: (path: string) => workspace<SettingsReply>('remove_restricted', { path }),
  probePath: (path: string) => workspace<{ allowed: boolean }>('probe', { path }),
  getFileTree: () => workspace<{ ok: boolean; tree: FileTreeNode[] }>('tree'),
  readFile: (path: string) => workspace<{ ok: boolean; content?: string; editable?: boolean; error?: string }>('read', { path }),
  saveFile: (path: string, content: string, expected: string) =>
    workspace<SettingsReply & { diffs?: FileDiff[] }>('save', { path, content, expected }),
  getDiffs: () => workspace<{ ok: boolean; diffs: FileDiff[]; dirty_count: number }>('diffs'),
  rollbackFile: (path: string) => workspace<SettingsReply & { diffs?: FileDiff[] }>('rollback', { path }),
  exportWorkspace: () => workspace<{ ok: boolean; manifest: ExportManifest }>('export'),
  createWorkspace: (id: string, name: string, platform: string, lang: string) =>
    workspace<SettingsReply>('create', { id, name, platform, lang }),
  switchWorkspace: (id: string) => workspace<SettingsReply>('switch', { id }),
  promoteWorkspaceCache: (id: string, lang: string, confirmed: boolean) =>
    workspace<SettingsReply>('promote', { id, lang, confirmed }),
  togglePlugin: (id: string, enabled: boolean) => workspace<SettingsReply>('toggle_plugin', { id, enabled }),

  sendChatTurn: async (prompt: string, activeFilePath: string | null, signal?: AbortSignal) => {
    if (signal?.aborted) throw new DOMException('Chat was cancelled.', 'AbortError');
    const requestId = requestSequence = (requestSequence + 1) >>> 0;
    const cancel = () => {
      void invokeDesktop<void>('cancel_chat_message', { requestId }).catch(() => undefined);
    };
    signal?.addEventListener('abort', cancel, { once: true });
    try {
      return await invokeDesktop<ChatTurnReply>('handle_chat_message', { requestId, prompt, activeFilePath });
    } finally {
      signal?.removeEventListener('abort', cancel);
    }
  },
};
