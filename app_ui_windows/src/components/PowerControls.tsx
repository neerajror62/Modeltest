import { Power, Pause, Play, Square } from 'lucide-react';
import type { HostSnapshot } from '../../host/bridge';

interface PowerControlsProps {
  engineState: HostSnapshot['engine_state'];
  onAction: (action: 'ON' | 'PAUSE' | 'RESUME' | 'SHUTDOWN') => void;
}

export function PowerControls({ engineState, onAction }: PowerControlsProps) {
  const stateLabelColor =
    engineState === 'RUNNING'
      ? 'text-emerald-400'
      : engineState === 'PAUSED'
        ? 'text-amber-400'
        : 'text-zinc-300';

  return (
    <section className="border border-zinc-800 rounded-lg bg-[#1f2024] p-4 space-y-4">
      <div className="flex items-center justify-between gap-2">
        <div>
          <h2 className="text-sm font-semibold text-zinc-100">Manual Lifecycle Controls</h2>
          <p className="text-xs text-zinc-400">Model never auto-starts on app launch.</p>
        </div>
        <span className={`font-mono text-xs font-medium ${stateLabelColor}`}>
          State: {engineState}
        </span>
      </div>

      <div className="grid grid-cols-2 sm:grid-cols-4 gap-2">
        <button
          type="button"
          onClick={() => onAction('ON')}
          className="flex items-center justify-center gap-1.5 rounded-md bg-blue-600 px-3 py-2 text-xs font-medium text-white hover:bg-blue-500 whitespace-nowrap"
        >
          <Power className="h-3.5 w-3.5" aria-hidden="true" />
          On
        </button>
        <button
          type="button"
          onClick={() => onAction('PAUSE')}
          className="flex items-center justify-center gap-1.5 rounded-md border border-zinc-700 bg-zinc-800 px-3 py-2 text-xs font-medium text-zinc-100 hover:bg-zinc-700 whitespace-nowrap"
        >
          <Pause className="h-3.5 w-3.5" aria-hidden="true" />
          Pause
        </button>
        <button
          type="button"
          onClick={() => onAction('RESUME')}
          className="flex items-center justify-center gap-1.5 rounded-md border border-zinc-700 bg-zinc-800 px-3 py-2 text-xs font-medium text-zinc-100 hover:bg-zinc-700 whitespace-nowrap"
        >
          <Play className="h-3.5 w-3.5" aria-hidden="true" />
          Resume
        </button>
        <button
          type="button"
          onClick={() => onAction('SHUTDOWN')}
          className="flex items-center justify-center gap-1.5 rounded-md border border-red-800/70 bg-red-950/50 px-3 py-2 text-xs font-medium text-red-200 hover:bg-red-900/60 whitespace-nowrap"
        >
          <Square className="h-3.5 w-3.5" aria-hidden="true" />
          Shutdown
        </button>
      </div>
    </section>
  );
}
