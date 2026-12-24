import { Send, Square, Trash2 } from 'lucide-react';
import { useRef, useState } from 'react';

export interface ChatMessage {
  id: string;
  role: 'user' | 'assistant';
  text: string;
}

interface ChatPanelProps {
  activeFilePath: string | null;
  onSend: (prompt: string, signal: AbortSignal) => Promise<string>;
  compact?: boolean;
}

export function ChatPanel({ activeFilePath, onSend, compact = false }: ChatPanelProps) {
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
      const reply = await onSend(text, controller.signal);
      if (!controller.signal.aborted) {
        setMessages((prev) => [
          ...prev,
          { id: `a-${Date.now()}`, role: 'assistant', text: reply },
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
    <div className="flex h-full min-h-0 flex-col bg-[#18181b]">
      <div
        className={`flex h-10 shrink-0 items-center justify-between gap-2 border-b border-zinc-800 ${
          compact ? 'px-3' : 'px-5'
        }`}
      >
        <div className="min-w-0">
          <h2
            className="text-xs font-semibold uppercase tracking-wider text-zinc-200 truncate"
            style={{ fontFamily: 'var(--font-display)' }}
          >
            Chat
          </h2>
        </div>
        <div className="flex items-center gap-2 shrink-0">
          {!compact && activeFilePath && (
            <span className="hidden md:inline truncate max-w-xs text-[11px] font-mono text-zinc-400">
              {activeFilePath}
            </span>
          )}
          <button
            type="button"
            onClick={handleClear}
            disabled={messages.length === 0 && !pending}
            className="flex items-center gap-1 rounded border border-zinc-700 bg-zinc-800 px-2 py-0.5 text-[11px] font-medium text-zinc-200 hover:bg-zinc-700 disabled:opacity-40 whitespace-nowrap"
          >
            <Trash2 className="h-3 w-3" aria-hidden="true" />
            Clear
          </button>
        </div>
      </div>

      <div className={`min-h-0 flex-1 overflow-y-auto py-3 space-y-3 ${compact ? 'px-3' : 'px-5'}`}>
        {messages.length === 0 ? (
          <div className="flex h-full items-center justify-center text-center">
            <p className="max-w-sm text-xs text-zinc-400">
              Send a message to interact with the active workspace. Use the top-right On button to start the engine.
            </p>
          </div>
        ) : (
          <div className="mx-auto max-w-3xl space-y-3">
            {messages.map((msg) => (
              <div
                key={msg.id}
                className={`rounded-lg border px-4 py-3 text-xs leading-relaxed ${
                  msg.role === 'user'
                    ? 'border-zinc-700 bg-[#22242a] text-zinc-100'
                    : 'border-zinc-800 bg-[#1f2024] text-zinc-200'
                }`}
              >
                <div className="mb-1 text-[11px] font-medium text-zinc-400">
                  {msg.role === 'user' ? 'You' : 'Local Engine'}
                </div>
                <div className="whitespace-pre-wrap break-words [overflow-wrap:anywhere]">{msg.text}</div>
              </div>
            ))}
          </div>
        )}
      </div>

      <form
        onSubmit={handleSubmit}
        className={`shrink-0 border-t border-zinc-800 bg-[#1f2024] py-2.5 ${compact ? 'px-3' : 'px-5'}`}
      >
        <div className="mx-auto flex max-w-3xl items-end gap-2">
          <div className="flex-1">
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
              className="w-full resize-none rounded-md border border-zinc-700 bg-[#18181b] px-3 py-2 text-xs text-zinc-100 placeholder:text-zinc-500 focus:border-blue-500 focus:outline-none"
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
