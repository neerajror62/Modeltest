import { useState } from 'react';
import { FolderPlus, ArrowUpRight } from 'lucide-react';
import type { HostSnapshot } from '../../host/bridge';

interface WorkspaceSwitcherProps {
  snapshot: HostSnapshot;
  onCreate: (id: string, name: string, platform: string, lang: string) => void;
  onSwitch: (workspaceId: string) => void;
  onPromote: (workspaceId: string, lang: string) => void;
}

export function WorkspaceSwitcher({ snapshot, onCreate, onSwitch, onPromote }: WorkspaceSwitcherProps) {
  const [wsId, setWsId] = useState('');
  const [wsName, setWsName] = useState('');
  const [platform, setPlatform] = useState('windows');
  const [lang, setLang] = useState('rust');

  const handleCreate = (e: React.FormEvent) => {
    e.preventDefault();
    if (!wsId.trim() || !wsName.trim()) return;
    onCreate(wsId.trim(), wsName.trim(), platform, lang);
    setWsId('');
    setWsName('');
  };

  return (
    <div className="space-y-5">
      <div className="border-b border-zinc-800 pb-3">
        <h1 className="text-xl font-semibold tracking-tight text-zinc-100" style={{ fontFamily: 'var(--font-display)' }}>
          Workspaces
        </h1>
        <p className="mt-1 text-sm text-zinc-400">
          Isolated project workspaces with separate preferences, backups, and extend-only path restrictions.
        </p>
      </div>

      <section className="rounded-lg border border-zinc-800 bg-[#1f2024] p-4 space-y-3">
        <h2 className="text-sm font-semibold text-zinc-100">Registered Workspaces</h2>
        <div className="divide-y divide-zinc-800 border-y border-zinc-800">
          {snapshot.workspaces.map((ws) => {
            const isActive = ws.id === snapshot.active_workspace_id;
            return (
              <div key={ws.id} className="flex flex-wrap items-center justify-between gap-3 py-2.5 text-xs">
                <div className="space-y-0.5">
                  <div className="font-medium text-zinc-100">
                    {ws.name}
                  </div>
                  <div className="text-[11px] font-mono text-zinc-400">
                    {ws.id} · {ws.platform} · {ws.default_lang}
                  </div>
                </div>
                <div className="flex items-center gap-2">
                  {isActive ? (
                    <span className="text-xs font-medium text-emerald-400">Active</span>
                  ) : (
                    <button
                      type="button"
                      onClick={() => onSwitch(ws.id)}
                      className="rounded border border-zinc-700 bg-zinc-800 px-2.5 py-1 text-[11px] font-medium text-zinc-100 hover:bg-zinc-700 whitespace-nowrap"
                    >
                      Switch
                    </button>
                  )}
                  <button
                    type="button"
                    onClick={() => onPromote(ws.id, ws.default_lang)}
                    className="flex items-center gap-1 rounded border border-zinc-700 px-2.5 py-1 text-[11px] text-zinc-300 hover:bg-zinc-800 whitespace-nowrap"
                  >
                    <ArrowUpRight className="h-3 w-3" aria-hidden="true" />
                    Promote
                  </button>
                </div>
              </div>
            );
          })}
        </div>
      </section>

      <section className="rounded-lg border border-zinc-800 bg-[#1f2024] p-4 space-y-3">
        <h2 className="text-sm font-semibold text-zinc-100">Create Workspace</h2>
        <form onSubmit={handleCreate} className="grid grid-cols-1 sm:grid-cols-5 gap-2">
          <input
            aria-label="Workspace ID"
            value={wsId}
            onChange={(e) => setWsId(e.target.value)}
            placeholder="workspace_id"
            className="rounded border border-zinc-700 bg-[#18181b] px-2.5 py-1.5 text-xs font-mono text-zinc-100 focus:border-blue-500 focus:outline-none"
          />
          <input
            aria-label="Workspace Name"
            value={wsName}
            onChange={(e) => setWsName(e.target.value)}
            placeholder="Display name"
            className="rounded border border-zinc-700 bg-[#18181b] px-2.5 py-1.5 text-xs text-zinc-100 focus:border-blue-500 focus:outline-none"
          />
          <select
            aria-label="Target platform"
            value={platform}
            onChange={(e) => setPlatform(e.target.value)}
            className="rounded border border-zinc-700 bg-[#18181b] px-2.5 py-1.5 text-xs text-zinc-100 focus:border-blue-500 focus:outline-none"
          >
            <option value="windows">windows</option>
            <option value="android">android</option>
            <option value="web">web</option>
          </select>
          <select
            aria-label="Default language"
            value={lang}
            onChange={(e) => setLang(e.target.value)}
            className="rounded border border-zinc-700 bg-[#18181b] px-2.5 py-1.5 text-xs text-zinc-100 focus:border-blue-500 focus:outline-none"
          >
            <option value="rust">rust</option>
            <option value="kotlin">kotlin</option>
            <option value="cpp">cpp</option>
            <option value="java">java</option>
            <option value="javascript">javascript</option>
          </select>
          <button
            type="submit"
            className="flex items-center justify-center gap-1.5 rounded-md bg-blue-600 px-3 py-1.5 text-xs font-medium text-white hover:bg-blue-500 whitespace-nowrap"
          >
            <FolderPlus className="h-3.5 w-3.5" aria-hidden="true" />
            Create
          </button>
        </form>
      </section>
    </div>
  );
}
