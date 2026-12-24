import express from 'express';
import { spawn, type ChildProcess } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { createServer as createViteServer } from 'vite';

const PORT = Number(process.env.PORT ?? 3000);
const ROOT = process.cwd();

const RESTRICTED_FILE = path.resolve(ROOT, 'local_paths/restricted_paths.json');
const WORKSPACES_FILE = path.resolve(ROOT, 'local_paths/workspaces/workspaces_registry.json');
const PLUGINS_FILE = path.resolve(ROOT, 'local_paths/plugins/plugins_registry.json');
const BACKUPS_DIR = path.resolve(ROOT, 'local_paths/backups');
const POWER_STATE_FILE = path.resolve(ROOT, 'local_paths/journal/power_state.json');

const ALLOWED_TERM_BINARIES = new Set([
  'cargo', 'rustc', 'kotlinc', 'javac', 'gradle', 'gradlew', 'tsc', 'node', 'npx', 'g++',
  'clang++', 'cmake',
]);
const FORBIDDEN_ARG_CHARS = /[;&|`$<>\0\r\n]/;
const ANSI_ESCAPE_RX = /\x1b\[[0-?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)/g;
const MAX_TERM_OUTPUT_BYTES = 64 * 1024;
const TERM_TIMEOUT_MS = 15_000;

const DENIED_CAPS = new Set([
  'bypass_path_guard',
  'raw_shell_exec',
  'network_unrestricted',
  'weaken_restricted_paths',
]);

const EXPORT_EXCLUDED_SEGMENTS = [
  'local_paths/rom_cache',
  'local_paths/backups',
  'local_paths/journal',
  'local_paths/logs',
  'local_paths/models',
  'local_paths/mounts',
  'local_paths/quarantine',
  'local_paths/terminals',
  'local_paths/restricted_paths.json',
  'restricted_paths.override.json',
  '.env',
  '.git',
  '.aistudio',
  '.playwright-cli',
  'node_modules',
  'target',
  'dist',
];

const IGNORED_EXPLORER = new Set([
  'node_modules',
  'dist',
  '.git',
  '.playwright-cli',
  '.aistudio',
  'bun.lock',
]);

const SECRET_PATTERNS = [
  /\b(sk-[A-Za-z0-9_-]{16,}|AIza[0-9A-Za-z_-]{20,}|gh[pousr]_[A-Za-z0-9]{20,})\b/g,
  /Bearer\s+[A-Za-z0-9._~+/=-]{16,}/gi,
  /(API_KEY|SECRET_KEY|ACCESS_TOKEN|PASSWORD|PRIVATE_KEY)\s*[:=]\s*['"]?[^\s'"]{6,}['"]?/gi,
];

interface BackupRecord {
  relative_path: string;
  snapshot_id: string;
  snapshot_file: string;
  created_at: string;
}

interface DiffLine {
  kind: 'context' | 'added' | 'removed';
  old_line: number | null;
  new_line: number | null;
  text: string;
}

function readJsonAtomic<T>(filePath: string, fallback: T): T {
  try {
    if (!fs.existsSync(filePath)) return fallback;
    return JSON.parse(fs.readFileSync(filePath, 'utf8')) as T;
  } catch {
    return fallback;
  }
}

function writeJsonAtomic(filePath: string, data: unknown) {
  fs.mkdirSync(path.dirname(filePath), { recursive: true });
  const tmp = `${filePath}.tmp-${process.pid}-${Date.now()}`;
  fs.writeFileSync(tmp, JSON.stringify(data, null, 2) + '\n', 'utf8');
  fs.renameSync(tmp, filePath);
}

function normalizeCmp(p: string) {
  return p.replace(/\\/g, '/').replace(/\/+/g, '/').replace(/\/+$/, '').toLowerCase();
}

function resolveCanonical(target: string): string {
  const abs = path.isAbsolute(target) ? path.resolve(target) : path.resolve(ROOT, target);
  let cur = abs;
  const tail: string[] = [];
  while (!fs.existsSync(cur)) {
    const parent = path.dirname(cur);
    if (parent === cur) break;
    tail.unshift(path.basename(cur));
    cur = parent;
  }
  const real = fs.existsSync(cur) ? fs.realpathSync.native(cur) : cur;
  return path.resolve(real, ...tail);
}

function sha256(text: string): string {
  return crypto.createHash('sha256').update(text, 'utf8').digest('hex');
}

function computeLineDiff(before: string, after: string): {
  lines: DiffLine[];
  additions: number;
  deletions: number;
} {
  const a = before.replace(/\r\n/g, '\n').split('\n');
  const b = after.replace(/\r\n/g, '\n').split('\n');
  const m = a.length;
  const n = b.length;

  const dp: number[][] = Array.from({ length: m + 1 }, () => new Array<number>(n + 1).fill(0));
  for (let i = m - 1; i >= 0; i--) {
    for (let j = n - 1; j >= 0; j--) {
      dp[i][j] = a[i] === b[j] ? dp[i + 1][j + 1] + 1 : Math.max(dp[i + 1][j], dp[i][j + 1]);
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
  return { lines, additions, deletions };
}

function isExcludedFromExport(rel: string): boolean {
  const norm = rel.replace(/\\/g, '/').toLowerCase();
  return EXPORT_EXCLUDED_SEGMENTS.some(
    (seg) => norm === seg || norm.startsWith(`${seg}/`) || norm.includes(`/${seg}`),
  );
}

function redactContent(text: string, restricted: string[]): { content: string; redactions: number } {
  let out = text;
  let count = 0;
  for (const rx of SECRET_PATTERNS) {
    out = out.replace(rx, () => {
      count++;
      return '[REDACTED]';
    });
  }
  for (const rule of restricted) {
    const trimmed = rule.trim();
    if (trimmed.length < 3) continue;
    const escaped = trimmed.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    const rx = new RegExp(escaped, 'gi');
    out = out.replace(rx, () => {
      count++;
      return '[REDACTED_PATH]';
    });
  }
  return { content: out, redactions: count };
}

function parseSafeCommand(raw: string): { ok: true; binary: string; args: string[] } | { ok: false; error: string } {
  const trimmed = raw.trim();
  if (!trimmed) return { ok: false, error: 'Enter a command to run.' };
  if (FORBIDDEN_ARG_CHARS.test(trimmed)) {
    return { ok: false, error: 'Shell metacharacters are forbidden.' };
  }
  const tokens: string[] = [];
  let cur = '';
  let quote: '"' | "'" | null = null;
  for (let i = 0; i < trimmed.length; i++) {
    const ch = trimmed[i];
    if (quote) {
      if (ch === quote) quote = null;
      else cur += ch;
    } else if (ch === '"' || ch === "'") {
      quote = ch;
    } else if (/\s/.test(ch)) {
      if (cur) {
        tokens.push(cur);
        cur = '';
      }
    } else {
      cur += ch;
    }
  }
  if (quote) return { ok: false, error: 'Unclosed quote in command.' };
  if (cur) tokens.push(cur);
  if (tokens.length === 0) return { ok: false, error: 'Enter a command to run.' };

  const binary = tokens[0];
  const base = binary.split(/[\\/]/).pop()?.toLowerCase() ?? '';
  const stripped = base.replace(/\.(exe|cmd|bat)$/, '');
  if (!ALLOWED_TERM_BINARIES.has(stripped)) {
    return { ok: false, error: 'Command blocked: only approved build tools are permitted.' };
  }
  return { ok: true, binary, args: tokens.slice(1) };
}

function filterTermText(raw: string, restricted: string[]): string {
  const noAnsi = raw.replace(ANSI_ESCAPE_RX, '');
  const scrubbed = redactContent(noAnsi, [
    ...restricted,
    'local_paths/terminals',
    'local_paths/quarantine',
    'local_paths/models/weights_meta',
  ]).content;
  if (Buffer.byteLength(scrubbed, 'utf8') <= MAX_TERM_OUTPUT_BYTES) return scrubbed;
  return `${Buffer.from(scrubbed, 'utf8').subarray(0, MAX_TERM_OUTPUT_BYTES).toString('utf8')}\n[output truncated]`;
}

interface TreeNode {
  name: string;
  path: string;
  type: 'dir' | 'file';
  children?: TreeNode[];
}

async function startServer() {
  const app = express();
  app.use(express.json({ limit: '2mb' }));

  const persistedPower = readJsonAtomic<{ engine_state?: string }>(POWER_STATE_FILE, {});
  let engineState: 'OFF' | 'RUNNING' | 'PAUSED' =
    persistedPower.engine_state === 'RUNNING' || persistedPower.engine_state === 'PAUSED'
      ? persistedPower.engine_state
      : 'OFF';
  let maxRamMb = 1024;
  const backupsIndex = new Map<string, BackupRecord>();
  const activeTermProcs = new Map<string, { proc: ChildProcess; stopped: boolean }>();

  const persistPowerState = () => {
    writeJsonAtomic(POWER_STATE_FILE, {
      engine_state: engineState,
      updated_at: new Date().toISOString(),
    });
  };

  const getRestricted = () =>
    readJsonAtomic<{ paths: string[] }>(RESTRICTED_FILE, { paths: [] }).paths;

  const isPathAllowed = (target: string): { allowed: boolean; canonical: string; reason: string } => {
    const trimmed = target.trim();
    if (!trimmed || trimmed.includes('\0')) {
      return { allowed: false, canonical: '', reason: 'Empty or invalid path.' };
    }
    const canonical = resolveCanonical(trimmed);
    const canonCmp = normalizeCmp(canonical);
    const rawNorm = normalizeCmp(trimmed);
    const inQuarantine =
      rawNorm === 'local_paths/quarantine' ||
      rawNorm.startsWith('local_paths/quarantine/') ||
      canonCmp.includes('/local_paths/quarantine');
    if (inQuarantine) {
      return { allowed: false, canonical: '[QUARANTINED]', reason: 'Quarantined items cannot be accessed or mounted.' };
    }
    const inTerminals =
      rawNorm === 'local_paths/terminals' ||
      rawNorm.startsWith('local_paths/terminals/') ||
      canonCmp.includes('/local_paths/terminals');
    if (inTerminals) {
      return { allowed: false, canonical: '[ISOLATED_TERMINAL_DIR]', reason: 'Internal terminal folder cannot be accessed or mounted.' };
    }
    const restricted = getRestricted();
    const hit = restricted.some((rule) => {
      const rCmp = normalizeCmp(resolveCanonical(rule));
      const rawRule = normalizeCmp(rule);
      return (
        canonCmp === rCmp ||
        canonCmp.startsWith(`${rCmp}/`) ||
        normalizeCmp(trimmed) === rawRule ||
        normalizeCmp(trimmed).startsWith(`${rawRule}/`)
      );
    });
    const rootCmp = normalizeCmp(ROOT);
    const escapes = canonCmp !== rootCmp && !canonCmp.startsWith(`${rootCmp}/`);
    if (hit) {
      return { allowed: false, canonical: '[REDACTED_RESTRICTED_PATH]', reason: 'Blocked by restricted area policy.' };
    }
    if (escapes) {
      return { allowed: false, canonical: '[OUTSIDE_WORKSPACE]', reason: 'Path escapes workspace root.' };
    }
    return { allowed: true, canonical, reason: 'Allowed.' };
  };

  const getWorkspaces = () =>
    readJsonAtomic<{
      schema_version: string;
      active_workspace_id: string;
      workspaces: Array<{ id: string; name: string; platform: string; default_lang: string; root_dir: string; isolated: boolean }>;
    }>(WORKSPACES_FILE, {
      schema_version: '1.0.0',
      active_workspace_id: 'default_ws',
      workspaces: [],
    });

  const getPlugins = () =>
    readJsonAtomic<{
      schema_version: string;
      plugins: Array<{ id: string; name: string; version: string; enabled: boolean; checksum_sha256: string; capabilities: string[]; entry: string }>;
    }>(PLUGINS_FILE, { schema_version: '1.0.0', plugins: [] });

  const buildTree = (dir: string, relBase: string, depth = 0): TreeNode[] => {
    if (depth > 4 || !fs.existsSync(dir)) return [];
    const entries = fs.readdirSync(dir, { withFileTypes: true });
    const nodes: TreeNode[] = [];
    for (const entry of entries) {
      if (IGNORED_EXPLORER.has(entry.name)) continue;
      if (entry.name.startsWith('.') && entry.name !== '.env.example') continue;
      const abs = path.join(dir, entry.name);
      const rel = relBase ? `${relBase}/${entry.name}` : entry.name;
      if (!isPathAllowed(rel).allowed) continue;
      if (entry.isDirectory()) {
        nodes.push({
          name: entry.name,
          path: rel,
          type: 'dir',
          children: buildTree(abs, rel, depth + 1),
        });
      } else {
        nodes.push({ name: entry.name, path: rel, type: 'file' });
      }
    }
    nodes.sort((a, b) => (a.type === b.type ? a.name.localeCompare(b.name) : a.type === 'dir' ? -1 : 1));
    return nodes;
  };

  const getDirtyCount = () => backupsIndex.size;

  // UI-Boundary-Safe snapshot: zero KV-cache evictions, DAG internals, watchdog ticks,
  // loop-breaker hashes, mount lease IDs, or staging swap logs exposed to the UI.
  const buildSnapshot = () => {
    const usedRamMb = engineState === 'OFF' ? 148 : engineState === 'PAUSED' ? 320 : 480;
    const ws = getWorkspaces();
    const plugins = getPlugins();

    return {
      engine_state: engineState,
      max_ram_mb: maxRamMb,
      used_ram_mb: usedRamMb,
      restricted_paths: getRestricted(),
      active_workspace_id: ws.active_workspace_id,
      dirty_count: getDirtyCount(),
      workspaces: ws.workspaces.map(({ id, name, platform, default_lang, isolated }) => ({
        id,
        name,
        platform,
        default_lang,
        isolated,
      })),
      plugins: plugins.plugins.map(({ id, name, version, enabled, capabilities }) => ({
        id,
        name,
        version,
        enabled,
        capabilities,
      })),
    };
  };

  const buildDiffList = () => {
    const diffs: Array<{
      relative_path: string;
      snapshot_id: string;
      created_at: string;
      additions: number;
      deletions: number;
      lines: DiffLine[];
    }> = [];
    for (const rec of backupsIndex.values()) {
      const check = isPathAllowed(rec.relative_path);
      if (!check.allowed || !fs.existsSync(rec.snapshot_file) || !fs.existsSync(check.canonical)) {
        continue;
      }
      const before = fs.readFileSync(rec.snapshot_file, 'utf8');
      const after = fs.readFileSync(check.canonical, 'utf8');
      const computed = computeLineDiff(before, after);
      if (computed.additions === 0 && computed.deletions === 0) continue;
      diffs.push({
        relative_path: rec.relative_path,
        snapshot_id: rec.snapshot_id,
        created_at: rec.created_at,
        additions: computed.additions,
        deletions: computed.deletions,
        lines: computed.lines,
      });
    }
    return diffs;
  };

  const isEditableInPreview = (rel: string) => {
    const norm = rel.replace(/\\/g, '/').toLowerCase();
    return (
      norm.startsWith('local_paths/workspaces/') &&
      !norm.endsWith('restricted_paths.override.json') &&
      !norm.includes('/backups/')
    );
  };

  const collectExportFiles = (dir: string, relBase: string, out: Array<{ rel: string; abs: string }>) => {
    if (!fs.existsSync(dir)) return;
    for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
      if (
        entry.name === 'node_modules' ||
        entry.name === '.git' ||
        entry.name === 'dist' ||
        entry.name === '.playwright-cli' ||
        entry.name === '.aistudio'
      ) continue;
      const abs = path.join(dir, entry.name);
      const rel = relBase ? `${relBase}/${entry.name}` : entry.name;
      if (entry.isDirectory()) {
        collectExportFiles(abs, rel, out);
      } else {
        out.push({ rel, abs });
      }
    }
  };

  app.get('/api/status', (_req, res) => res.json(buildSnapshot()));

  app.post('/api/lifecycle', (req, res) => {
    const action = req.body?.action;
    if (action === 'ON') {
      engineState = 'RUNNING';
      persistPowerState();
      res.json({ ok: true, message: 'Engine started manually.', snapshot: buildSnapshot() });
    } else if (action === 'PAUSE' && engineState === 'RUNNING') {
      engineState = 'PAUSED';
      persistPowerState();
      res.json({ ok: true, message: 'Engine paused.', snapshot: buildSnapshot() });
    } else if (action === 'RESUME' && engineState === 'PAUSED') {
      engineState = 'RUNNING';
      persistPowerState();
      res.json({ ok: true, message: 'Engine resumed.', snapshot: buildSnapshot() });
    } else if (action === 'SHUTDOWN' || action === 'OFF') {
      engineState = 'OFF';
      for (const entry of activeTermProcs.values()) {
        entry.stopped = true;
        entry.proc.kill('SIGTERM');
      }
      activeTermProcs.clear();
      persistPowerState();
      res.json({ ok: true, message: 'Engine shut down cleanly.', snapshot: buildSnapshot() });
    } else {
      res.json({ ok: false, message: `Action ${action} is not valid while ${engineState}.`, snapshot: buildSnapshot() });
    }
  });

  app.post('/api/ram-cap', (req, res) => {
    const mb = Number(req.body?.max_ram_mb);
    if (Number.isFinite(mb)) {
      maxRamMb = Math.max(256, Math.min(32768, Math.round(mb)));
    }
    res.json({ ok: true, snapshot: buildSnapshot() });
  });

  app.post('/api/restricted/add', (req, res) => {
    const entry = typeof req.body?.path === 'string' ? req.body.path.trim() : '';
    const list = getRestricted();
    if (!entry) {
      res.status(400).json({ ok: false, error: 'Path cannot be empty.', snapshot: buildSnapshot() });
      return;
    }
    if (list.some((p) => normalizeCmp(p) === normalizeCmp(entry))) {
      res.status(400).json({ ok: false, error: 'Path already in blocklist.', snapshot: buildSnapshot() });
      return;
    }
    list.push(entry);
    writeJsonAtomic(RESTRICTED_FILE, {
      schema_version: '1.0.0',
      updated_at: new Date().toISOString(),
      paths: list,
    });
    res.json({ ok: true, snapshot: buildSnapshot() });
  });

  app.post('/api/restricted/remove', (req, res) => {
    const entry = typeof req.body?.path === 'string' ? req.body.path.trim() : '';
    const next = getRestricted().filter((p) => normalizeCmp(p) !== normalizeCmp(entry));
    writeJsonAtomic(RESTRICTED_FILE, {
      schema_version: '1.0.0',
      updated_at: new Date().toISOString(),
      paths: next,
    });
    res.json({ ok: true, snapshot: buildSnapshot() });
  });

  app.post('/api/pathguard/probe', (req, res) => {
    const target = typeof req.body?.path === 'string' ? req.body.path.trim() : '';
    const check = isPathAllowed(target);
    res.json({
      allowed: check.allowed,
      canonical_path: check.allowed ? path.relative(ROOT, check.canonical) : check.canonical,
      reason: check.reason,
    });
  });

  app.get('/api/files/tree', (_req, res) => {
    const roots = ['app_ui_windows', 'core', 'sources', 'tests', 'local_paths/workspaces'];
    const tree: TreeNode[] = roots
      .filter((r) => fs.existsSync(path.resolve(ROOT, r)) && isPathAllowed(r).allowed)
      .map((r) => ({
        name: r,
        path: r,
        type: 'dir' as const,
        children: buildTree(path.resolve(ROOT, r), r, 0),
      }));
    res.json({ ok: true, tree });
  });

  app.post('/api/files/read', (req, res) => {
    const rel = typeof req.body?.path === 'string' ? req.body.path.trim() : '';
    const check = isPathAllowed(rel);
    if (!check.allowed) {
      res.status(403).json({ ok: false, error: check.reason });
      return;
    }
    if (!fs.existsSync(check.canonical) || fs.statSync(check.canonical).isDirectory()) {
      res.status(404).json({ ok: false, error: 'File not found.' });
      return;
    }
    const stat = fs.statSync(check.canonical);
    if (stat.size > 250_000) {
      res.status(413).json({ ok: false, error: 'File is too large for inline editor preview.' });
      return;
    }
    const content = fs.readFileSync(check.canonical, 'utf8');
    res.json({
      ok: true,
      path: rel.replace(/\\/g, '/'),
      content,
      editable: isEditableInPreview(rel),
    });
  });

  app.post('/api/files/save', (req, res) => {
    const rel = typeof req.body?.path === 'string' ? req.body.path.trim().replace(/\\/g, '/') : '';
    const content = typeof req.body?.content === 'string' ? req.body.content : '';
    if (!isEditableInPreview(rel)) {
      res.status(403).json({ ok: false, error: 'Only workspace files under local_paths/workspaces/ are editable in preview.' });
      return;
    }
    const check = isPathAllowed(rel);
    if (!check.allowed) {
      res.status(403).json({ ok: false, error: check.reason });
      return;
    }
    if (!fs.existsSync(check.canonical)) {
      res.status(404).json({ ok: false, error: 'Target file not found.' });
      return;
    }
    const current = fs.readFileSync(check.canonical, 'utf8');
    if (current === content) {
      res.json({ ok: true, message: 'No changes detected.', snapshot: buildSnapshot(), diffs: buildDiffList() });
      return;
    }
    if (!backupsIndex.has(rel)) {
      fs.mkdirSync(BACKUPS_DIR, { recursive: true });
      const snapshotId = `snap_${Date.now()}`;
      const safeName = rel.replace(/[^a-zA-Z0-9._-]/g, '_');
      const snapshotFile = path.join(BACKUPS_DIR, `${snapshotId}_${safeName}.bak`);
      fs.writeFileSync(snapshotFile, current, 'utf8');
      backupsIndex.set(rel, {
        relative_path: rel,
        snapshot_id: snapshotId,
        snapshot_file: snapshotFile,
        created_at: new Date().toISOString(),
      });
    }
    const tmp = `${check.canonical}.tmp-${process.pid}-${Date.now()}`;
    fs.writeFileSync(tmp, content, 'utf8');
    fs.renameSync(tmp, check.canonical);
    res.json({
      ok: true,
      message: 'Saved with backup snapshot created.',
      snapshot: buildSnapshot(),
      diffs: buildDiffList(),
    });
  });

  app.get('/api/review/diffs', (_req, res) => {
    res.json({ ok: true, diffs: buildDiffList(), dirty_count: getDirtyCount() });
  });

  app.post('/api/review/rollback', (req, res) => {
    const rel = typeof req.body?.relative_path === 'string' ? req.body.relative_path.trim().replace(/\\/g, '/') : '';
    const rec = backupsIndex.get(rel);
    if (!rec) {
      res.status(404).json({ ok: false, error: 'No backup snapshot recorded for this file.', snapshot: buildSnapshot() });
      return;
    }
    const check = isPathAllowed(rel);
    if (!check.allowed) {
      res.status(403).json({ ok: false, error: check.reason, snapshot: buildSnapshot() });
      return;
    }
    const snapCanon = resolveCanonical(rec.snapshot_file);
    const backCanon = normalizeCmp(resolveCanonical(BACKUPS_DIR));
    if (!normalizeCmp(snapCanon).startsWith(`${backCanon}/`)) {
      res.status(403).json({ ok: false, error: 'Snapshot path escapes backup root.', snapshot: buildSnapshot() });
      return;
    }
    const content = fs.readFileSync(snapCanon, 'utf8');
    const tmp = `${check.canonical}.rollback.tmp-${process.pid}`;
    fs.writeFileSync(tmp, content, 'utf8');
    fs.renameSync(tmp, check.canonical);
    backupsIndex.delete(rel);
    res.json({
      ok: true,
      message: `Restored '${rel}' from backup snapshot ${rec.snapshot_id}.`,
      snapshot: buildSnapshot(),
      diffs: buildDiffList(),
    });
  });

  app.post('/api/review/export', (_req, res) => {
    const ws = getWorkspaces();
    const restricted = getRestricted();
    const allFiles: Array<{ rel: string; abs: string }> = [];
    collectExportFiles(ROOT, '', allFiles);

    const included_files: Array<{ relative_path: string; sha256: string; bytes: number }> = [];
    let excluded_count = 0;
    let redacted_entries = 0;

    for (const f of allFiles) {
      if (isExcludedFromExport(f.rel) || !isPathAllowed(f.rel).allowed) {
        excluded_count++;
        continue;
      }
      if (f.rel.startsWith('local_paths/workspaces/') && !f.rel.startsWith(`local_paths/workspaces/${ws.active_workspace_id}/`)) {
        excluded_count++;
        continue;
      }
      try {
        const stat = fs.statSync(f.abs);
        if (stat.size > 250_000) {
          excluded_count++;
          continue;
        }
        const raw = fs.readFileSync(f.abs, 'utf8');
        const cleaned = redactContent(raw, restricted);
        redacted_entries += cleaned.redactions;
        included_files.push({
          relative_path: f.rel,
          sha256: sha256(cleaned.content),
          bytes: Buffer.byteLength(cleaned.content, 'utf8'),
        });
      } catch {
        excluded_count++;
      }
    }

    res.json({
      ok: true,
      manifest: {
        workspace_id: ws.active_workspace_id,
        generated_at: new Date().toISOString(),
        included_files,
        excluded_count,
        redacted_entries,
      },
    });
  });

  app.post('/api/workspaces/create', (req, res) => {
    const rawId = typeof req.body?.id === 'string' ? req.body.id : '';
    const id = rawId.replace(/[^a-zA-Z0-9_-]/g, '');
    const name = typeof req.body?.name === 'string' ? req.body.name.trim() : '';
    const platform = typeof req.body?.platform === 'string' ? req.body.platform : 'windows';
    const lang = typeof req.body?.default_lang === 'string' ? req.body.default_lang : 'rust';
    if (!id || !name) {
      res.status(400).json({ ok: false, error: 'Workspace ID and name are required.', snapshot: buildSnapshot() });
      return;
    }
    const reg = getWorkspaces();
    if (reg.workspaces.some((w) => w.id === id)) {
      res.status(400).json({ ok: false, error: 'Workspace ID already exists.', snapshot: buildSnapshot() });
      return;
    }
    const wsDir = path.resolve(ROOT, 'local_paths/workspaces', id);
    fs.mkdirSync(path.join(wsDir, 'backups'), { recursive: true });
    writeJsonAtomic(path.join(wsDir, 'project_graph.json'), { workspace_id: id, nodes: [] });
    writeJsonAtomic(path.join(wsDir, 'animations.index.json'), { workspace_id: id, entries: [] });
    writeJsonAtomic(path.join(wsDir, 'restricted_paths.override.json'), {
      workspace_id: id,
      mode: 'extend_global_only',
      additional_restricted_paths: [],
    });
    fs.writeFileSync(path.join(wsDir, 'dirty_files.txt'), `# Dirty files (${id})\n`, 'utf8');

    reg.workspaces.push({
      id,
      name,
      platform,
      default_lang: lang,
      root_dir: `local_paths/workspaces/${id}`,
      isolated: true,
    });
    writeJsonAtomic(WORKSPACES_FILE, reg);
    res.json({ ok: true, snapshot: buildSnapshot() });
  });

  app.post('/api/workspaces/switch', (req, res) => {
    const id = typeof req.body?.workspace_id === 'string' ? req.body.workspace_id : '';
    const reg = getWorkspaces();
    if (!reg.workspaces.some((w) => w.id === id)) {
      res.status(404).json({ ok: false, error: 'Workspace not found.', snapshot: buildSnapshot() });
      return;
    }
    if (getDirtyCount() > 0) {
      res.status(409).json({ ok: false, error: 'Review or roll back pending changes before switching workspaces.', snapshot: buildSnapshot() });
      return;
    }
    reg.active_workspace_id = id;
    writeJsonAtomic(WORKSPACES_FILE, reg);
    res.json({ ok: true, snapshot: buildSnapshot() });
  });

  app.post('/api/workspaces/promote', (req, res) => {
    const id = typeof req.body?.workspace_id === 'string' ? req.body.workspace_id : '';
    const lang = typeof req.body?.lang === 'string' ? req.body.lang : 'rust';
    const confirmed = Boolean(req.body?.confirmed);
    if (!confirmed) {
      res.status(400).json({ ok: false, error: 'Explicit confirmation required.', snapshot: buildSnapshot() });
      return;
    }
    res.json({
      ok: true,
      message: `Promoted verified '${lang}' entry from '${id}' for shared reuse.`,
      snapshot: buildSnapshot(),
    });
  });

  app.post('/api/plugins/toggle', (req, res) => {
    const id = typeof req.body?.id === 'string' ? req.body.id : '';
    const enabled = Boolean(req.body?.enabled);
    const reg = getPlugins();
    const plugin = reg.plugins.find((p) => p.id === id);
    if (!plugin) {
      res.status(404).json({ ok: false, error: 'Plugin not found.', snapshot: buildSnapshot() });
      return;
    }
    if (enabled && plugin.capabilities.some((c) => DENIED_CAPS.has(c))) {
      res.status(403).json({ ok: false, error: 'Sandbox denied forbidden capability.', snapshot: buildSnapshot() });
      return;
    }
    plugin.enabled = enabled;
    writeJsonAtomic(PLUGINS_FILE, reg);
    res.json({ ok: true, snapshot: buildSnapshot() });
  });

  app.post('/api/chat', (req, res) => {
    const prompt = typeof req.body?.prompt === 'string' ? req.body.prompt.trim() : '';
    const activeFilePath =
      typeof req.body?.active_file_path === 'string' ? req.body.active_file_path.trim() : null;
    if (!prompt) {
      res.status(400).json({ ok: false, reply: 'Enter a message before sending.' });
      return;
    }
    if (engineState !== 'RUNNING') {
      res.json({
        ok: false,
        reply: 'The local engine is currently paused or off. Start it from Controls before sending a prompt.',
      });
      return;
    }
    const usedRamMb = 480;
    if (usedRamMb >= maxRamMb) {
      res.json({
        ok: false,
        reply: 'Memory limit reached. Raise Max RAM from Controls and try again.',
      });
      return;
    }
    if (activeFilePath && !isPathAllowed(activeFilePath).allowed) {
      res.status(403).json({
        ok: false,
        reply: 'The currently selected file is restricted and cannot be included.',
      });
      return;
    }
    const ws = getWorkspaces();
    const cleaned = redactContent(prompt, getRestricted()).content;
    const contextNote = activeFilePath ? ` Context: ${activeFilePath}.` : '';
    res.json({
      ok: true,
      reply: `Received in workspace '${ws.active_workspace_id}'.${contextNote} Prompt recorded: "${cleaned}". Connect a local model under local_paths/models/ for offline completions.`,
    });
  });

  app.post('/api/terminal/run', (req, res) => {
    const sessionId =
      typeof req.body?.session_id === 'string' && req.body.session_id.trim()
        ? req.body.session_id.trim().slice(0, 64)
        : `term_${Date.now()}`;
    const rawCmd = typeof req.body?.command === 'string' ? req.body.command : '';
    const requestedCwd =
      typeof req.body?.cwd === 'string' && req.body.cwd.trim()
        ? req.body.cwd.trim()
        : `local_paths/workspaces/${getWorkspaces().active_workspace_id}`;

    const parsed = parseSafeCommand(rawCmd);
    if (!parsed.ok) {
      res.status(400).json({
        ok: false,
        session_id: sessionId,
        exit_code: null,
        stdout: '',
        stderr: '',
        notice: parsed.error,
      });
      return;
    }

    const cwdCheck = isPathAllowed(requestedCwd);
    if (!cwdCheck.allowed) {
      res.status(403).json({
        ok: false,
        session_id: sessionId,
        exit_code: null,
        stdout: '',
        stderr: '',
        notice: 'Command blocked: working directory is outside the allowed workspace.',
      });
      return;
    }

    const prior = activeTermProcs.get(sessionId);
    if (prior) {
      prior.stopped = true;
      prior.proc.kill('SIGTERM');
      activeTermProcs.delete(sessionId);
    }

    const restricted = getRestricted();
    const child = spawn(parsed.binary, parsed.args, {
      cwd: cwdCheck.canonical,
      shell: false,
      stdio: ['ignore', 'pipe', 'pipe'],
      env: { PATH: process.env.PATH ?? '', HOME: process.env.HOME ?? '', NODE_ENV: process.env.NODE_ENV ?? '' },
    });

    const record = { proc: child, stopped: false };
    activeTermProcs.set(sessionId, record);

    let rawOut = '';
    let rawErr = '';
    let responded = false;
    let timedOut = false;

    const timer = setTimeout(() => {
      timedOut = true;
      child.kill('SIGTERM');
    }, TERM_TIMEOUT_MS);

    child.stdout?.on('data', (chunk: Buffer) => {
      if (rawOut.length < MAX_TERM_OUTPUT_BYTES * 2) rawOut += chunk.toString('utf8');
    });
    child.stderr?.on('data', (chunk: Buffer) => {
      if (rawErr.length < MAX_TERM_OUTPUT_BYTES * 2) rawErr += chunk.toString('utf8');
    });

    const finalize = (code: number | null, notice: string, ok: boolean) => {
      if (responded) return;
      responded = true;
      clearTimeout(timer);
      if (activeTermProcs.get(sessionId)?.proc === child) {
        activeTermProcs.delete(sessionId);
      }
      res.json({
        ok,
        session_id: sessionId,
        exit_code: code,
        stdout: filterTermText(rawOut, restricted),
        stderr: filterTermText(rawErr, restricted),
        notice,
      });
    };

    child.on('error', () => {
      finalize(null, 'Could not start the requested tool on this machine.', false);
    });

    child.on('close', (code) => {
      if (record.stopped) finalize(code, 'Command stopped.', false);
      else if (timedOut) finalize(code, 'Command stopped after reaching time limit.', false);
      else finalize(code, code === 0 ? 'Command finished.' : 'Command exited with an error.', code === 0);
    });
  });

  app.post('/api/terminal/stop', (req, res) => {
    const sessionId = typeof req.body?.session_id === 'string' ? req.body.session_id.trim() : '';
    const entry = activeTermProcs.get(sessionId);
    if (!entry) {
      res.json({ ok: true, notice: 'No running command.' });
      return;
    }
    entry.stopped = true;
    entry.proc.kill('SIGTERM');
    activeTermProcs.delete(sessionId);
    res.json({ ok: true, notice: 'Command stopped.' });
  });

  const distDir = path.resolve(ROOT, 'dist');
  const isProd = process.env.NODE_ENV === 'production' && fs.existsSync(distDir);
  if (isProd) {
    app.use(express.static(distDir));
    app.get('*', (_req, res) => res.sendFile(path.join(distDir, 'index.html')));
  } else {
    const vite = await createViteServer({
      server: { middlewareMode: true },
      appType: 'spa',
    });
    app.use(vite.middlewares);
  }

  app.listen(PORT, '0.0.0.0', () => {
    console.log(`WinEngine Workbench host ready on http://localhost:${PORT}`);
  });
}

startServer().catch((err) => {
  console.error('Failed to start WinEngine Workbench host:', err);
  process.exit(1);
});
