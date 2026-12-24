import { ChevronRight, ChevronDown, FileCode2, Folder, FolderOpen } from 'lucide-react';
import { useState } from 'react';
import { localFolderBridge, type LocalFolder } from '../state/localFolderBridge';
import type { FileTreeNode } from '../../host/bridge';

interface FolderTreePanelProps {
  workspaceId: string;
  nodes: FileTreeNode[];
  activePath: string | null;
  onSelectFile: (path: string) => void;
  onOpenFolder: (folder: LocalFolder) => void;
  onError: (message: string) => void;
}

function TreeBranch({
  nodes,
  depth,
  expanded,
  activePath,
  onToggleDir,
  onSelectFile,
}: {
  nodes: FileTreeNode[];
  depth: number;
  expanded: Set<string>;
  activePath: string | null;
  onToggleDir: (path: string) => void;
  onSelectFile: (path: string) => void;
}) {
  return (
    <div>
      {nodes.map((node) => {
        if (node.type === 'dir') {
          const isOpen = expanded.has(node.path);
          return (
            <div key={node.path}>
              <button
                type="button"
                aria-expanded={isOpen}
                onClick={() => onToggleDir(node.path)}
                style={{ paddingLeft: `${depth * 12 + 8}px` }}
                className="flex w-full items-center gap-1.5 py-1 pr-2 text-left text-xs text-zinc-300 hover:bg-zinc-800/60 transition-colors"
              >
                {isOpen ? (
                  <ChevronDown className="h-3.5 w-3.5 shrink-0 text-zinc-500" aria-hidden="true" />
                ) : (
                  <ChevronRight className="h-3.5 w-3.5 shrink-0 text-zinc-500" aria-hidden="true" />
                )}
                {isOpen ? (
                  <FolderOpen className="h-3.5 w-3.5 shrink-0 text-zinc-400" aria-hidden="true" />
                ) : (
                  <Folder className="h-3.5 w-3.5 shrink-0 text-zinc-400" aria-hidden="true" />
                )}
                <span className="truncate">{node.name}</span>
              </button>
              {isOpen && node.children && node.children.length > 0 && (
                <TreeBranch
                  nodes={node.children}
                  depth={depth + 1}
                  expanded={expanded}
                  activePath={activePath}
                  onToggleDir={onToggleDir}
                  onSelectFile={onSelectFile}
                />
              )}
            </div>
          );
        }

        const isActive = activePath === node.path;
        return (
          <button
            key={node.path}
            type="button"
            aria-current={isActive ? 'true' : undefined}
            onClick={() => onSelectFile(node.path)}
            style={{ paddingLeft: `${depth * 12 + 24}px` }}
            className={`flex w-full items-center gap-1.5 py-1 pr-2 text-left text-xs transition-colors ${
              isActive
                ? 'bg-zinc-800 text-zinc-100 font-medium'
                : 'text-zinc-400 hover:bg-zinc-800/50 hover:text-zinc-200'
            }`}
          >
            <FileCode2 className="h-3.5 w-3.5 shrink-0 text-zinc-500" aria-hidden="true" />
            <span className="truncate">{node.name}</span>
          </button>
        );
      })}
    </div>
  );
}

export function FolderTreePanel({
  workspaceId,
  nodes,
  activePath,
  onSelectFile,
  onOpenFolder,
  onError,
}: FolderTreePanelProps) {
  const [expanded, setExpanded] = useState<Set<string>>(
    () => new Set(['local_paths/workspaces', 'local_paths/workspaces/default_ws', 'core']),
  );

  const handleToggleDir = (dirPath: string) => {
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(dirPath)) next.delete(dirPath);
      else next.add(dirPath);
      return next;
    });
  };

  async function pickFolder() {
    try {
      const selected = await localFolderBridge.pickDesktop();
      if (selected) {
        setExpanded(new Set([selected.name]));
        onOpenFolder(selected);
      }
    } catch {
      onError('Could not open this folder. Check its location and size.');
    }
  }

  return (
    <aside
      aria-label="File Explorer"
      className="flex h-full min-h-0 min-w-0 w-full flex-col bg-[#1b1c20]"
    >
      <div className="flex min-w-0 shrink-0 flex-wrap items-center justify-between gap-2 border-b border-zinc-800 px-3 py-2">
        <span className="min-w-0 truncate text-xs font-semibold text-zinc-300">Explorer</span>
        <button
          type="button"
          className="shrink-0 rounded bg-zinc-800 px-2 py-1 text-xs hover:bg-zinc-700"
          onClick={() => void pickFolder()}
        >Open Folder</button>
        <span className="w-full truncate text-[11px] text-zinc-500">{workspaceId}</span>
      </div>
      <div className="min-h-0 min-w-0 flex-1 overflow-y-auto overflow-x-auto py-1.5">
        {nodes.length === 0 ? (
          <div className="px-3 py-4 text-xs text-zinc-500">No files available.</div>
        ) : (
          <TreeBranch
            nodes={nodes}
            depth={0}
            expanded={expanded}
            activePath={activePath}
            onToggleDir={handleToggleDir}
            onSelectFile={onSelectFile}
          />
        )}
      </div>
    </aside>
  );
}
