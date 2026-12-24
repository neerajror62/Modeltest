import { useEffect, useMemo, useRef, useState } from 'react';
import { Settings, X } from 'lucide-react';
import { hostBridge, type BatchReviewSummary } from '../host/bridge';
import { useUiStore } from './state/uiStore';
import { folderTree, isLocalPathAllowed, localFolderBridge, type LocalFolder } from './state/localFolderBridge';
import { FolderTreePanel } from './components/FolderTreePanel';
import { CodeViewerPanel } from './components/CodeViewerPanel';
import { ChatPanel } from './components/ChatPanel';
import { TopPowerBar } from './components/TopPowerBar';
import { BatchReview } from './components/DiffReviewPanel';
import { SettingsDrawer } from './components/SettingsDrawer';

export function App() {
  const ui = useUiStore();
  const { snapshot, setSnapshot, tabs, setTabs, activeTabId, setActiveTabId, setFeedback } = ui;
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [folder, setFolder] = useState<LocalFolder | null>(null);
  const selection = useRef(0);
  const revision = useRef(0);
  const [batch, setBatch] = useState<BatchReviewSummary | null>(null);
  const [batchBusy, setBatchBusy] = useState(false);
  const batchInFlight = useRef(false);
  const saveInFlight = useRef(false);
  const workspace = snapshot?.active_workspace_id;
  useEffect(() => {
    let active = true;
    void hostBridge.getBatchReview().then((summary) => {
      if (active) setBatch(summary);
    }).catch(() => { if (active) setBatch(null); });
    return () => { active = false; };
  }, [workspace]);
  const localTree = useMemo(() => folder && snapshot ? folderTree(folder, snapshot.restricted_paths) : [],
    [folder, snapshot]);
  const clearTabs = () => {
    revision.current++;
    selection.current++;
    setTabs([]);
    setActiveTabId(null);
  };

  if (ui.error || !snapshot) {
    return (
      <div className="flex h-screen items-center justify-center bg-[#18181b] text-sm text-zinc-300">
        {ui.error ? 'Open the installed Windows workbench to continue.' : 'Loading WinEngine Workbench…'}
      </div>
    );
  }

  const tabsVisible = folder ? tabs.filter((tab) => isLocalPathAllowed(tab.path, snapshot.restricted_paths)) : tabs;
  const active = tabsVisible.find((tab) => tab.id === activeTabId);
  const activeFilePath = active?.kind === 'file' ? active.path : null;
  const showFolder = (next: LocalFolder) => {
    clearTabs();
    setFolder(next);
    setFeedback(null);
  };

  const openFile = async (path: string) => {
    const request = ++selection.current;
    try {
      if (!folder) {
        const id = `file:${path}`;
        const result = await hostBridge.readFile(path);
        if (request !== selection.current) return;
        if (!result.ok || result.content === undefined) {
          setFeedback('Could not open this file.');
          return;
        }
        const content = result.content;
        setTabs((current) => current.some((tab) => tab.id === id) ? current : [...current, {
          id, label: path.split('/').at(-1) ?? path, path, kind: 'file', content, draft: content,
          editable: Boolean(result.editable),
        }]);
        setActiveTabId(id);
        return;
      }
      const id = `local:${path}`;
      if (!isLocalPathAllowed(path, snapshot.restricted_paths)) {
        setFeedback('This file is restricted.');
        return;
      }
      if (!tabsVisible.some((tab) => tab.id === id)) {
        const content = await localFolderBridge.read(folder, path, snapshot.restricted_paths);
        if (request !== selection.current) return;
        setTabs((current) => current.some((tab) => tab.id === id) ? current : [...current, {
          id, label: path.split('/').at(-1) ?? path, path, kind: 'file', content, editable: false,
        }]);
      }
      setActiveTabId(id);
    } catch {
      if (request === selection.current) setFeedback('Could not open this file.');
    }
  };

  const save = async () => {
    if (batchInFlight.current || saveInFlight.current || folder || active?.kind !== 'file' || active.draft === undefined) return;
    const saved = active.draft;
    saveInFlight.current = true;
    const generation = revision.current;
    try {
      const response = await hostBridge.saveFile(active.path, saved, active.content ?? '');
      if (generation !== revision.current) return;
      if (!response.ok) {
        setFeedback('Could not save the file.');
        return;
      }
      if (response.snapshot) setSnapshot(response.snapshot);
      if (response.diffs) ui.setDiffs(response.diffs);
      setTabs((current) => current.map((tab) => tab.id === active.id ? { ...tab, content: saved } : tab));
      setFeedback('File saved.');
    } catch {
      setFeedback('Could not save the file.');
    } finally {
      saveInFlight.current = false;
    }
  };

  const visibleBatch = !folder && batch?.workspace === workspace ? batch : null;
  const resolveBatch = async (apply: boolean) => {
    if (!visibleBatch || batchInFlight.current || (apply && saveInFlight.current)) return;
    batchInFlight.current = true;
    setBatchBusy(true);
    const prefix = `local_paths/workspaces/${visibleBatch.workspace}/`;
    const changedPaths = new Set(visibleBatch.paths.map((path) => `${prefix}${path}`.toLowerCase()));
    const dirty = tabs.filter((tab) => tab.editable && tab.draft !== tab.content &&
      tab.path.startsWith(prefix)).map((tab) => tab.path.slice(prefix.length));
    try {
      const outcome = await hostBridge.resolveBatchReview(visibleBatch.revision, apply, dirty);
      if (outcome === 'applied' || outcome === 'recovery_required') {
        selection.current++;
        setTabs((current) => current.filter((tab) => !changedPaths.has(tab.path.toLowerCase()) ||
          (tab.editable && tab.draft !== tab.content)));
        await ui.refresh();
      }
      setFeedback({
        applied: 'Batch applied.',
        cancelled: 'Batch cancelled.',
        conflict: 'A target changed or has unsaved edits. Review it before trying again.',
        unavailable: 'Batch apply is unavailable at the current engine state or memory limit.',
        rolled_back: 'Batch stopped and the files were restored.',
        recovery_required: 'Some files could not be restored safely. Their backups were kept.',
      }[outcome]);
      const next = await hostBridge.getBatchReview();
      setBatch(next);
    } catch {
      setFeedback('Could not complete batch review.');
    } finally {
      batchInFlight.current = false;
      setBatchBusy(false);
    }
  };

  return (
    <div className="flex h-dvh flex-col overflow-hidden bg-[#18181b] text-zinc-100">
      <header className="flex h-12 shrink-0 items-center justify-between gap-2 border-b border-zinc-800 bg-[#1f2024] px-3">
        <span className="truncate text-sm font-semibold">WinEngine Workbench</span>
        <div className="flex shrink-0 items-center gap-2">
          <TopPowerBar engineState={snapshot.engine_state} onAction={async (action) => {
            try {
              const response = await hostBridge.lifecycle(action);
              setSnapshot(response.snapshot);
              if (!response.ok) setFeedback(response.message ?? 'That power action is unavailable.');
            } catch {
              setFeedback('Could not update engine power.');
            }
          }} />
          <button type="button" aria-label="Settings" aria-haspopup="dialog" aria-expanded={settingsOpen}
            title="Settings" onClick={() => setSettingsOpen(true)} className="rounded p-2 hover:bg-zinc-700">
            <Settings className="h-4 w-4" aria-hidden="true" />
          </button>
        </div>
      </header>

      {ui.feedback && (
        <div role="status" className="flex shrink-0 items-center justify-between border-b border-zinc-800 px-3 py-1 text-xs">
          <span>{ui.feedback}</span>
          <button type="button" aria-label="Dismiss message" onClick={() => setFeedback(null)}>
            <X className="h-4 w-4" aria-hidden="true" />
          </button>
        </div>
      )}

      <div className="flex min-h-0 flex-1 overflow-hidden">
        <FolderTreePanel workspaceId={folder ? 'Local folder' : snapshot.active_workspace_id}
          nodes={folder ? localTree : ui.fileTree} activePath={activeFilePath}
          onSelectFile={(path) => void openFile(path)} onOpenFolder={showFolder} onError={setFeedback} />
        <aside aria-label="Chat" className="flex w-[28%] min-w-32 max-w-96 flex-col border-r border-zinc-800">
          {visibleBatch && <BatchReview paths={visibleBatch.paths} busy={batchBusy}
            canApply={snapshot.engine_state === 'RUNNING'} onApply={() => void resolveBatch(true)}
            onCancel={() => void resolveBatch(false)} />}
          <ChatPanel key={snapshot.active_workspace_id} compact activeFilePath={activeFilePath}
            onSend={async (prompt, signal) => {
              const reply = await hostBridge.sendChatTurn(prompt, folder ? null : activeFilePath, signal);
              if (!signal.aborted) void hostBridge.getBatchReview().then(setBatch).catch(() => undefined);
              return reply.reply;
            }} />
        </aside>
        <main aria-label="Code Editor" className="flex min-w-0 flex-1 flex-col">
          <CodeViewerPanel tabs={tabsVisible} activeTabId={activeTabId} diffs={[]}
            onSelectTab={(id) => { selection.current++; setActiveTabId(id); }}
            onCloseTab={(id) => { selection.current++; ui.closeTab(id); }}
            onChangeDraft={(id, value) => { if (!batchInFlight.current) ui.updateTabDraft(id, value); }} onSaveActive={() => void save()}
            onDiscardActive={ui.discardTabDraft} onRollbackDiff={() => undefined} />
        </main>
      </div>
      <footer aria-label="Status bar" className="flex h-6 shrink-0 justify-between border-t border-zinc-800 bg-[#1f2024] px-3 text-[11px] text-zinc-400">
        <span>{snapshot.engine_state} · {folder ? 'Local folder (read only)' : snapshot.active_workspace_id}</span>
        <span>{!folder && `${snapshot.dirty_count} changed`}</span>
      </footer>
      <SettingsDrawer open={settingsOpen} onClose={() => setSettingsOpen(false)} snapshot={snapshot}
        onFeedback={setFeedback} onSwitch={() => { clearTabs(); setFolder(null); }}
        onUpdate={(updated, refreshFiles) => {
          setSnapshot(updated);
          if (refreshFiles) {
            clearTabs();
            void ui.refresh();
          }
        }} />
    </div>
  );
}
