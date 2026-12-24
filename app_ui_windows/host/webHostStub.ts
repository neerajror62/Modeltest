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
  DesktopEntry,
  DiffLine,
  ExportManifest,
  FileDiff,
  FileTreeNode,
  HostSnapshot,
  PluginSummary,
  ProjectScanReport,
  ReleaseReadinessSummary,
  RuntimeReadiness,
  WorkspaceSummary,
} from './bridge';
import {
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
  isQuotedOrWordLiteralSearch,
  scanInMemoryProjectFiles,
  type WorkbenchIntentKind,
} from '../src/state/projectCheckIntent';

const STORAGE_KEY = 'winengine_web_host_state_v1';
const MODEL_RAM_MB = 320;
const MAX_FILE_BYTES = 250_000;
const SUPPORTED_LANGS = new Set(['rust', 'kotlin', 'cpp', 'java', 'javascript', 'css', 'xml']);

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
      const parsed = JSON.parse(raw) as PersistedState;
      if (parsed && typeof parsed.active_workspace_id === 'string' && Array.isArray(parsed.workspaces)) {
        return parsed;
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
    ok = true;
  } else if (action === 'PAUSE') {
    if (engineState === 'RUNNING') {
      engineState = 'PAUSED';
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
  if (!cleaned || cleaned.includes('://')) return false;
  return (
    cleaned.includes('/') ||
    cleaned.includes('\\') ||
    cleaned.startsWith('..') ||
    /^\.env(\.|$)/i.test(cleaned) ||
    /\.(rs|ts|tsx|js|jsx|kt|java|cpp|c|h|hpp|json|toml|md|txt|css|xml)$/i.test(cleaned)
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
  const probes: Array<[string, string]> = [
    ['cargo.toml', 'Cargo.toml'],
    ['cargo.lock', 'Cargo.lock'],
    ['package.json', 'package.json'],
    ['tsconfig.json', 'tsconfig.json'],
    ['cmakelists.txt', 'CMakeLists.txt'],
    ['gradle.properties', 'gradle.properties'],
    ['build.gradle', 'build.gradle.kts'],
    ['.rs', 'module.rs'],
    ['.kt', 'Module.kt'],
    ['.java', 'Module.java'],
    ['.tsx', 'App.tsx'],
    ['.ts', 'module.ts'],
    ['.jsx', 'App.jsx'],
    ['.js', 'module.js'],
    ['.cpp', 'module.cpp'],
    ['.hpp', 'header.hpp'],
    ['.c', 'module.c'],
    ['.json', 'config.json'],
    ['.toml', 'config.toml'],
    ['.yaml', 'config.yaml'],
    ['.yml', 'config.yml'],
    ['.xml', 'layout.xml'],
    ['.css', 'styles.css'],
    ['.md', 'notes.md'],
    ['.txt', 'notes.txt'],
  ];
  for (const [needle, sample] of probes) {
    if (lower.includes(needle)) {
      return { sample, info: describeFileRole(sample) };
    }
  }
  return null;
}

function isCreateIntentPrompt(lower: string): boolean {
  if (
    /\b(create file|create a file|create new|create a |create an |new file|new txt|new text file|add file|add a file|add new file|add a new file|make file|make a file|make a new|make a txt|make txt|make new |scaffold |generate file)\b/i.test(
      lower,
    ) ||
    lower.startsWith('create ')
  ) {
    return true;
  }
  return (
    /\b(create|make|generate|scaffold|touch)\b/i.test(lower) &&
    /\b(file|txt|text|markdown|md|rust|json|toml|yaml|yml|xml|css|notes?)\b/i.test(lower)
  );
}

function inferDefaultFilename(lower: string): string {
  if (/\btxt\b/.test(lower) || lower.includes('text file') || lower.includes('.txt')) return 'notes.txt';
  if (/\bmarkdown\b/.test(lower) || lower.includes('.md')) return 'notes.md';
  if (/\brust\b/.test(lower) || lower.includes('.rs')) return 'module.rs';
  if (/\btypescript\b/.test(lower) || lower.includes('.ts')) return 'module.ts';
  if (lower.includes('.tsx')) return 'Component.tsx';
  if (/\bjavascript\b/.test(lower) || lower.includes('.js')) return 'module.js';
  if (/\bkotlin\b/.test(lower) || lower.includes('.kt')) return 'Module.kt';
  if (/\bjava\b/.test(lower) || lower.includes('.java')) return 'Module.java';
  if (/\bcpp\b/.test(lower) || lower.includes('c++') || lower.includes('.cpp')) return 'module.cpp';
  if (/\bjson\b/.test(lower) || lower.includes('.json')) return 'config.json';
  if (/\btoml\b/.test(lower) || lower.includes('.toml')) return 'config.toml';
  if (/\byaml\b/.test(lower) || lower.includes('.yaml') || lower.includes('.yml')) return 'config.yaml';
  if (/\bxml\b/.test(lower) || lower.includes('.xml')) return 'config.xml';
  if (/\bcss\b/.test(lower) || lower.includes('.css')) return 'styles.css';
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
    return {
      ok: true,
      reply: formatCompileDiagnosticsReply({ prompt: trimmed, report }),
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
    const report = buildImprovementAdvisorReport({ graph, index });
    const affected: string[] = [];
    for (const f of [...index.markers.map((m) => m.filePath), ...graph.entrypoints, ...visibleKeys]) {
      if (f && !affected.includes(f) && affected.length < 12) affected.push(f);
    }
    return {
      ok: true,
      reply: formatAdvisorReply({ prompt: trimmed, report, mode }),
      affectedFiles: affected,
      hasDiff: false,
    };
  };

  const runWorkspaceDeepExplain = () => {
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
    return {
      ok: true,
      reply: formatDeepExplainReply({ prompt: trimmed, graph, index }),
      affectedFiles: affected,
      hasDiff: false,
    };
  };

  const runClassifiedWorkbenchAction = (kind: WorkbenchIntentKind) => {
    if (kind === 'deep_explain') return runWorkspaceDeepExplain();
    if (kind === 'idea_brainstorm') return runWorkspaceAdvisor('brainstorm');
    if (kind === 'improve_project') return runWorkspaceAdvisor('improve');
    if (kind === 'learn_workflow') return runWorkspaceLearnWorkflow();
    if (kind === 'compile_diagnostics') return runWorkspaceCompileDiagnostics();
    return runWorkspaceProjectCheck();
  };

  const slashIntent = classifyWorkbenchPrompt(trimmed);
  if (trimmed.startsWith('/') && slashIntent) {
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

  if (isBasicConversationalPrompt(trimmed, pathCandidates.length > 0)) {
    const visibleKeys = workspaceKeys.filter((rel) => checkPathAllowed(`${prefix}${rel}`));
    const visibleMap: Record<string, string> = {};
    for (const rel of visibleKeys) {
      visibleMap[rel] = files[rel];
    }
    const activeRole = relActive ? describeFileRole(relActive) : null;
    const chatRes = buildBasicOrProjectChatReply({
      prompt: trimmed,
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

  const classifiedIntent = classifyWorkbenchPrompt(trimmed, { hasFileTarget: pathCandidates.length > 0 });
  if (classifiedIntent) {
    return runClassifiedWorkbenchAction(classifiedIntent);
  }

  if (trimmed === '/create' || trimmed.startsWith('/create ') || isCreateIntentPrompt(lower)) {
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
      const defaultName = inferDefaultFilename(lower);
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

  const mentionedRole = findMentionedFileRole(lower);
  const mentionedFileDetail = mentionedRole
    ? `${mentionedRole.sample} is a ${mentionedRole.info.roleLabel} file. ${mentionedRole.info.workflowHint}`
    : null;

  let activeFileDetail: string | null = null;
  if (
    activeName &&
    activeContent !== undefined &&
    activeRole &&
    /\b(explain|summary|summarize|overview|what is|describe|review|workflow|lines?)\b/i.test(lower)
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
    activeFileDetail = detail;
  }

  const fallbackIntent = classifyWorkbenchPrompt(trimmed, { hasFileTarget: pathCandidates.length > 0 });
  if (fallbackIntent) {
    return runClassifiedWorkbenchAction(fallbackIntent);
  }

  const chatReply = buildBasicOrProjectChatReply({
    prompt: trimmed,
    workspaceName: ws.name || ws.id,
    filePaths: visibleKeys,
    activeFilePath: relActive,
    activeFileRole: activeRole?.roleLabel ?? null,
    activeFileDetail,
    mentionedFileDetail,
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
    return scanInMemoryProjectFiles(filesMap);
  }

  const wsFiles = activeFiles();
  const prefix = `local_paths/workspaces/${wsId}/`;
  const filesMap: Record<string, string> = {};
  for (const [rel, content] of Object.entries(wsFiles)) {
    if (!isSensitiveScannerPath(rel, wsId) && checkPathAllowed(`${prefix}${rel}`)) {
      filesMap[rel] = content;
    }
  }
  return scanInMemoryProjectFiles(filesMap);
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

    default:
      throw new Error(`Unsupported command: ${command}`);
  }
}
