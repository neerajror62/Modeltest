import { useEffect, useMemo, useRef, useState } from 'react';
import { Settings, X } from 'lucide-react';
import {
  classifyAdvisorMode,
  hostBridge,
  type BatchReviewSummary,
  type ProjectDiagnostic,
  type ReleaseReadinessSummary,
  type SelfImprovementsState,
} from '../host/bridge';
import { useUiStore } from './state/uiStore';
import { folderTree, isLocalPathAllowed, localFolderBridge, type LocalFolder } from './state/localFolderBridge';
import { FolderTreePanel } from './components/FolderTreePanel';
import { CodeViewerPanel, type CodeFocusTarget } from './components/CodeViewerPanel';
import { ChatPanel } from './components/ChatPanel';
import { CompileActionButton } from './components/CompileActionButton';
import { TopPowerBar } from './components/TopPowerBar';
import { BatchReview, DiffReviewPanel } from './components/DiffReviewPanel';
import { SettingsDrawer } from './components/SettingsDrawer';
import { SplitPaneWorkbench } from './components/SplitPaneWorkbench';
import {
  answerTechAdviceQuestion,
  buildBasicOrProjectChatReply,
  buildImprovementAdvisorReport,
  buildRepoGraphFromFiles,
  buildSymbolIndexFromFiles,
  buildWorkflowSummary,
  classifyWorkbenchPrompt,
  collectVisibleTreeFilePaths,
  extractLiteralSearchQuery,
  formatAdvisorReply,
  formatCompileDiagnosticsReply,
  formatDeepExplainReply,
  formatProjectCheckSummary,
  isBasicConversationalPrompt,
  isQuestionOrHowtoPrompt,
  isQuotedOrWordLiteralSearch,
  isStrictCreatePrompt,
} from './state/projectCheckIntent';

export function App() {
  const ui = useUiStore();
  const { snapshot, setSnapshot, tabs, setTabs, activeTabId, setActiveTabId, setFeedback } = ui;
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [diffReviewOpen, setDiffReviewOpen] = useState(false);
  const [diffModalAnimState, setDiffModalAnimState] = useState<'open' | 'closing'>('open');
  const diffDialogRef = useRef<HTMLDialogElement>(null);
  const [folder, setFolder] = useState<LocalFolder | null>(null);
  const selection = useRef(0);
  const revision = useRef(0);
  const [batch, setBatch] = useState<BatchReviewSummary | null>(null);
  const [readiness, setReadiness] = useState<ReleaseReadinessSummary | null>(null);
  const [batchBusy, setBatchBusy] = useState(false);
  const [focusTarget, setFocusTarget] = useState<CodeFocusTarget | null>(null);
  const [selfImproveState, setSelfImproveState] = useState<SelfImprovementsState>(() => ({
    schema_version: 1,
    weights_frozen: true,
    self_improvement_enabled: false,
    last_audit_at_ms: null,
    run_status: 'paused',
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
  }));
  const batchInFlight = useRef(false);
  const saveInFlight = useRef(false);
  const workspace = snapshot?.active_workspace_id;
  const engineState = snapshot?.engine_state;
  const maxRamMb = snapshot?.max_ram_mb;
  useEffect(() => {
    let active = true;
    void hostBridge.getBatchReview().then((summary) => {
      if (active) setBatch(summary);
    }).catch(() => { if (active) setBatch(null); });
    return () => { active = false; };
  }, [workspace]);
  useEffect(() => {
    let active = true;
    void hostBridge.releaseReadinessSummary().then((summary) => {
      if (active) setReadiness(summary);
    }).catch(() => { if (active) setReadiness(null); });
    return () => { active = false; };
  }, [workspace, engineState, maxRamMb]);
  useEffect(() => {
    let active = true;
    void hostBridge.getSelfImprovementsState().then((state) => {
      if (active) setSelfImproveState(state);
    }).catch(() => undefined);
    const onChanged = (ev: Event) => {
      const detail = (ev as CustomEvent<{ enabled?: boolean; state?: SelfImprovementsState }>).detail;
      if (detail?.state) {
        setSelfImproveState(detail.state);
      } else if (typeof detail?.enabled === 'boolean') {
        setSelfImproveState((prev) => ({ ...prev, self_improvement_enabled: detail.enabled! }));
      }
    };
    const onStorage = (ev: StorageEvent) => {
      if (ev.key === 'winengine_self_improvement_enabled_v1') {
        setSelfImproveState((prev) => ({ ...prev, self_improvement_enabled: ev.newValue === 'true' }));
      }
    };
    window.addEventListener('winengine:self-improvement-changed', onChanged);
    window.addEventListener('storage', onStorage);
    return () => {
      active = false;
      window.removeEventListener('winengine:self-improvement-changed', onChanged);
      window.removeEventListener('storage', onStorage);
    };
  }, []);
  useEffect(() => {
    const dialog = diffDialogRef.current;
    if (!dialog) return;
    if (diffReviewOpen) {
      setDiffModalAnimState('open');
      if (!dialog.open) dialog.showModal();
      return;
    }
    if (!dialog.open) return;
    setDiffModalAnimState('closing');
    const timer = window.setTimeout(() => {
      if (diffDialogRef.current?.open) diffDialogRef.current.close();
    }, 180);
    return () => window.clearTimeout(timer);
  }, [diffReviewOpen]);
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
    <div className="flex h-dvh min-w-0 flex-col overflow-hidden bg-[#18181b] text-zinc-100">
      <header className="flex min-h-12 min-w-0 max-w-full shrink-0 flex-wrap items-center justify-between gap-2 border-b border-zinc-800 bg-[#1f2024] px-3 py-1.5">
        <span className="min-w-0 flex-1 truncate whitespace-nowrap text-sm font-semibold">WinEngine Workbench</span>
        <div className="flex min-w-0 max-w-full flex-wrap items-center gap-1.5 sm:gap-2">
          <CompileActionButton
            onScan={() => hostBridge.scanProjectDiagnostics(Boolean(folder))}
            onSelectDiagnostic={(diagnostic: ProjectDiagnostic) => {
              const targetPath = folder
                ? (diagnostic.filePath.startsWith(`${folder.name}/`)
                  ? diagnostic.filePath
                  : `${folder.name}/${diagnostic.filePath}`)
                : (diagnostic.filePath.startsWith(`local_paths/workspaces/${snapshot.active_workspace_id}/`)
                  ? diagnostic.filePath
                  : `local_paths/workspaces/${snapshot.active_workspace_id}/${diagnostic.filePath}`);
              setFocusTarget({
                path: targetPath,
                line: diagnostic.line,
                nonce: Date.now(),
              });
              void openFile(targetPath);
            }}
          />
          <TopPowerBar
            engineState={snapshot.engine_state}
            selfImprovementEnabled={selfImproveState.self_improvement_enabled}
            selfImprovementRunning={selfImproveState.run_status === 'running'}
            onToggleSelfImprovement={() => {
              const next = !selfImproveState.self_improvement_enabled;
              void hostBridge.setSelfImprovementEnabled(next).then((updated) => {
                setSelfImproveState(updated);
                setFeedback(
                  updated.self_improvement_enabled
                    ? 'Self-Improvement turned ON. Changes require your approval.'
                    : 'Self-Improvement turned OFF. Background passes stopped.',
                );
              }).catch(() => setFeedback('Could not update Self-Improvement setting.'));
            }}
            onAction={async (action) => {
              try {
                const response = await hostBridge.lifecycle(action);
                setSnapshot(response.snapshot);
                if (!response.ok) setFeedback(response.message ?? 'That power action is unavailable.');
              } catch {
                setFeedback('Could not update engine power.');
              }
            }}
          />
          <button type="button" aria-label="Settings" aria-haspopup="dialog" aria-expanded={settingsOpen}
            title="Settings" onClick={() => setSettingsOpen(true)} className="shrink-0 rounded p-2 hover:bg-zinc-700">
            <Settings className="h-4 w-4" aria-hidden="true" />
          </button>
        </div>
      </header>

      {ui.feedback && (
        <div role="status" className="flex min-w-0 shrink-0 items-center justify-between gap-2 border-b border-zinc-800 px-3 py-1 text-xs">
          <span className="min-w-0 truncate">{ui.feedback}</span>
          <button type="button" aria-label="Dismiss message" onClick={() => setFeedback(null)} className="shrink-0">
            <X className="h-4 w-4" aria-hidden="true" />
          </button>
        </div>
      )}

      <SplitPaneWorkbench
        left={
          <FolderTreePanel
            workspaceId={folder ? 'Local folder' : snapshot.active_workspace_id}
            nodes={folder ? localTree : ui.fileTree}
            activePath={activeFilePath}
            onSelectFile={(path) => void openFile(path)}
            onOpenFolder={showFolder}
            onError={setFeedback}
          />
        }
        middle={
          <CodeViewerPanel
            tabs={tabsVisible}
            activeTabId={activeTabId}
            diffs={ui.diffs}
            focusTarget={focusTarget}
            onSelectTab={(id) => { selection.current++; setActiveTabId(id); }}
            onCloseTab={(id) => { selection.current++; ui.closeTab(id); }}
            onChangeDraft={(id, value) => { if (!batchInFlight.current) ui.updateTabDraft(id, value); }}
            onSaveActive={() => void save()}
            onDiscardActive={ui.discardTabDraft}
            onRollbackDiff={(relativePath) => {
              void hostBridge.rollbackFile(relativePath).then((res) => {
                if (res.snapshot) setSnapshot(res.snapshot);
                if (res.diffs) ui.setDiffs(res.diffs);
                void ui.refresh();
                setFeedback('File restored.');
              }).catch(() => setFeedback('Could not roll back this file.'));
            }}
          />
        }
        right={
          <div className="flex h-full min-h-0 min-w-0 flex-col">
            {visibleBatch && (
              <BatchReview
                paths={visibleBatch.paths}
                busy={batchBusy}
                canApply={snapshot.engine_state === 'RUNNING'}
                onApply={() => void resolveBatch(true)}
                onCancel={() => void resolveBatch(false)}
              />
            )}
            <ChatPanel
              key={snapshot.active_workspace_id}
              compact
              activeFilePath={activeFilePath}
              pendingProposals={
                selfImproveState.self_improvement_enabled
                  ? selfImproveState.proposals.filter((p) => p.status === 'pending')
                  : []
              }
              onProposalAction={(proposalId, action) => {
                const req =
                  action === 'apply'
                    ? hostBridge.applySelfImprovementProposal(proposalId)
                    : hostBridge.dismissSelfImprovementProposal(proposalId);
                void req.then((updated) => {
                  setSelfImproveState(updated);
                  setFeedback(
                    action === 'apply'
                      ? 'Proposal approved and recorded safely.'
                      : 'Proposal dismissed.',
                  );
                }).catch(() => setFeedback(`Could not ${action} proposal.`));
              }}
              onSend={async (prompt, signal) => {
                if (folder && snapshot.engine_state === 'RUNNING') {
                  const prefix = `${folder.name}/`;
                  const visibleTreePaths = collectVisibleTreeFilePaths(localTree);
                  const visibleFiles = visibleTreePaths.map((p) =>
                    p.startsWith(prefix) ? p.slice(prefix.length) : p,
                  );
                  const lowerPrompt = prompt.toLowerCase();
                  const hasFileTarget = visibleFiles.some((rel) => {
                    const base = (rel.split('/').at(-1) ?? rel).toLowerCase();
                    return (
                      lowerPrompt.includes(rel.toLowerCase()) ||
                      (base.includes('.') && lowerPrompt.includes(base))
                    );
                  });
                  const activeRel = activeFilePath
                    ? (activeFilePath.startsWith(prefix) ? activeFilePath.slice(prefix.length) : activeFilePath)
                    : null;
                  const localIntent = classifyWorkbenchPrompt(prompt, { hasFileTarget });
                  const literalSearch = isQuotedOrWordLiteralSearch(prompt) && !localIntent;
                  const questionFirst = isQuestionOrHowtoPrompt(prompt);
                  const looksLikeWorkspaceFileAction =
                    !questionFirst &&
                    (/^\/(read|open|search|find|grep|create|edit|batch)\b/i.test(prompt.trim()) ||
                      hasFileTarget ||
                      isStrictCreatePrompt(prompt, hasFileTarget) ||
                      /\b(search|find|grep|read|open)\b/i.test(lowerPrompt));

                  if (literalSearch) {
                    const query = extractLiteralSearchQuery(prompt);
                    if (!query) {
                      return { ok: false, reply: 'Enter a search term.', affectedFiles: [], hasDiff: false };
                    }
                    const qLower = query.toLowerCase();
                    const hits: string[] = [];
                    const matchedFiles: string[] = [];
                    let bytesRead = 0;
                    for (const fullPath of visibleTreePaths.slice(0, 384)) {
                      if (signal.aborted) throw new DOMException('Chat was cancelled.', 'AbortError');
                      if (bytesRead >= 3 * 1024 * 1024) break;
                      if (!isLocalPathAllowed(fullPath, snapshot.restricted_paths)) continue;
                      if (!/\.(rs|ts|tsx|js|jsx|kt|kts|java|c|cc|cpp|h|hpp|py|go|toml|json|gradle|cmake|txt|md)$/i.test(fullPath)) continue;
                      try {
                        const text = await localFolderBridge.read(folder, fullPath, snapshot.restricted_paths);
                        const rel = fullPath.startsWith(prefix) ? fullPath.slice(prefix.length) : fullPath;
                        const slice = text.slice(0, 128 * 1024);
                        bytesRead += slice.length;
                        const lines = slice.replace(/\r\n/g, '\n').split('\n');
                        for (let i = 0; i < lines.length; i++) {
                          if (lines[i].toLowerCase().includes(qLower)) {
                            hits.push(`${rel}:${i + 1}: ${lines[i].trim().slice(0, 120)}`);
                            if (!matchedFiles.includes(rel) && matchedFiles.length < 10) matchedFiles.push(rel);
                            if (hits.length >= 15) break;
                          }
                        }
                        if (hits.length >= 15) break;
                      } catch {
                        // Skip unreadable or oversized file
                      }
                    }
                    return {
                      ok: true,
                      reply:
                        hits.length > 0
                          ? `Found ${hits.length} match${hits.length === 1 ? '' : 'es'} for "${query}":\n${hits.join('\n')}`
                          : `No matches found for "${query}".`,
                      affectedFiles: matchedFiles,
                      hasDiff: false,
                    };
                  }

                  if (
                    localIntent ||
                    questionFirst ||
                    isBasicConversationalPrompt(prompt, hasFileTarget) ||
                    !looksLikeWorkspaceFileAction
                  ) {
                    if (signal.aborted) {
                      throw new DOMException('Chat was cancelled.', 'AbortError');
                    }
                    if (localIntent === 'self_audit') {
                      const status = await hostBridge.getSelfLearningStatus(prompt);
                      if (signal.aborted) {
                        throw new DOMException('Chat was cancelled.', 'AbortError');
                      }
                      return {
                        ok: true,
                        reply: status.message,
                        affectedFiles: [],
                        hasDiff: false,
                      };
                    }
                    if (localIntent === 'tech_advice') {
                      return {
                        ok: true,
                        reply: answerTechAdviceQuestion({
                          prompt,
                          workspaceName: folder.name,
                          filePaths: visibleFiles,
                        }),
                        affectedFiles: [],
                        hasDiff: false,
                      };
                    }
                    if (localIntent === 'compile_diagnostics') {
                      const report = await hostBridge.scanProjectDiagnostics(true);
                      if (signal.aborted) {
                        throw new DOMException('Chat was cancelled.', 'AbortError');
                      }
                      const affected = Array.from(
                        new Set([...report.errors, ...report.unresolved].map((d) => d.filePath)),
                      ).slice(0, 15);
                      return {
                        ok: true,
                        reply: formatCompileDiagnosticsReply({ prompt, report }),
                        affectedFiles: affected,
                        hasDiff: false,
                      };
                    }

                    const isDeepAnalysis =
                      localIntent === 'improve_project' ||
                      localIntent === 'idea_brainstorm' ||
                      localIntent === 'deep_explain';
                    const shouldReadCode =
                      isDeepAnalysis ||
                      localIntent === 'learn_workflow' ||
                      localIntent === 'check_summary' ||
                      Boolean(activeRel) ||
                      /\b(inside|how does|how it works|xml|kotlin|rust|java|function|class|symbol|layout|activity|logic|explain|contents?)\b/i.test(
                        prompt,
                      );

                    const snippetTargetSet = new Set<string>();
                    const activeFullPath =
                      activeFilePath && visibleTreePaths.includes(activeFilePath)
                        ? activeFilePath
                        : activeRel
                          ? visibleTreePaths.find(
                              (p) => (p.startsWith(prefix) ? p.slice(prefix.length) : p) === activeRel,
                            ) ?? null
                          : null;
                    if (activeFullPath) snippetTargetSet.add(activeFullPath);

                    for (const fullPath of visibleTreePaths) {
                      const rel = fullPath.startsWith(prefix) ? fullPath.slice(prefix.length) : fullPath;
                      const base = (rel.split('/').at(-1) ?? rel).toLowerCase();
                      if (
                        [
                          'cargo.toml',
                          'package.json',
                          'tsconfig.json',
                          'cmakelists.txt',
                          'build.gradle',
                          'build.gradle.kts',
                          'settings.gradle',
                          'settings.gradle.kts',
                          'pyproject.toml',
                          'go.mod',
                          'androidmanifest.xml',
                          'readme.md',
                          'readme.txt',
                          'readme',
                          'readme.rst',
                        ].includes(base)
                      ) {
                        snippetTargetSet.add(fullPath);
                      } else if (
                        shouldReadCode &&
                        /\.(rs|ts|tsx|js|jsx|kt|kts|java|xml|gradle|c|cc|cpp|h|hpp|py|go|css|html)$/i.test(base)
                      ) {
                        snippetTargetSet.add(fullPath);
                      }
                    }
                    const snippetTargets = Array.from(snippetTargetSet).slice(
                      0,
                      isDeepAnalysis ? 384 : shouldReadCode ? 36 : 12,
                    );

                    const filesMap: Record<string, string> = {};
                    let totalBytesRead = 0;
                    const maxBytesTotal = 3 * 1024 * 1024;
                    const maxBytesPerFile = isDeepAnalysis ? 128 * 1024 : 24 * 1024;
                    for (const fullPath of snippetTargets) {
                      if (signal.aborted) {
                        throw new DOMException('Chat was cancelled.', 'AbortError');
                      }
                      if (totalBytesRead >= maxBytesTotal) break;
                      if (!isLocalPathAllowed(fullPath, snapshot.restricted_paths)) continue;
                      try {
                        const text = await localFolderBridge.read(folder, fullPath, snapshot.restricted_paths);
                        const rel = fullPath.startsWith(prefix) ? fullPath.slice(prefix.length) : fullPath;
                        const bounded = text.slice(0, maxBytesPerFile);
                        totalBytesRead += bounded.length;
                        filesMap[rel] = bounded;
                      } catch {
                        // Skip unreadable or oversized snippet
                      }
                    }

                    if (localIntent === 'deep_explain') {
                      const graph = buildRepoGraphFromFiles({
                        workspaceName: folder.name,
                        filePaths: visibleFiles,
                        filesMap,
                      });
                      const index = buildSymbolIndexFromFiles(filesMap);
                      const affected = Array.from(
                        new Set([
                          ...graph.entrypoints,
                          ...graph.packages.map((p) => p.manifestPath),
                          ...visibleFiles,
                        ]),
                      ).slice(0, 12);
                      return {
                        ok: true,
                        reply: formatDeepExplainReply({
                          prompt,
                          graph,
                          index,
                          filesMap,
                          activeFilePath: activeRel,
                        }),
                        affectedFiles: affected,
                        hasDiff: false,
                      };
                    }

                    if (localIntent === 'improve_project' || localIntent === 'idea_brainstorm') {
                      const graph = buildRepoGraphFromFiles({
                        workspaceName: folder.name,
                        filePaths: visibleFiles,
                        filesMap,
                      });
                      const index = buildSymbolIndexFromFiles(filesMap);
                      const report = buildImprovementAdvisorReport({ graph, index, prompt });
                      const mode = classifyAdvisorMode(prompt);
                      const affected = Array.from(
                        new Set([
                          ...index.markers.map((m) => m.filePath),
                          ...graph.entrypoints,
                          ...visibleFiles,
                        ]),
                      ).slice(0, 12);
                      return {
                        ok: true,
                        reply: formatAdvisorReply({ prompt, report, mode }),
                        affectedFiles: affected,
                        hasDiff: false,
                      };
                    }

                    if (localIntent === 'learn_workflow') {
                      return {
                        ok: true,
                        reply: buildWorkflowSummary({
                          prompt,
                          filePaths: visibleFiles,
                          filesMap,
                        }),
                        affectedFiles: visibleFiles.slice(0, 12),
                        hasDiff: false,
                      };
                    }
                    if (localIntent === 'check_summary') {
                      return {
                        ok: true,
                        reply: formatProjectCheckSummary({
                          prompt,
                          filePaths: visibleFiles,
                          activeFilePath: activeRel,
                          filesMap,
                        }),
                        affectedFiles: visibleFiles.slice(0, 10),
                        hasDiff: false,
                      };
                    }
                    const basicReply = buildBasicOrProjectChatReply({
                      prompt,
                      workspaceName: folder.name,
                      filePaths: visibleFiles,
                      activeFilePath: activeRel,
                      filesMap,
                    });
                    return {
                      ok: true,
                      reply: basicReply.reply,
                      affectedFiles: basicReply.affectedFiles,
                      hasDiff: false,
                    };
                  }
                }
                const reply = await hostBridge.sendChatTurn(prompt, folder ? null : activeFilePath, signal);
                if (!signal.aborted) {
                  void hostBridge.getBatchReview().then(setBatch).catch(() => undefined);
                  if (selfImproveState.self_improvement_enabled) {
                    void hostBridge.getSelfImprovementsState().then(setSelfImproveState).catch(() => undefined);
                  }
                  if (reply.hasDiff || reply.affectedFiles.length > 0) {
                    await ui.refresh();
                    if (!folder && reply.hasDiff && reply.affectedFiles.length > 0) {
                      const rawTarget = reply.affectedFiles[0];
                      const wsPrefix = `local_paths/workspaces/${snapshot.active_workspace_id}/`;
                      const fullTarget = rawTarget.startsWith('local_paths/workspaces/')
                        ? rawTarget
                        : `${wsPrefix}${rawTarget.replace(/^\/+/, '')}`;
                      void openFile(fullTarget);
                    }
                  }
                }
                return reply;
              }}
              onViewChanges={() => {
                void ui.refresh();
                setDiffReviewOpen(true);
              }}
            />
          </div>
        }
      />
      <footer aria-label="Status bar" className="flex min-h-6 min-w-0 max-w-full shrink-0 flex-wrap items-center justify-between gap-x-3 gap-y-0.5 border-t border-zinc-800 bg-[#1f2024] px-3 py-1 text-[11px] text-zinc-400">
        <span className="min-w-0 truncate whitespace-nowrap">
          {snapshot.engine_state} · {folder ? 'Local folder (read only)' : snapshot.active_workspace_id}
        </span>
        <span className="min-w-0 truncate whitespace-nowrap">
          {readiness ? readiness.notice : 'Checking readiness…'}
          {!folder && ` · ${snapshot.dirty_count} changed`}
        </span>
      </footer>
      <dialog
        ref={diffDialogRef}
        data-state={diffModalAnimState}
        onCancel={(e) => {
          e.preventDefault();
          setDiffReviewOpen(false);
        }}
        onClose={() => {
          if (diffReviewOpen) setDiffReviewOpen(false);
        }}
        onClick={(e) => {
          if (e.target === diffDialogRef.current) setDiffReviewOpen(false);
        }}
        aria-label="Diff Review"
        className="diff-modal-dialog fixed inset-0 m-auto max-h-[85dvh] w-[min(92vw,64rem)] overflow-y-auto rounded-lg border border-zinc-700 bg-[#18181b] p-0 text-zinc-100 backdrop:bg-black/60"
      >
        <div className="sticky top-0 z-10 flex items-center justify-between border-b border-zinc-800 bg-[#1f2024] px-5 py-3">
          <span className="text-sm font-semibold">Changes &amp; Review</span>
          <button
            type="button"
            aria-label="Close Diff Review"
            onClick={() => setDiffReviewOpen(false)}
            className="rounded p-1 hover:bg-zinc-800"
          >
            <X className="h-4 w-4" aria-hidden="true" />
          </button>
        </div>
        <div className="p-5">
          {visibleBatch && (
            <div className="mb-4 rounded-lg border border-zinc-800 bg-[#1f2024] overflow-hidden">
              <BatchReview
                paths={visibleBatch.paths}
                busy={batchBusy}
                canApply={snapshot.engine_state === 'RUNNING'}
                onApply={() => void resolveBatch(true)}
                onCancel={() => void resolveBatch(false)}
              />
            </div>
          )}
          <DiffReviewPanel
            diffs={ui.diffs}
            onRollback={async (relativePath) => {
              try {
                const res = await hostBridge.rollbackFile(relativePath);
                if (res.snapshot) setSnapshot(res.snapshot);
                if (res.diffs) ui.setDiffs(res.diffs);
                await ui.refresh();
                setFeedback('File restored.');
              } catch {
                setFeedback('Could not roll back this file.');
              }
            }}
            onOpenDiffTab={(relativePath) => {
              ui.openDiffTab(relativePath);
              setDiffReviewOpen(false);
            }}
            onExport={async () => {
              try {
                const res = await hostBridge.exportWorkspace();
                return res.ok ? res.manifest : null;
              } catch {
                setFeedback('Could not export workspace.');
                return null;
              }
            }}
          />
        </div>
      </dialog>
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
