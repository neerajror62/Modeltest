import { useState } from 'react';
import { Plus, Trash2, ShieldAlert } from 'lucide-react';
import type { HostSnapshot } from '../../host/bridge';

interface RestrictedAreaPanelProps {
  paths: HostSnapshot['restricted_paths'];
  onAdd: (path: string) => void;
  onRemove: (path: string) => void;
  onProbe: (path: string) => Promise<string>;
}

export function RestrictedAreaPanel({ paths, onAdd, onRemove, onProbe }: RestrictedAreaPanelProps) {
  const [enterPath, setEnterPath] = useState('');
  const [probePath, setProbePath] = useState('../restricted_vault/secret.env');
  const [probeOut, setProbeOut] = useState<string | null>(null);

  const handleSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    if (!enterPath.trim()) return;
    onAdd(enterPath.trim());
    setEnterPath('');
  };

  return (
    <section className="border border-zinc-800 rounded-lg bg-[#1f2024] p-4 space-y-4">
      <div>
        <h2 className="text-sm font-semibold text-zinc-100">Restricted Area Blocklist</h2>
        <p className="text-xs text-zinc-400">
          Canonical Rust PathGuard blocks symlinks, junctions, traversal, and case variants; persisted in{' '}
          <span className="font-mono text-zinc-300">local_paths/restricted_paths.json</span>.
        </p>
      </div>

      <form onSubmit={handleSubmit} className="flex flex-col sm:flex-row gap-2">
        <label htmlFor="enter_path" className="sr-only">
          enter_path
        </label>
        <input
          id="enter_path"
          name="enter_path"
          value={enterPath}
          onChange={(e) => setEnterPath(e.target.value)}
          placeholder="enter_path (e.g. C:\Secrets or local_paths/private)"
          className="flex-1 rounded-md border border-zinc-700 bg-[#18181b] px-3 py-1.5 text-sm font-mono text-zinc-100 placeholder:text-zinc-500"
        />
        <button
          type="submit"
          className="flex items-center justify-center gap-1.5 rounded-md bg-blue-600 px-3 py-1.5 text-xs font-medium text-white hover:bg-blue-500 whitespace-nowrap"
        >
          <Plus className="h-3.5 w-3.5" aria-hidden="true" />
          Add Path
        </button>
      </form>

      <div className="divide-y divide-zinc-800 border-y border-zinc-800">
        {paths.map((p) => (
          <div key={p} className="flex items-center justify-between gap-3 py-2 text-xs">
            <span className="font-mono text-zinc-200 break-all">{p}</span>
            <button
              type="button"
              onClick={() => onRemove(p)}
              aria-label={`Remove restricted path ${p}`}
              className="flex items-center gap-1 rounded border border-zinc-700 px-2 py-1 text-[11px] text-zinc-300 hover:bg-zinc-800 shrink-0"
            >
              <Trash2 className="h-3 w-3" aria-hidden="true" />
              Remove
            </button>
          </div>
        ))}
      </div>

      <div className="flex flex-col sm:flex-row gap-2">
        <label htmlFor="pathguard-probe" className="sr-only">
          Test PathGuard
        </label>
        <input
          id="pathguard-probe"
          value={probePath}
          onChange={(e) => setProbePath(e.target.value)}
          className="flex-1 rounded-md border border-zinc-700 bg-[#18181b] px-3 py-1.5 text-xs font-mono text-zinc-200"
        />
        <button
          type="button"
          onClick={async () => setProbeOut(await onProbe(probePath))}
          className="flex items-center justify-center gap-1.5 rounded-md border border-zinc-700 bg-zinc-800 px-3 py-1.5 text-xs font-medium text-zinc-100 hover:bg-zinc-700 whitespace-nowrap"
        >
          <ShieldAlert className="h-3.5 w-3.5" aria-hidden="true" />
          Test PathGuard
        </button>
      </div>

      {probeOut && (
        <div className="rounded border border-zinc-700 bg-[#18181b] px-3 py-2 font-mono text-xs text-zinc-200">
          {probeOut}
        </div>
      )}
    </section>
  );
}
