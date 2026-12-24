/** Desktop workbench contract over embedded Tauri IPC with web fallback. */
import { invokeWebHost } from './webHostStub';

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

export function invokeDesktop<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  const invoke = (window as Window & { __TAURI__?: { core?: { invoke: DesktopInvoke } } }).__TAURI__?.core?.invoke;
  return invoke ? invoke<T>(command, args) : invokeWebHost<T>(command, args);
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
}

export interface RepoWorkflowSummary {
  stackLanguages: string[];
  workspaceModules: string[];
  entrypoints: string[];
  dependencyEdges: string[];
  pipelineStages: string[];
  publicSymbols: string[];
  markers: string[];
  filesAnalyzed: number;
  fileSnapshots?: RepoFileSnapshot[];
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
  '.rs', '.kt', '.java', '.ts', '.tsx', '.js', '.py', '.c', '.cc', '.cpp', '.h', '.hpp', '.go', '.xml',
];

export const MAX_REPO_FILES = 32;
export const MAX_REPO_FILE_BYTES = 48 * 1024;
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
  if (fileName.endsWith('.md') && !norm.includes('/')) return 3;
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

const MAX_FILE_SNAPSHOTS = 8;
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

export function extractRepoWorkflowSummary(files: RepoFileSnippet[]): {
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

      if (
        line.includes('TODO') ||
        line.includes('FIXME') ||
        line.includes('unimplemented!(') ||
        line.includes('todo!(')
      ) {
        pushUniqueCapped(
          markers,
          `${path}:${i + 1}: ${line.length > 64 ? `${line.slice(0, 64)}…` : line}`,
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
    if (snapRank <= 2 || snapshotCandidates.length === 0) {
      snapshotCandidates.push({
        rank: snapRank,
        snapshot: {
          path,
          language: lang,
          imports: fileImports,
          keySymbols: fileSymbols,
          xmlIds: fileXmlIds,
          codeExcerpt: boundedLineExcerpt(bounded),
        },
      });
    }
  }

  snapshotCandidates.sort((a, b) => a.rank - b.rank || a.snapshot.path.length - b.snapshot.path.length);
  const fileSnapshots = snapshotCandidates.slice(0, MAX_FILE_SNAPSHOTS).map((c) => c.snapshot);

  if (hasIngest) pipelineStages.push('input/ingest');
  if (hasDecode) pipelineStages.push('decode/parse');
  if (hasTransform) pipelineStages.push('transform/render');
  if (hasOutput) pipelineStages.push('output/export/UI');

  const stackLanguages = Array.from(langCounts.entries())
    .sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]))
    .slice(0, 6)
    .map(([lang, count]) => `${lang} (${count})`);

  const headings: string[] = [];
  if (stackLanguages.length > 0) headings.push(`Stack: ${stackLanguages.join(', ')}`);
  if (pipelineStages.length > 0) headings.push(`Pipeline: ${pipelineStages.join(' -> ')}`);
  if (entrypoints.length > 0) headings.push(`Entrypoints: ${entrypoints.join(', ')}`);

  const workflowSteps: string[] = [];
  if (pipelineStages.length > 0) workflowSteps.push(`Pipeline: ${pipelineStages.join(' -> ')}`);
  if (workspaceModules.length > 0) workflowSteps.push(`Modules: ${workspaceModules.join(', ')}`);
  if (dependencyEdges.length > 0) workflowSteps.push(`Key links: ${dependencyEdges.slice(0, 3).join('; ')}`);
  if (publicSymbols.length > 0) workflowSteps.push(`Symbols: ${publicSymbols.slice(0, 3).join(', ')}`);
  if (markers.length > 0) workflowSteps.push(`Markers: ${markers.slice(0, 2).join('; ')}`);

  return {
    repoWorkflow: {
      stackLanguages,
      workspaceModules,
      entrypoints,
      dependencyEdges,
      pipelineStages,
      publicSymbols,
      markers,
      filesAnalyzed: limited.length,
      fileSnapshots,
    },
    headings,
    workflowSteps,
    apiTerms,
  };
}

export function buildTopicResearchUrl(query: string): string | null {
  const clean = query.trim().slice(0, 200);
  if (clean.length < 3) return null;
  return `https://api.duckduckgo.com/?q=${encodeURIComponent(clean)}&format=json&no_html=1&skip_disambig=1`;
}

export function buildGitHubRepoSearchUrl(query: string): string | null {
  const clean = query.trim().slice(0, 160);
  if (clean.length < 3) return null;
  return `https://api.github.com/search/repositories?q=${encodeURIComponent(clean)}&per_page=5&sort=stars`;
}

export function buildWikipediaSearchUrl(query: string): string | null {
  const clean = query.trim().slice(0, 160);
  if (clean.length < 3) return null;
  return `https://en.wikipedia.org/w/api.php?action=query&list=search&srsearch=${encodeURIComponent(clean)}&srlimit=4&format=json&origin=*`;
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
    repoWorkflow: stackLanguages.length > 0
      ? {
          stackLanguages,
          workspaceModules: headings.slice(0, 6),
          entrypoints: [],
          dependencyEdges: [],
          pipelineStages: [],
          publicSymbols: apiTerms.slice(0, 6),
          markers: [],
          filesAnalyzed: 0,
        }
      : null,
    topicQuery: query.trim().slice(0, 200),
    updatedAtEpochMs: Date.now(),
  };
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
  'project', 'repo', 'repository', 'code', 'workflow', 'summary', 'overview',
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

/** Detects explicit commands to scaffold/create files from a learned repo (respecting Question-First Guard). */
export function isRepoScaffoldCreatePrompt(prompt: string): boolean {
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
  if (isRepoScaffoldCreatePrompt(trimmed)) return false;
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
    if (rw.stackLanguages.length > 0) {
      lines.push(
        locale === 'hindi'
          ? `टेक स्टैक: ${rw.stackLanguages.join(', ')}`
          : `Detected stack: ${rw.stackLanguages.join(', ')}`,
      );
    }
    if (rw.workspaceModules.length > 0) {
      lines.push(
        locale === 'hindi'
          ? `मुख्य मॉड्यूल: ${rw.workspaceModules.slice(0, 6).join(', ')}`
          : `Key modules: ${rw.workspaceModules.slice(0, 6).join(', ')}`,
      );
    }
    if (rw.entrypoints.length > 0) {
      lines.push(
        locale === 'hindi'
          ? `एंट्रीपॉइंट्स: ${rw.entrypoints.slice(0, 5).join(', ')}`
          : `Entrypoints: ${rw.entrypoints.slice(0, 5).join(', ')}`,
      );
    }
    if (rw.pipelineStages.length > 0) {
      lines.push(
        locale === 'hindi'
          ? `पाइपलाइन फ़्लो: ${rw.pipelineStages.join(' -> ')}`
          : `Pipeline flow: ${rw.pipelineStages.join(' -> ')}`,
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
    invokeWebHost<SelfLearningStatusReply>('self_learning_status', { prompt }),
  recordTypoCorrection: (typo: string, canonical: string, confirmed = true) =>
    invokeWebHost<SelfLearningSummary>('record_typo_correction', { typo, canonical, confirmed }),
  recordRejectedIntent: (promptPattern: string, wrongIntent: string, preferredIntent: string) =>
    invokeWebHost<SelfLearningSummary>('record_rejected_intent', {
      promptPattern,
      wrongIntent,
      preferredIntent,
    }),
  recordDiffDecision: (decision: DiffFeedbackDecision, scope: string) =>
    invokeWebHost<SelfLearningSummary>('record_diff_decision', { decision, scope }),
  recordBaselineRegression: (metricName: string, detailNote: string) =>
    invokeWebHost<SelfLearningSummary>('record_baseline_regression', { metricName, detailNote }),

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
