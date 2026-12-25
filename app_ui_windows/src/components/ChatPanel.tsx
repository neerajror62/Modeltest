import { Check, FileDiff as FileDiffIcon, Send, Square, Trash2, X } from 'lucide-react';
import { useRef, useState } from 'react';
import type { ProposedImprovement } from '../../host/bridge';

export interface ChatMessage {
  id: string;
  role: 'user' | 'assistant';
  text: string;
  affectedFiles?: string[];
  hasDiff?: boolean;
}

export interface ChatSendResult {
  reply: string;
  affectedFiles?: string[];
  hasDiff?: boolean;
}

interface ChatPanelProps {
  activeFilePath: string | null;
  onSend: (prompt: string, signal: AbortSignal) => Promise<string | ChatSendResult>;
  onViewChanges?: (affectedFiles: string[]) => void;
  compact?: boolean;
  pendingProposals?: ProposedImprovement[];
  onProposalAction?: (proposalId: string, action: 'apply' | 'dismiss') => void;
}

export function sanitizeAssistantReply(raw: string): string {
  const cleaned = raw
    .replace(/\r\n/g, '\n')
    .split('\n')
    .map((line) => line.replace(/^\s*\[[^\]\n]*?(?:MB\s*RAM|\bRAM\b)[^\]\n]*\]\s*/gi, ''))
    .filter((line) => {
      const trimmed = line.trim();
      if (!trimmed) return true;
      if (/^active\s+plugins\s*:/i.test(trimmed)) return false;
      if (/local\s+browser\s+workbench\s+mode/i.test(trimmed)) return false;
      if (/^received\s+prompt\s*:/i.test(trimmed)) return false;
      return true;
    })
    .join('\n')
    .replace(/\n{3,}/g, '\n\n')
    .trim();
  return cleaned || 'Done.';
}

export function ChatPanel({
  activeFilePath,
  onSend,
  onViewChanges,
  compact = false,
  pendingProposals = [],
  onProposalAction,
}: ChatPanelProps) {
  const [messages, setMessages] = useState<ChatMessage[]>([]);
  const [prompt, setPrompt] = useState('');
  const [pending, setPending] = useState(false);
  const abortRef = useRef<AbortController | null>(null);

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    const text = prompt.trim();
    if (!text || pending) return;

    const userMsg: ChatMessage = {
      id: `u-${Date.now()}`,
      role: 'user',
      text,
    };
    setMessages((prev) => [...prev, userMsg]);
    setPrompt('');
    setPending(true);

    const controller = new AbortController();
    abortRef.current = controller;

    try {
      const result = await onSend(text, controller.signal);
      if (!controller.signal.aborted) {
        const rawReply = typeof result === 'string' ? result : result.reply;
        const affectedFiles = typeof result === 'string' ? [] : (result.affectedFiles ?? []);
        const hasDiff = typeof result === 'string' ? false : Boolean(result.hasDiff);
        setMessages((prev) => [
          ...prev,
          {
            id: `a-${Date.now()}`,
            role: 'assistant',
            text: sanitizeAssistantReply(rawReply),
            affectedFiles,
            hasDiff,
          },
        ]);
      }
    } catch {
      if (controller.signal.aborted) {
        setMessages((prev) => [
          ...prev,
          { id: `a-${Date.now()}`, role: 'assistant', text: 'Stopped.' },
        ]);
      } else {
        setMessages((prev) => [
          ...prev,
          {
            id: `a-${Date.now()}`,
            role: 'assistant',
            text: 'Could not reach the local desktop host.',
          },
        ]);
      }
    } finally {
      abortRef.current = null;
      setPending(false);
    }
  };

  const handleStop = () => {
    abortRef.current?.abort();
  };

  const handleClear = () => {
    abortRef.current?.abort();
    setMessages([]);
  };

  return (
    <div className="flex h-full min-h-0 min-w-0 flex-col bg-[#18181b]">
      <div
        className={`flex min-h-10 min-w-0 shrink-0 flex-wrap items-center justify-between gap-2 border-b border-zinc-800 py-1.5 ${
          compact ? 'px-3' : 'px-5'
        }`}
      >
        <div className="min-w-0 flex-1">
          <h2
            className="text-xs font-semibold uppercase tracking-wider text-zinc-200 truncate"
            style={{ fontFamily: 'var(--font-display)' }}
          >
            Chat
          </h2>
        </div>
        <div className="flex min-w-0 items-center gap-2 shrink-0">
          {!compact && activeFilePath && (
            <span className="hidden md:inline truncate max-w-xs text-[11px] font-mono text-zinc-400">
              {activeFilePath}
            </span>
          )}
          <button
            type="button"
            onClick={handleClear}
            disabled={messages.length === 0 && !pending}
            className="flex items-center gap-1 rounded border border-zinc-700 bg-zinc-800 px-2 py-0.5 text-[11px] font-medium text-zinc-200 hover:bg-zinc-700 disabled:opacity-40 whitespace-nowrap shrink-0"
          >
            <Trash2 className="h-3 w-3" aria-hidden="true" />
            Clear
          </button>
        </div>
      </div>

      <div className={`min-h-0 min-w-0 flex-1 overflow-y-auto overflow-x-auto py-3 space-y-3 ${compact ? 'px-3' : 'px-5'}`}>
        {messages.length === 0 ? (
          <div className="flex h-full items-center justify-center text-center">
            <p className="max-w-sm text-xs text-zinc-400">
              Ask what the loaded project does, explore its workflow, or type /help. Use the top-right On button to start the engine.
            </p>
          </div>
        ) : (
          <div className="mx-auto min-w-0 max-w-3xl space-y-3">
            {messages.map((msg) => (
              <div
                key={msg.id}
                className={`min-w-0 rounded-lg border px-4 py-3 text-xs leading-relaxed ${
                  msg.role === 'user'
                    ? 'border-zinc-700 bg-[#22242a] text-zinc-100'
                    : 'border-zinc-800 bg-[#1f2024] text-zinc-200'
                }`}
              >
                <div className="mb-1 text-[11px] font-medium text-zinc-400">
                  {msg.role === 'user' ? 'You' : 'Local Engine'}
                </div>
                <div className="whitespace-pre-wrap break-words [overflow-wrap:anywhere]">
                  {msg.role === 'assistant' ? sanitizeAssistantReply(msg.text) : msg.text}
                </div>
                {msg.role === 'assistant' && msg.hasDiff && onViewChanges && (
                  <div className="mt-2.5 flex flex-wrap items-center gap-2">
                    <button
                      type="button"
                      onClick={() => onViewChanges(msg.affectedFiles ?? [])}
                      className="inline-flex items-center gap-1.5 rounded border border-zinc-700 bg-zinc-800 px-2.5 py-1 text-[11px] font-medium text-zinc-100 hover:bg-zinc-700 transition-colors"
                    >
                      <FileDiffIcon className="h-3.5 w-3.5 text-blue-400" aria-hidden="true" />
                      View Changes
                    </button>
                    {msg.affectedFiles && msg.affectedFiles.length > 0 && (
                      <span className="truncate text-[11px] text-zinc-400">
                        {msg.affectedFiles.slice(0, 3).join(', ')}
                        {msg.affectedFiles.length > 3 ? ` +${msg.affectedFiles.length - 3} more` : ''}
                      </span>
                    )}
                  </div>
                )}
              </div>
            ))}
          </div>
        )}
      </div>

      {pendingProposals.length > 0 && onProposalAction && (
        <div
          aria-label="Pending improvement proposals"
          className={`shrink-0 border-t border-zinc-800 bg-[#1a1b20] py-2 space-y-1.5 ${compact ? 'px-3' : 'px-5'}`}
        >
          {pendingProposals.slice(0, 2).map((prop) => (
            <div
              key={prop.id}
              className="flex flex-wrap items-center justify-between gap-2 rounded border border-zinc-700/80 bg-[#1f2024] px-2.5 py-1.5 text-[11px]"
            >
              <span className="min-w-0 flex-1 truncate text-zinc-200" title={prop.rationale}>
                Proposed: {prop.title}
              </span>
              <div className="flex shrink-0 items-center gap-1.5">
                <button
                  type="button"
                  onClick={() => onProposalAction(prop.id, 'apply')}
                  className="inline-flex items-center gap-1 rounded border border-emerald-600/60 bg-emerald-950/60 px-2 py-0.5 font-medium text-emerald-200 hover:bg-emerald-900/60"
                >
                  <Check className="h-3 w-3" aria-hidden="true" />
                  Apply
                </button>
                <button
                  type="button"
                  onClick={() => onProposalAction(prop.id, 'dismiss')}
                  className="inline-flex items-center gap-1 rounded border border-zinc-700 bg-zinc-800 px-2 py-0.5 font-medium text-zinc-300 hover:bg-zinc-700"
                >
                  <X className="h-3 w-3" aria-hidden="true" />
                  Dismiss
                </button>
              </div>
            </div>
          ))}
        </div>
      )}

      <form
        onSubmit={handleSubmit}
        className={`min-w-0 shrink-0 border-t border-zinc-800 bg-[#1f2024] py-2.5 ${compact ? 'px-3' : 'px-5'}`}
      >
        <div className="mx-auto flex min-w-0 max-w-3xl flex-wrap items-end gap-2">
          <div className="min-w-0 flex-1 basis-28">
            <label htmlFor="chat-prompt-input" className="sr-only">
              Prompt
            </label>
            <textarea
              id="chat-prompt-input"
              rows={2}
              value={prompt}
              onChange={(e) => setPrompt(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter' && !e.shiftKey) {
                  e.preventDefault();
                  void handleSubmit(e);
                }
              }}
              placeholder="Write a prompt for the active workspace..."
              className="w-full min-w-0 resize-none rounded-md border border-zinc-700 bg-[#18181b] px-3 py-2 text-xs text-zinc-100 placeholder:text-zinc-500 focus:border-blue-500 focus:outline-none"
            />
          </div>
          {pending ? (
            <button
              type="button"
              onClick={handleStop}
              className="flex items-center gap-1.5 rounded-md border border-red-800/70 bg-red-950/50 px-3 py-2 text-xs font-medium text-red-200 hover:bg-red-900/60 whitespace-nowrap shrink-0"
            >
              <Square className="h-3.5 w-3.5" aria-hidden="true" />
              Stop
            </button>
          ) : (
            <button
              type="submit"
              disabled={!prompt.trim()}
              className="flex items-center gap-1.5 rounded-md bg-blue-600 px-3 py-2 text-xs font-medium text-white hover:bg-blue-500 disabled:opacity-40 whitespace-nowrap shrink-0"
            >
              <Send className="h-3.5 w-3.5" aria-hidden="true" />
              Send
            </button>
          )}
        </div>
      </form>
    </div>
  );
}
