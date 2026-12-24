import { Save, RotateCcw, X } from 'lucide-react';
import type { FileDiff } from '../../host/bridge';
import type { EditorTab } from '../state/uiStore';

interface CodeViewerPanelProps {
  tabs: EditorTab[];
  activeTabId: string | null;
  diffs: FileDiff[];
  onSelectTab: (tabId: string) => void;
  onCloseTab: (tabId: string) => void;
  onChangeDraft: (tabId: string, value: string) => void;
  onSaveActive: () => void;
  onDiscardActive: (tabId: string) => void;
  onRollbackDiff: (relativePath: string) => void;
  onOpenSampleWorkspaceFile: () => void;
  onOpenControls: () => void;
}

export function CodeViewerPanel({
  tabs,
  activeTabId,
  diffs,
  onSelectTab,
  onCloseTab,
  onChangeDraft,
  onSaveActive,
  onDiscardActive,
  onRollbackDiff,
  onOpenSampleWorkspaceFile,
  onOpenControls,
}: CodeViewerPanelProps) {
  const activeTab = tabs.find((t) => t.id === activeTabId) ?? null;

  const lineText =
    activeTab?.kind === 'file'
      ? (activeTab.editable ? (activeTab.draft ?? '') : (activeTab.content ?? ''))
      : '';
  const lineCount = Math.max(1, lineText.replace(/\r\n/g, '\n').split('\n').length);
  const isDirty = activeTab?.kind === 'file' && activeTab.draft !== activeTab.content;

  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-hidden bg-[#18181b]">
      <div
        role="tablist"
        aria-label="Open editor tabs"
        className="flex h-9 shrink-0 items-center overflow-x-auto border-b border-zinc-800 bg-[#1c1d21]"
      >
        {tabs.length === 0 ? (
          <span className="px-4 text-xs text-zinc-500">No open files</span>
        ) : (
          tabs.map((tab) => {
            const isActive = tab.id === activeTabId;
            const dirty = tab.kind === 'file' && tab.draft !== tab.content;
            return (
              <div
                key={tab.id}
                className={`flex h-full items-center border-r border-zinc-800 px-3 text-xs whitespace-nowrap shrink-0 transition-colors ${
                  isActive
                    ? 'bg-[#18181b] text-zinc-100'
                    : 'text-zinc-400 hover:bg-zinc-800/40 hover:text-zinc-200'
                }`}
              >
                <button
                  type="button"
                  role="tab"
                  aria-selected={isActive}
                  onClick={() => onSelectTab(tab.id)}
                  className="pr-2"
                >
                  {tab.label}
                  {dirty ? (
                    <span className="ml-1.5 text-amber-400" aria-label="unsaved changes">
                      •
                    </span>
                  ) : null}
                </button>
                <button
                  type="button"
                  aria-label={`Close ${tab.label}`}
                  onClick={() => onCloseTab(tab.id)}
                  className="text-zinc-500 hover:text-zinc-200"
                >
                  <X className="h-3 w-3" aria-hidden="true" />
                </button>
              </div>
            );
          })
        )}
      </div>

      <div className="min-h-0 flex-1 overflow-hidden flex flex-col">
        {!activeTab && (
          <div className="flex h-full items-center justify-center p-8 text-center">
            <div className="max-w-md space-y-2.5">
              <h1
                className="text-lg font-semibold text-zinc-100"
                style={{ fontFamily: 'var(--font-display)' }}
              >
                Select a file to view
              </h1>
              <p className="text-xs text-zinc-400 leading-relaxed">
                Pick a file from the Explorer on the left. Workspace files can be edited, saved with automatic snapshots, or discarded cleanly.
              </p>
              <div className="pt-2 flex items-center justify-center gap-2">
                <button
                  type="button"
                  onClick={onOpenSampleWorkspaceFile}
                  className="rounded-md bg-blue-600 px-3 py-1.5 text-xs font-medium text-white hover:bg-blue-500 whitespace-nowrap"
                >
                  Open Workspace File
                </button>
                <button
                  type="button"
                  onClick={onOpenControls}
                  className="rounded-md border border-zinc-700 bg-zinc-800 px-3 py-1.5 text-xs font-medium text-zinc-100 hover:bg-zinc-700 whitespace-nowrap"
                >
                  Open Controls
                </button>
              </div>
            </div>
          </div>
        )}

        {activeTab?.kind === 'file' && (
          <div className="flex h-full flex-col min-h-0">
            <div className="flex shrink-0 items-center justify-between gap-2 border-b border-zinc-800 bg-[#1c1d21] px-4 py-1.5 text-xs">
              <div className="flex min-w-0 items-center gap-2">
                <span className="truncate font-mono text-zinc-300">{activeTab.path}</span>
                {isDirty && (
                  <span className="shrink-0 text-[11px] text-amber-400">Unsaved</span>
                )}
              </div>
              <div className="flex items-center gap-2 shrink-0">
                {activeTab.editable ? (
                  <>
                    <button
                      type="button"
                      disabled={!isDirty}
                      onClick={() => onDiscardActive(activeTab.id)}
                      className="rounded border border-zinc-700 bg-zinc-800 px-2.5 py-1 text-[11px] font-medium text-zinc-200 hover:bg-zinc-700 disabled:opacity-40 whitespace-nowrap"
                    >
                      Discard
                    </button>
                    <button
                      type="button"
                      disabled={!isDirty}
                      onClick={onSaveActive}
                      className="flex items-center gap-1 rounded bg-blue-600 px-2.5 py-1 text-[11px] font-medium text-white hover:bg-blue-500 disabled:opacity-40 whitespace-nowrap"
                    >
                      <Save className="h-3 w-3" aria-hidden="true" />
                      Save
                    </button>
                  </>
                ) : (
                  <span className="text-[11px] text-zinc-500">Read-only</span>
                )}
              </div>
            </div>

            <div className="min-h-0 flex-1 overflow-auto">
              <div className="flex min-h-full min-w-max font-mono text-xs leading-6">
                <div
                  aria-hidden="true"
                  className="select-none border-r border-zinc-800/80 bg-[#1a1b1f] px-3 py-4 text-right text-zinc-500 tabular-nums shrink-0"
                >
                  {Array.from({ length: lineCount }, (_, idx) => (
                    <div key={idx}>{idx + 1}</div>
                  ))}
                </div>
                {activeTab.editable ? (
                  <textarea
                    aria-label={`Editor for ${activeTab.path}`}
                    value={activeTab.draft ?? ''}
                    onChange={(e) => onChangeDraft(activeTab.id, e.target.value)}
                    spellCheck={false}
                    className="min-h-full min-w-[42rem] flex-1 resize-none bg-[#18181b] p-4 font-mono text-xs leading-6 text-zinc-100 focus:outline-none"
                  />
                ) : (
                  <pre className="p-4 text-zinc-200 whitespace-pre">{activeTab.content}</pre>
                )}
              </div>
            </div>
          </div>
        )}

        {activeTab?.kind === 'diff' && (() => {
          const diff = diffs.find((d) => d.relative_path === activeTab.path);
          if (!diff) {
            return (
              <div className="p-6 text-xs text-zinc-400">
                No pending diff for <span className="font-mono">{activeTab.path}</span>.
              </div>
            );
          }
          return (
            <div className="flex h-full flex-col min-h-0">
              <div className="flex shrink-0 items-center justify-between gap-2 border-b border-zinc-800 bg-[#1c1d21] px-4 py-1.5 text-xs">
                <span className="truncate font-mono text-zinc-300">
                  {diff.relative_path} · +{diff.additions} / -{diff.deletions}
                </span>
                <button
                  type="button"
                  onClick={() => onRollbackDiff(diff.relative_path)}
                  className="flex items-center gap-1 rounded border border-red-800/70 bg-red-950/50 px-2.5 py-1 text-[11px] font-medium text-red-200 hover:bg-red-900/60 whitespace-nowrap"
                >
                  <RotateCcw className="h-3 w-3" aria-hidden="true" />
                  Rollback
                </button>
              </div>
              <div className="min-h-0 flex-1 overflow-auto font-mono text-xs leading-6">
                <div className="min-w-max">
                  {diff.lines.map((line, idx) => (
                    <div
                      key={`${idx}-${line.kind}`}
                      className={`flex gap-3 px-4 ${
                        line.kind === 'added'
                          ? 'bg-emerald-950/40 text-emerald-200'
                          : line.kind === 'removed'
                            ? 'bg-red-950/40 text-red-200'
                            : 'text-zinc-300'
                      }`}
                    >
                      <span className="w-8 shrink-0 text-right text-zinc-500 tabular-nums">
                        {line.old_line ?? ''}
                      </span>
                      <span className="w-8 shrink-0 text-right text-zinc-500 tabular-nums">
                        {line.new_line ?? ''}
                      </span>
                      <span className="w-3 shrink-0 text-zinc-500">
                        {line.kind === 'added' ? '+' : line.kind === 'removed' ? '-' : ' '}
                      </span>
                      <span className="whitespace-pre pr-4">{line.text}</span>
                    </div>
                  ))}
                </div>
              </div>
            </div>
          );
        })()}
      </div>
    </div>
  );
}
