import { useCallback, useEffect, useState } from 'react';
import {
  hostBridge,
  type FileDiff,
  type FileTreeNode,
  type HostSnapshot,
} from '../../host/bridge';

export type ActiveView = 'explorer' | 'chat' | 'controls' | 'workspaces' | 'plugins' | 'review';

export interface EditorTab {
  id: string;
  label: string;
  kind: 'file' | 'diff';
  path: string;
  content?: string;
  draft?: string;
  editable?: boolean;
}

export function useUiStore() {
  const [snapshot, setSnapshot] = useState<HostSnapshot | null>(null);
  const [fileTree, setFileTree] = useState<FileTreeNode[]>([]);
  const [diffs, setDiffs] = useState<FileDiff[]>([]);
  const [activeView, setActiveView] = useState<ActiveView>('explorer');
  const [tabs, setTabs] = useState<EditorTab[]>([]);
  const [activeTabId, setActiveTabId] = useState<string | null>(null);
  const [feedback, setFeedback] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    try {
      const [snap, treeRes, diffRes] = await Promise.all([
        hostBridge.getSnapshot(),
        hostBridge.getFileTree(),
        hostBridge.getDiffs(),
      ]);
      setSnapshot(snap);
      if (treeRes.ok) setFileTree(treeRes.tree);
      if (diffRes.ok) setDiffs(diffRes.diffs);
      setError(null);
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Unable to reach desktop host.');
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  const openFileTab = useCallback(async (filePath: string) => {
    const tabId = `file:${filePath}`;
    setActiveView('explorer');
    setActiveTabId(tabId);
    const existing = tabs.find((t) => t.id === tabId);
    if (existing) return;

    const res = await hostBridge.readFile(filePath);
    if (!res.ok || res.content === undefined) {
      setFeedback(res.error ?? 'Could not open file.');
      return;
    }
    const label = filePath.split('/').pop() ?? filePath;
    setTabs((prev) => [
      ...prev.filter((t) => t.id !== tabId),
      {
        id: tabId,
        label,
        kind: 'file',
        path: filePath,
        content: res.content,
        draft: res.content,
        editable: Boolean(res.editable),
      },
    ]);
  }, [tabs]);

  const openDiffTab = useCallback((relativePath: string) => {
    const tabId = `diff:${relativePath}`;
    const label = `${relativePath.split('/').pop() ?? relativePath} (Diff)`;
    setTabs((prev) =>
      prev.some((t) => t.id === tabId)
        ? prev
        : [...prev, { id: tabId, label, kind: 'diff', path: relativePath }],
    );
    setActiveTabId(tabId);
    setActiveView('explorer');
  }, []);

  const updateTabDraft = useCallback((tabId: string, nextDraft: string) => {
    setTabs((prev) => prev.map((t) => (t.id === tabId ? { ...t, draft: nextDraft } : t)));
  }, []);

  const discardTabDraft = useCallback((tabId: string) => {
    setTabs((prev) => prev.map((t) => (t.id === tabId ? { ...t, draft: t.content } : t)));
  }, []);

  const closeTab = useCallback((tabId: string) => {
    setTabs((prev) => {
      const next = prev.filter((t) => t.id !== tabId);
      setActiveTabId((cur) => (cur === tabId ? (next[next.length - 1]?.id ?? null) : cur));
      return next;
    });
  }, []);

  return {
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
  };
}
