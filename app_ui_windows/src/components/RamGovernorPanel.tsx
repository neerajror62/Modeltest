import { useState } from 'react';
import type { HostSnapshot } from '../../host/bridge';

interface RamGovernorPanelProps {
  snapshot: HostSnapshot;
  onUpdateCap: (mb: number) => void;
}

export function RamGovernorPanel({ snapshot, onUpdateCap }: RamGovernorPanelProps) {
  const [input, setInput] = useState(String(snapshot.max_ram_mb));
  const pct = Math.min(100, Math.round((snapshot.used_ram_mb / Math.max(256, snapshot.max_ram_mb)) * 100));

  return (
    <section className="rounded-lg border border-zinc-800 bg-[#1f2024] p-4 space-y-4">
      <div>
        <h2 className="text-sm font-semibold text-zinc-100">Memory Limit</h2>
        <p className="text-xs text-zinc-400">Hard RAM cap enforced by the desktop host.</p>
      </div>

      <div className="flex items-end gap-2">
        <div className="flex-1 space-y-1">
          <label htmlFor="ram-cap-mb" className="block text-xs text-zinc-400">
            Max RAM (MB)
          </label>
          <input
            id="ram-cap-mb"
            type="number"
            min={256}
            max={32768}
            value={input}
            onChange={(e) => setInput(e.target.value)}
            className="w-full rounded-md border border-zinc-700 bg-[#18181b] px-3 py-1.5 text-sm font-mono tabular-nums text-zinc-100 focus:border-blue-500 focus:outline-none"
          />
        </div>
        <button
          type="button"
          onClick={() => onUpdateCap(Number(input) || 1024)}
          className="rounded-md bg-zinc-200 px-3 py-2 text-xs font-medium text-zinc-900 hover:bg-white transition-colors whitespace-nowrap shrink-0"
        >
          Apply Cap
        </button>
      </div>

      <div className="space-y-1.5">
        <div className="flex justify-between text-xs text-zinc-400 tabular-nums">
          <span>
            {snapshot.used_ram_mb} / {snapshot.max_ram_mb} MB
          </span>
          <span>{pct}%</span>
        </div>
        <div className="h-2 w-full overflow-hidden rounded bg-zinc-800">
          <div
            className={`h-full origin-left transition-transform duration-150 ${
              pct >= 95 ? 'bg-red-500' : pct >= 85 ? 'bg-amber-500' : 'bg-blue-500'
            }`}
            style={{ transform: `scaleX(${pct / 100})` }}
          />
        </div>
      </div>
    </section>
  );
}
