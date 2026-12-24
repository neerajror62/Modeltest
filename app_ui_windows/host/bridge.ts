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
