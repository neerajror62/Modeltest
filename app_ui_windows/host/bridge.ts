/**
 * Frontend-to-host bridge adapter.
 * Uses Tauri IPC on Windows desktop and falls back to the local preview host in browser mode.
 * Only UI-boundary-safe fields cross this contract.
 */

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
  snapshot_id: string;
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
    sha256: string;
    bytes: number;
  }>;
  excluded_count: number;
  redacted_entries: number;
}

async function httpJson<T>(url: string, init?: RequestInit): Promise<T> {
  const res = await fetch(url, {
    headers: { 'Content-Type': 'application/json' },
    ...init,
  });
  return (await res.json()) as T;
}

export const hostBridge = {
  getSnapshot: () => httpJson<HostSnapshot>('/api/status'),

  lifecycle: (action: 'ON' | 'PAUSE' | 'RESUME' | 'SHUTDOWN') =>
    httpJson<{ ok: boolean; message?: string; snapshot: HostSnapshot }>('/api/lifecycle', {
      method: 'POST',
      body: JSON.stringify({ action }),
    }),

  setMaxRam: (max_ram_mb: number) =>
    httpJson<{ ok: boolean; snapshot: HostSnapshot }>('/api/ram-cap', {
      method: 'POST',
      body: JSON.stringify({ max_ram_mb }),
    }),

  addRestrictedPath: (path: string) =>
    httpJson<{ ok: boolean; error?: string; snapshot: HostSnapshot }>('/api/restricted/add', {
      method: 'POST',
      body: JSON.stringify({ path }),
    }),

  removeRestrictedPath: (path: string) =>
    httpJson<{ ok: boolean; snapshot: HostSnapshot }>('/api/restricted/remove', {
      method: 'POST',
      body: JSON.stringify({ path }),
    }),

  probePath: (path: string) =>
    httpJson<{ allowed: boolean; reason: string; canonical_path: string }>('/api/pathguard/probe', {
      method: 'POST',
      body: JSON.stringify({ path }),
    }),

  getFileTree: () => httpJson<{ ok: boolean; tree: FileTreeNode[] }>('/api/files/tree'),

  readFile: (path: string) =>
    httpJson<{ ok: boolean; path?: string; content?: string; editable?: boolean; error?: string }>(
      '/api/files/read',
      { method: 'POST', body: JSON.stringify({ path }) },
    ),

  saveFile: (path: string, content: string) =>
    httpJson<{
      ok: boolean;
      message?: string;
      error?: string;
      snapshot?: HostSnapshot;
      diffs?: FileDiff[];
    }>('/api/files/save', { method: 'POST', body: JSON.stringify({ path, content }) }),

  getDiffs: () => httpJson<{ ok: boolean; diffs: FileDiff[]; dirty_count: number }>('/api/review/diffs'),

  rollbackFile: (relative_path: string) =>
    httpJson<{
      ok: boolean;
      message?: string;
      error?: string;
      snapshot: HostSnapshot;
      diffs?: FileDiff[];
    }>('/api/review/rollback', { method: 'POST', body: JSON.stringify({ relative_path }) }),

  exportWorkspace: () =>
    httpJson<{ ok: boolean; manifest: ExportManifest }>('/api/review/export', { method: 'POST' }),

  createWorkspace: (id: string, name: string, platform: string, default_lang: string) =>
    httpJson<{ ok: boolean; error?: string; snapshot: HostSnapshot }>('/api/workspaces/create', {
      method: 'POST',
      body: JSON.stringify({ id, name, platform, default_lang }),
    }),

  switchWorkspace: (workspace_id: string) =>
    httpJson<{ ok: boolean; error?: string; snapshot: HostSnapshot }>('/api/workspaces/switch', {
      method: 'POST',
      body: JSON.stringify({ workspace_id }),
    }),

  promoteWorkspaceCache: (workspace_id: string, lang: string, confirmed: boolean) =>
    httpJson<{ ok: boolean; message?: string; error?: string; snapshot: HostSnapshot }>(
      '/api/workspaces/promote',
      { method: 'POST', body: JSON.stringify({ workspace_id, lang, confirmed }) },
    ),

  togglePlugin: (id: string, enabled: boolean) =>
    httpJson<{ ok: boolean; error?: string; snapshot: HostSnapshot }>('/api/plugins/toggle', {
      method: 'POST',
      body: JSON.stringify({ id, enabled }),
    }),

  sendChatTurn: (prompt: string, active_file_path: string | null, signal?: AbortSignal) =>
    httpJson<{ ok: boolean; reply: string }>('/api/chat', {
      method: 'POST',
      body: JSON.stringify({ prompt, active_file_path }),
      signal,
    }),

  runTerminalCommand: (session_id: string, command: string, cwd?: string, signal?: AbortSignal) =>
    httpJson<{
      ok: boolean;
      session_id: string;
      exit_code: number | null;
      stdout: string;
      stderr: string;
      notice: string;
    }>('/api/terminal/run', {
      method: 'POST',
      body: JSON.stringify({ session_id, command, cwd }),
      signal,
    }),

  stopTerminalCommand: (session_id: string) =>
    httpJson<{ ok: boolean; notice: string }>('/api/terminal/stop', {
      method: 'POST',
      body: JSON.stringify({ session_id }),
    }),
};
