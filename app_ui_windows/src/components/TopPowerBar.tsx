import { Pause, Play, Power, Square } from 'lucide-react';
import { useState } from 'react';

export type PowerAction = 'ON' | 'PAUSE' | 'RESUME' | 'SHUTDOWN';

interface TopPowerBarProps {
  engineState: 'OFF' | 'RUNNING' | 'PAUSED';
  onAction: (action: PowerAction) => Promise<void>;
  selfImprovementEnabled?: boolean;
  selfImprovementRunning?: boolean;
  onToggleSelfImprovement?: () => void;
}

export function TopPowerBar({
  engineState,
  onAction,
  selfImprovementEnabled = false,
  selfImprovementRunning = false,
  onToggleSelfImprovement,
}: TopPowerBarProps) {
  const [busy, setBusy] = useState<PowerAction | null>(null);

  const run = async (action: PowerAction) => {
    if (busy) return;
    setBusy(action);
    try {
      await onAction(action);
    } finally {
      setBusy(null);
    }
  };

  const canOn = engineState === 'OFF';
  const canPause = engineState === 'RUNNING';
  const canResume = engineState === 'PAUSED';
  const canOff = engineState !== 'OFF';

  const dotClass =
    engineState === 'RUNNING'
      ? 'bg-emerald-400'
      : engineState === 'PAUSED'
        ? 'bg-amber-400'
        : 'bg-zinc-500';

  return (
    <div
      role="group"
      aria-label="Engine power controls"
      className="flex min-w-0 max-w-full flex-wrap items-center gap-1 rounded-md border border-zinc-700/80 bg-[#18181b] px-1.5 py-1"
    >
      <span
        className={`mx-1 h-2 w-2 rounded-full shrink-0 ${dotClass}`}
        aria-hidden="true"
        title={`Engine ${engineState}`}
      />
      <button
        type="button"
        aria-label="Turn engine On"
        aria-pressed={engineState === 'RUNNING'}
        disabled={!canOn || busy !== null}
        onClick={() => void run('ON')}
        className={`flex items-center gap-1 rounded px-2 py-0.5 text-[11px] font-medium whitespace-nowrap transition-colors ${
          engineState === 'RUNNING'
            ? 'bg-emerald-600/25 text-emerald-300 border border-emerald-600/50'
            : 'text-zinc-200 hover:bg-zinc-800 border border-transparent disabled:opacity-40'
        }`}
      >
        <Power className="h-3 w-3" aria-hidden="true" />
        On
      </button>
      <button
        type="button"
        aria-label="Turn engine Off"
        aria-pressed={engineState === 'OFF'}
        disabled={!canOff || busy !== null}
        onClick={() => void run('SHUTDOWN')}
        className={`flex items-center gap-1 rounded px-2 py-0.5 text-[11px] font-medium whitespace-nowrap transition-colors ${
          engineState === 'OFF'
            ? 'bg-zinc-700/60 text-zinc-200 border border-zinc-600/60'
            : 'text-zinc-200 hover:bg-red-950/60 hover:text-red-200 border border-transparent disabled:opacity-40'
        }`}
      >
        <Square className="h-3 w-3" aria-hidden="true" />
        Off
      </button>
      <button
        type="button"
        aria-label="Pause engine"
        aria-pressed={engineState === 'PAUSED'}
        disabled={!canPause || busy !== null}
        onClick={() => void run('PAUSE')}
        className={`flex items-center gap-1 rounded px-2 py-0.5 text-[11px] font-medium whitespace-nowrap transition-colors ${
          engineState === 'PAUSED'
            ? 'bg-amber-600/25 text-amber-300 border border-amber-600/50'
            : 'text-zinc-200 hover:bg-zinc-800 border border-transparent disabled:opacity-40'
        }`}
      >
        <Pause className="h-3 w-3" aria-hidden="true" />
        Pause
      </button>
      <button
        type="button"
        aria-label="Resume engine"
        disabled={!canResume || busy !== null}
        onClick={() => void run('RESUME')}
        className="flex items-center gap-1 rounded px-2 py-0.5 text-[11px] font-medium text-zinc-200 hover:bg-zinc-800 border border-transparent disabled:opacity-40 whitespace-nowrap transition-colors"
      >
        <Play className="h-3 w-3" aria-hidden="true" />
        Resume
      </button>
      <span className="mx-0.5 h-3.5 w-px bg-zinc-700/80 shrink-0" aria-hidden="true" />
      <button
        type="button"
        aria-label="Toggle Self-Improvement"
        aria-pressed={selfImprovementEnabled}
        title={
          selfImprovementEnabled
            ? 'Self-Improve is ON — click to turn OFF'
            : 'Self-Improve is OFF — click to turn ON'
        }
        onClick={() => onToggleSelfImprovement?.()}
        className={`flex items-center gap-1.5 rounded px-2 py-0.5 text-[11px] font-medium whitespace-nowrap transition-colors border ${
          selfImprovementEnabled
            ? 'border-emerald-600/50 bg-emerald-600/20 text-emerald-300 hover:bg-emerald-600/30'
            : 'border-zinc-700/80 bg-zinc-800/70 text-zinc-400 hover:bg-zinc-700/70 hover:text-zinc-200'
        }`}
      >
        {selfImprovementEnabled && selfImprovementRunning && (
          <span className="h-1.5 w-1.5 rounded-full animate-pulse bg-sky-400" aria-hidden="true" />
        )}
        Self-Improve: {selfImprovementEnabled ? 'ON' : 'OFF'}
      </button>
    </div>
  );
}
