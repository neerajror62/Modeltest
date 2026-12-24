import { ChevronDown, ChevronUp, Play, Square, Terminal, Trash2 } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';

export interface TerminalEntry {
  id: string;
  command: string;
  stdout: string;
  stderr: string;
  notice: string;
  ok: boolean;
}

interface TerminalRunPayload {
  ok: boolean;
  exit_code: number | null;
  stdout: string;
  stderr: string;
  notice: string;
}

interface TerminalPanelProps {
  workspaceId: string;
  onRun: (sessionId: string, command: string, signal: AbortSignal) => Promise<TerminalRunPayload>;
  onStop: (sessionId: string) => Promise<void>;
}

const SESSION_ID = 'workbench_cmd_1';

export function TerminalPanel({ workspaceId, onRun, onStop }: TerminalPanelProps) {
  const [expanded, setExpanded] = useState(true);
  const [command, setCommand] = useState('');
  const [entries, setEntries] = useState<TerminalEntry[]>([]);
  const [running, setRunning] = useState(false);
  const abortRef = useRef<AbortController | null>(null);
  const scrollRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (expanded && scrollRef.current) {
      scrollRef.current.scrollTop = scrollRef.current.scrollHeight;
    }
  }, [entries, expanded]);

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = command.trim();
    if (!trimmed || running) return;

    setExpanded(true);
    setCommand('');
    setRunning(true);

    const controller = new AbortController();
    abortRef.current = controller;

    try {
      const res = await onRun(SESSION_ID, trimmed, controller.signal);
      setEntries((prev) => [
        ...prev,
        {
          id: `t-${Date.now()}`,
          command: trimmed,
          stdout: res.stdout,
          stderr: res.stderr,
          notice: res.notice,
          ok: res.ok,
        },
      ]);
    } catch {
      setEntries((prev) => [
        ...prev,
        {
          id: `t-${Date.now()}`,
          command: trimmed,
          stdout: '',
          stderr: '',
          notice: controller.signal.aborted ? 'Command stopped.' : 'Could not run command.',
          ok: false,
        },
      ]);
    } finally {
      abortRef.current = null;
      setRunning(false);
    }
  };

  const handleStop = async () => {
    abortRef.current?.abort();
    await onStop(SESSION_ID);
  };

  return (
    <section
      aria-label="Terminal panel"
      className={`flex shrink-0 flex-col border-t border-zinc-800 bg-[#141417] ${
        expanded ? 'h-44' : 'h-8'
      }`}
    >
      <div className="flex h-8 shrink-0 items-center justify-between gap-2 border-b border-zinc-800/80 bg-[#1b1c20] px-3">
        <div className="flex items-center gap-2 min-w-0">
          <Terminal className="h-3.5 w-3.5 text-zinc-400 shrink-0" aria-hidden="true" />
          <span className="text-[11px] font-semibold uppercase tracking-wider text-zinc-200 whitespace-nowrap">
            Terminal
          </span>
          <span className="text-[11px] font-mono text-zinc-500 truncate">
            {workspaceId}
          </span>
        </div>

        <div className="flex items-center gap-1 shrink-0">
          <button
            type="button"
            aria-label="Clear terminal output"
            onClick={() => setEntries([])}
            disabled={entries.length === 0}
            className="flex h-6 items-center gap-1 rounded px-1.5 text-[11px] text-zinc-400 hover:bg-zinc-800 hover:text-zinc-200 disabled:opacity-35"
          >
            <Trash2 className="h-3 w-3" aria-hidden="true" />
            Clear
          </button>
          <button
            type="button"
            aria-label={expanded ? 'Collapse terminal' : 'Expand terminal'}
            onClick={() => setExpanded((v) => !v)}
            className="flex h-6 w-6 items-center justify-center rounded text-zinc-400 hover:bg-zinc-800 hover:text-zinc-200"
          >
            {expanded ? (
              <ChevronDown className="h-3.5 w-3.5" aria-hidden="true" />
            ) : (
              <ChevronUp className="h-3.5 w-3.5" aria-hidden="true" />
            )}
          </button>
        </div>
      </div>

      {expanded && (
        <>
          <div
            ref={scrollRef}
            className="min-h-0 flex-1 overflow-y-auto px-3 py-2 font-mono text-[11px] leading-relaxed text-zinc-200"
          >
            {entries.length === 0 ? (
              <div className="text-zinc-500">
                Ready. Run approved workspace build commands (e.g. node --version, cargo check, tsc --noEmit).
              </div>
            ) : (
              <div className="space-y-2">
                {entries.map((entry) => (
                  <div key={entry.id} className="space-y-0.5">
                    <div className="text-blue-400">&gt; {entry.command}</div>
                    {entry.stdout && (
                      <pre className="whitespace-pre-wrap break-words text-zinc-200">{entry.stdout}</pre>
                    )}
                    {entry.stderr && (
                      <pre className="whitespace-pre-wrap break-words text-amber-300">{entry.stderr}</pre>
                    )}
                    {entry.notice && (
                      <div className={entry.ok ? 'text-zinc-500' : 'text-red-300'}>{entry.notice}</div>
                    )}
                  </div>
                ))}
              </div>
            )}
          </div>

          <form
            onSubmit={(e) => void handleSubmit(e)}
            className="flex h-9 shrink-0 items-center gap-2 border-t border-zinc-800/80 bg-[#18181b] px-3"
          >
            <span className="font-mono text-xs text-zinc-500 shrink-0" aria-hidden="true">
              &gt;
            </span>
            <label htmlFor="terminal-cmd-input" className="sr-only">
              Terminal command
            </label>
            <input
              id="terminal-cmd-input"
              type="text"
              value={command}
              onChange={(e) => setCommand(e.target.value)}
              placeholder="Enter command (e.g. node --version)..."
              autoComplete="off"
              className="min-w-0 flex-1 bg-transparent font-mono text-xs text-zinc-100 placeholder:text-zinc-500 focus:outline-none"
            />
            {running ? (
              <button
                type="button"
                aria-label="Stop running command"
                onClick={() => void handleStop()}
                className="flex items-center gap-1 rounded border border-red-800/70 bg-red-950/50 px-2.5 py-1 text-[11px] font-medium text-red-200 hover:bg-red-900/60 whitespace-nowrap shrink-0"
              >
                <Square className="h-3 w-3" aria-hidden="true" />
                Stop
              </button>
            ) : (
              <button
                type="submit"
                aria-label="Run command"
                disabled={!command.trim()}
                className="flex items-center gap-1 rounded bg-zinc-800 px-2.5 py-1 text-[11px] font-medium text-zinc-100 hover:bg-zinc-700 disabled:opacity-40 whitespace-nowrap shrink-0"
              >
                <Play className="h-3 w-3" aria-hidden="true" />
                Run
              </button>
            )}
          </form>
        </>
      )}
    </section>
  );
}
