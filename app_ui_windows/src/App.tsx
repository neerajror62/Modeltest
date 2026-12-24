import {
  ShieldCheck,
  FolderKanban,
  Puzzle,
  FileDiff as FileDiffIcon,
  Files,
  MessageSquare,
  X,
} from 'lucide-react';
import { hostBridge } from '../host/bridge';
import { useUiStore, type ActiveView } from './state/uiStore';
import { FolderTreePanel } from './components/FolderTreePanel';
import { CodeViewerPanel } from './components/CodeViewerPanel';
import { ChatPanel } from './components/ChatPanel';
import { PowerControls } from './components/PowerControls';
import { RamGovernorPanel } from './components/RamGovernorPanel';
import { RestrictedAreaPanel } from './components/RestrictedAreaPanel';
import { WorkspaceSwitcher } from './components/WorkspaceSwitcher';
import { PluginsPanel } from './components/PluginsPanel';
import { DiffReviewPanel } from './components/DiffReviewPanel';
import { TopPowerBar } from './components/TopPowerBar';
import { TerminalPanel } from './components/TerminalPanel';

const ACTIVITY_ITEMS: Array<{ id: ActiveView; label: string; icon: typeof Files }> = [
  { id: 'explorer', label: 'Explorer', icon: Files },
  { id: 'chat', label: 'Chat', icon: MessageSquare },
  { id: 'controls', label: 'Controls', icon: ShieldCheck },
  { id: 'workspaces', label: 'Workspaces', icon: FolderKanban },
  { id: 'plugins', label: 'Plugins', icon: Puzzle },
  { id: 'review', label: 'Diff Review', icon: FileDiffIcon },
];

export function App() {
  const {
    snapshot,
    setSnapshot,
    fileTree,
    diffs,
    setDiffs,
    activeView,
    setActiveView,
    tabs,
    setTabs,
    activeTabId,
    setActiveTabId,
    openFileTab,
    openDiffTab,
    updateTabDraft,
    discardTabDraft,
    closeTab,
    feedback,
    setFeedback,
    error,
    refresh,
  } = useUiStore();

  const activeTab = tabs.find((t) => t.id === activeTabId) ?? null;
  const activeFilePath = activeTab?.kind === 'file' ? activeTab.path : null;

  const handleSaveTab = async () => {
    if (!activeTab || activeTab.kind !== 'file' || activeTab.draft === undefined) return;
    const res = await hostBridge.saveFile(activeTab.path, activeTab.draft);
    if (!res.ok) {
      setFeedback(res.error ?? 'Save failed.');
      return;
    }
    if (res.snapshot) setSnapshot(res.snapshot);
    if (res.diffs) setDiffs(res.diffs);
    setTabs((prev) =>
      prev.map((t) => (t.id === activeTab.id ? { ...t, content: activeTab.draft } : t)),
    );
    setFeedback(res.message ?? 'Saved.');
  };

  const handleRollback = async (relativePath: string) => {
    const res = await hostBridge.rollbackFile(relativePath);
    if (!res.ok) {
      setFeedback(res.error ?? 'Rollback failed.');
      return;
    }
    setSnapshot(res.snapshot);
    if (res.diffs) setDiffs(res.diffs);
    const refreshed = await hostBridge.readFile(relativePath);
    if (refreshed.ok && refreshed.content !== undefined) {
      setTabs((prev) =>
        prev.map((t) =>
          t.kind === 'file' && t.path === relativePath
            ? { ...t, content: refreshed.content, draft: refreshed.content }
            : t,
        ),
      );
    }
    setTabs((prev) => prev.filter((t) => !(t.kind === 'diff' && t.path === relativePath)));
    setFeedback(res.message ?? 'Restored from backup snapshot.');
  };

  if (error) {
    return (
      <div className="flex h-screen items-center justify-center bg-[#18181b] p-6 text-center">
        <div className="max-w-md rounded-lg border border-red-900/60 bg-[#1f2024] p-5 space-y-2">
          <h1 className="text-base font-semibold text-red-200">Host Bridge Offline</h1>
          <p className="text-xs text-zinc-400">{error}</p>
        </div>
      </div>
    );
  }

  if (!snapshot) {
    return (
      <div className="flex h-screen items-center justify-center bg-[#18181b] text-sm text-zinc-400">
        Loading WinEngine Workbench...
      </div>
    );
  }

  const stateColor =
    snapshot.engine_state === 'RUNNING'
      ? 'text-emerald-400'
      : snapshot.engine_state === 'PAUSED'
        ? 'text-amber-400'
        : 'text-zinc-300';

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden bg-[#18181b] text-zinc-100">
      <header className="flex h-11 shrink-0 items-center justify-between gap-4 border-b border-zinc-800 bg-[#1f2024] px-4">
        <span
          className="font-semibold tracking-tight text-zinc-100 whitespace-nowrap shrink-0"
          style={{ fontFamily: 'var(--font-display)' }}
        >
          WinEngine Workbench
        </span>
        <nav aria-label="Primary sections" className="hidden lg:flex items-center gap-5 text-xs font-medium">
          {ACTIVITY_ITEMS.map((item) => {
            const active = activeView === item.id;
            return (
              <button
                key={item.id}
                type="button"
                onClick={() => setActiveView(item.id)}
                className={`transition-colors whitespace-nowrap shrink-0 ${
                  active
                    ? 'text-zinc-100 underline underline-offset-8 decoration-blue-500'
                    : 'text-zinc-400 hover:text-zinc-200'
                }`}
              >
                {item.label}
              </button>
            );
          })}
        </nav>
        <TopPowerBar
          engineState={snapshot.engine_state}
          onAction={async (action) => {
            const res = await hostBridge.lifecycle(action);
            setSnapshot(res.snapshot);
            setFeedback(res.message ?? `Action ${action} applied.`);
          }}
        />
      </header>

      <div className="flex min-h-0 flex-1 overflow-hidden">
        <nav
          aria-label="Workbench sidebar"
          className="flex w-12 shrink-0 flex-col items-center gap-1 border-r border-zinc-800 bg-[#1a1b1f] py-2"
        >
          {ACTIVITY_ITEMS.map((item) => {
            const Icon = item.icon;
            const active = activeView === item.id;
            return (
              <button
                key={item.id}
                type="button"
                aria-label={item.label}
                title={item.label}
                onClick={() => setActiveView(item.id)}
                className={`flex h-9 w-9 items-center justify-center rounded-md transition-colors ${
                  active
                    ? 'bg-zinc-800 text-zinc-100'
                    : 'text-zinc-400 hover:bg-zinc-800/50 hover:text-zinc-200'
                }`}
              >
                <Icon className="h-4 w-4" aria-hidden="true" />
              </button>
            );
          })}
        </nav>

        <FolderTreePanel
          workspaceId={snapshot.active_workspace_id}
          nodes={fileTree}
          activePath={activeFilePath}
          onSelectFile={(p) => void openFileTab(p)}
        />

        <main className="flex min-w-0 flex-1 flex-col overflow-hidden bg-[#18181b]">
          {feedback && (
            <div className="flex shrink-0 items-center justify-between gap-2 border-b border-zinc-800 bg-[#22242a] px-4 py-1.5 text-xs text-zinc-200">
              <span className="truncate">{feedback}</span>
              <button
                type="button"
                aria-label="Dismiss message"
                onClick={() => setFeedback(null)}
                className="text-zinc-400 hover:text-zinc-100 shrink-0"
              >
                <X className="h-3.5 w-3.5" aria-hidden="true" />
              </button>
            </div>
          )}

          <div className="flex min-h-0 flex-1 overflow-hidden">
            {activeView === 'explorer' && (
              <>
                <aside
                  aria-label="Docked chat panel"
                  className="flex w-[300px] lg:w-[340px] shrink-0 flex-col border-r border-zinc-800 bg-[#18181b] overflow-hidden"
                >
                  <ChatPanel
                    compact
                    activeFilePath={activeFilePath}
                    onSend={async (prompt, signal) => {
                      const res = await hostBridge.sendChatTurn(prompt, activeFilePath, signal);
                      return res.reply;
                    }}
                  />
                </aside>
                <div className="flex min-w-0 flex-1 flex-col overflow-hidden">
                  <CodeViewerPanel
                    tabs={tabs}
                    activeTabId={activeTabId}
                    diffs={diffs}
                    onSelectTab={setActiveTabId}
                    onCloseTab={closeTab}
                    onChangeDraft={updateTabDraft}
                    onSaveActive={() => void handleSaveTab()}
                    onDiscardActive={discardTabDraft}
                    onRollbackDiff={(rel) => void handleRollback(rel)}
                    onOpenSampleWorkspaceFile={() =>
                      void openFileTab('local_paths/workspaces/default_ws/project_graph.json')
                    }
                    onOpenControls={() => setActiveView('controls')}
                  />
                </div>
              </>
            )}

            {activeView === 'chat' && (
              <div className="flex min-w-0 flex-1 flex-col overflow-hidden">
                <ChatPanel
                  activeFilePath={activeFilePath}
                  onSend={async (prompt, signal) => {
                    const res = await hostBridge.sendChatTurn(prompt, activeFilePath, signal);
                    return res.reply;
                  }}
                />
              </div>
            )}

            {activeView !== 'explorer' && activeView !== 'chat' && (
            <div className="min-h-0 flex-1 overflow-y-auto p-5 lg:p-6">
              <div className="mx-auto max-w-5xl space-y-4">
                {activeView === 'controls' && (
                  <div className="space-y-4">
                    <div className="border-b border-zinc-800 pb-3">
                      <h1
                        className="text-xl font-semibold tracking-tight text-zinc-100"
                        style={{ fontFamily: 'var(--font-display)' }}
                      >
                        Controls &amp; Guard
                      </h1>
                      <p className="mt-1 text-sm text-zinc-400">
                        Manual engine power controls, RAM limit, and canonical restricted-path blocklist.
                      </p>
                    </div>

                    <div className="grid grid-cols-1 xl:grid-cols-2 gap-4">
                      <PowerControls
                        engineState={snapshot.engine_state}
                        onAction={async (action) => {
                          const res = await hostBridge.lifecycle(action);
                          setSnapshot(res.snapshot);
                          setFeedback(res.message ?? `Action ${action} applied.`);
                        }}
                      />
                      <RamGovernorPanel
                        snapshot={snapshot}
                        onUpdateCap={async (mb) => {
                          const res = await hostBridge.setMaxRam(mb);
                          setSnapshot(res.snapshot);
                          setFeedback(`Max RAM limit set to ${res.snapshot.max_ram_mb} MB.`);
                        }}
                      />
                    </div>

                    <RestrictedAreaPanel
                      paths={snapshot.restricted_paths}
                      onAdd={async (entry) => {
                        const res = await hostBridge.addRestrictedPath(entry);
                        setSnapshot(res.snapshot);
                        setFeedback(res.ok ? 'Added restricted path rule.' : res.error ?? 'Could not add path.');
                      }}
                      onRemove={async (entry) => {
                        const res = await hostBridge.removeRestrictedPath(entry);
                        setSnapshot(res.snapshot);
                        setFeedback('Removed restricted path rule.');
                      }}
                      onProbe={async (entry) => {
                        const res = await hostBridge.probePath(entry);
                        return res.allowed
                          ? 'ALLOWED · Inside workspace boundary'
                          : `BLOCKED · ${res.reason}`;
                      }}
                    />
                  </div>
                )}

                {activeView === 'workspaces' && (
                  <WorkspaceSwitcher
                    snapshot={snapshot}
                    onCreate={async (id, name, platform, lang) => {
                      const res = await hostBridge.createWorkspace(id, name, platform, lang);
                      setSnapshot(res.snapshot);
                      setFeedback(res.ok ? `Created workspace '${id}'.` : res.error ?? 'Could not create workspace.');
                      await refresh();
                    }}
                    onSwitch={async (id) => {
                      const res = await hostBridge.switchWorkspace(id);
                      setSnapshot(res.snapshot);
                      setFeedback(res.ok ? `Switched workspace to '${id}'.` : res.error ?? 'Switch blocked.');
                    }}
                    onPromote={async (id, lang) => {
                      const res = await hostBridge.promoteWorkspaceCache(id, lang, true);
                      setSnapshot(res.snapshot);
                      setFeedback(res.message ?? res.error ?? 'Promotion request processed.');
                    }}
                  />
                )}

                {activeView === 'plugins' && (
                  <PluginsPanel
                    plugins={snapshot.plugins}
                    onToggle={async (id, enabled) => {
                      const res = await hostBridge.togglePlugin(id, enabled);
                      setSnapshot(res.snapshot);
                      setFeedback(
                        res.ok
                          ? `Plugin '${id}' ${enabled ? 'enabled' : 'disabled'}.`
                          : res.error ?? 'Plugin toggle denied.',
                      );
                    }}
                  />
                )}

                {activeView === 'review' && (
                  <DiffReviewPanel
                    diffs={diffs}
                    onRollback={handleRollback}
                    onOpenDiffTab={openDiffTab}
                    onExport={async () => {
                      const res = await hostBridge.exportWorkspace();
                      if (res.ok) {
                        setFeedback(
                          `Export package ready (${res.manifest.included_files.length} files, ${res.manifest.excluded_count} excluded).`,
                        );
                        return res.manifest;
                      }
                      return null;
                    }}
                  />
                )}
              </div>
            </div>
            )}
          </div>

          <TerminalPanel
            workspaceId={snapshot.active_workspace_id}
            onRun={async (sessionId, cmd, signal) => {
              const res = await hostBridge.runTerminalCommand(
                sessionId,
                cmd,
                `local_paths/workspaces/${snapshot.active_workspace_id}`,
                signal,
              );
              return res;
            }}
            onStop={async (sessionId) => {
              await hostBridge.stopTerminalCommand(sessionId);
            }}
          />
        </main>
      </div>

      {/* Minimal Status Bar: state badge + active workspace + dirty count only */}
      <footer
        aria-label="Status bar"
        className="flex h-6 shrink-0 items-center justify-between border-t border-zinc-800 bg-[#1f2024] px-3 text-[11px] font-mono tabular-nums text-zinc-400"
      >
        <div className="flex items-center gap-3">
          <span className={stateColor}>{snapshot.engine_state}</span>
          <span aria-hidden="true">·</span>
          <span>{snapshot.active_workspace_id}</span>
        </div>
        <div>{snapshot.dirty_count} dirty</div>
      </footer>
    </div>
  );
}
