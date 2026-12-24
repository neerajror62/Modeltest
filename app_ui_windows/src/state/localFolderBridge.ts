import { hostBridge, type DesktopEntry, type FileTreeNode } from '../../host/bridge';

export interface LocalFolder {
  name: string;
  nativeTree: FileTreeNode[];
}

export const localFolderBridge = {
  async pickDesktop(): Promise<LocalFolder | null> {
    const selected = await hostBridge.pickLocalFolder();
    if (!selected) return null;
    const convert = (entries: DesktopEntry[]): FileTreeNode[] => entries.map(({ name, path, kind, children }) =>
      ({ name, path: `${selected.name}/${path}`, type: kind, children: convert(children) }));
    return { name: selected.name, nativeTree: [{ name: selected.name, path: selected.name,
      type: 'dir', children: convert(selected.tree) }] };
  },

  async read(folder: LocalFolder, path: string, rules: readonly string[]) {
    if (!path.startsWith(`${folder.name}/`) || !isLocalPathAllowed(path, rules)) {
      throw new Error('This file is restricted.');
    }
    return hostBridge.readLocalFile(path.slice(folder.name.length + 1));
  },
};

const key = (path: string) => path.trim().replaceAll('\\', '/').replace(/\/+$/, '').toLowerCase();

/** The native host enforces absolute restrictions; the UI also hides relative rules while open. */
export function isLocalPathAllowed(path: string, rules: readonly string[]) {
  const input = key(path);
  if (input.split('/').some((p) => p === '.git' || p === '.env' || p.startsWith('.env.'))) return false;
  return rules.every((rule) => {
    const normalized = key(rule);
    if (!normalized) return true;
    if (/^(?:[a-z]:\/|\/)/.test(normalized)) {
      // Local folder grants expose no absolute paths to the editor.
      const leaf = normalized.split('/').filter(Boolean).at(-1);
      return !leaf || !input.split('/').includes(leaf);
    }
    return !`/${input}/`.includes(`/${normalized}/`);
  });
}

export function folderTree(folder: LocalFolder, rules: readonly string[]): FileTreeNode[] {
  const filter = (nodes: FileTreeNode[]): FileTreeNode[] => nodes
    .filter((node) => isLocalPathAllowed(node.path, rules))
    .map((node) => ({ ...node, children: node.children && filter(node.children) }));
  return filter(folder.nativeTree);
}
