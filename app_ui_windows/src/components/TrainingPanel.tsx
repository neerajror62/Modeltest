import { useEffect, useRef, useState } from 'react';
import { Plus, RefreshCw, Search, Trash2, X } from 'lucide-react';
import {
  deduplicateWorkflowSteps,
  hostBridge,
  type RepoFileSnippet,
  type WebWorkflowEntry,
  type WebWorkflowStatus,
} from '../../host/bridge';

const STATUS_STYLE: Record<WebWorkflowStatus, string> = {
  idle: 'border-zinc-700 bg-zinc-800/80 text-zinc-300',
  fetching: 'border-sky-600/60 bg-sky-950/60 text-sky-200',
  researching: 'border-sky-600/60 bg-sky-950/60 text-sky-200',
  indexed: 'border-emerald-600/60 bg-emerald-950/60 text-emerald-200',
  blocked: 'border-rose-600/60 bg-rose-950/60 text-rose-200',
  offline: 'border-amber-600/60 bg-amber-950/60 text-amber-200',
  cors_blocked: 'border-amber-600/60 bg-amber-950/60 text-amber-200',
  rate_limited: 'border-orange-600/60 bg-orange-950/60 text-orange-200',
};

const STATUS_LABEL: Record<WebWorkflowStatus, string> = {
  idle: 'Idle',
  fetching: 'Fetching',
  researching: 'Researching',
  indexed: 'Indexed',
  blocked: 'Blocked',
  offline: 'Offline',
  cors_blocked: 'CORS blocked',
  rate_limited: 'Rate limited',
};

const OFFLINE_TOGGLE_NOTICE =
  'Turn on Internet for Training to fetch web links, or paste text below to index locally.';

const OFFLINE_RESEARCH_NOTICE =
  'Turn on Internet for Training to research topics online, or paste notes below to index locally.';

function sourceLabel(entry: WebWorkflowEntry): string {
  switch (entry.sourceMode) {
    case 'github_repo':
      return 'GitHub Repo';
    case 'multi_file':
      return 'Multi-file snippets';
    case 'topic_research':
      return 'Topic Research';
    case 'excerpt':
      return 'Pasted excerpt';
    default:
      return entry.host;
  }
}

const TRAINING_INTERNET_STORAGE_KEY = 'winengine_training_internet_enabled_v1';

export function TrainingPanel({
  open = true,
  onFeedback,
}: {
  open?: boolean;
  onFeedback: (message: string) => void;
}) {
  const [url, setUrl] = useState('');
  const [excerpt, setExcerpt] = useState('');
  const [showExcerpt, setShowExcerpt] = useState(false);

  // Multi-file code snippet fallback (builds RepoWorkflowSummary locally)
  const [snippets, setSnippets] = useState<RepoFileSnippet[]>([
    { path: 'src/main.rs', content: '' },
  ]);

  // Topic Research & Train box (directly below the Documentation URL input)
  const [topicQuery, setTopicQuery] = useState('');
  const [topicNotes, setTopicNotes] = useState('');
  const [showTopicNotes, setShowTopicNotes] = useState(false);
  const [researchStatus, setResearchStatus] = useState<WebWorkflowStatus>('idle');
  const [researchNotice, setResearchNotice] = useState<string | null>(null);
  const topicNotesRef = useRef<HTMLTextAreaElement>(null);

  function focusTopicNotesBox() {
    setShowTopicNotes(true);
    window.requestAnimationFrame(() => {
      window.setTimeout(() => {
        topicNotesRef.current?.scrollIntoView({ behavior: 'smooth', block: 'center' });
        topicNotesRef.current?.focus();
      }, 40);
    });
  }

  const [internetEnabled, setInternetEnabled] = useState<boolean>(() => {
    try {
      return typeof window !== 'undefined' &&
        window.localStorage.getItem(TRAINING_INTERNET_STORAGE_KEY) === 'true';
    } catch {
      return false;
    }
  });
  const [status, setStatus] = useState<WebWorkflowStatus>('idle');
  const [notice, setNotice] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [entries, setEntries] = useState<WebWorkflowEntry[]>([]);

  useEffect(() => {
    if (!open) return;
    let active = true;
    void hostBridge
      .getTrainingInternetEnabled()
      .then((enabled) => {
        if (active) setInternetEnabled(Boolean(enabled));
      })
      .catch(() => undefined);
    void hostBridge
      .listWebWorkflows()
      .then((list) => {
        if (active) setEntries(list);
      })
      .catch(() => undefined);
    return () => {
      active = false;
    };
  }, [open]);

  useEffect(() => {
    const onInternetChanged = (ev: Event) => {
      const detail = (ev as CustomEvent<boolean>).detail;
      if (typeof detail === 'boolean') {
        setInternetEnabled(detail);
      }
    };
    const onStorage = (ev: StorageEvent) => {
      if (ev.key === TRAINING_INTERNET_STORAGE_KEY) {
        setInternetEnabled(ev.newValue === 'true');
      }
    };
    window.addEventListener('winengine:training-internet-changed', onInternetChanged);
    window.addEventListener('storage', onStorage);
    return () => {
      window.removeEventListener('winengine:training-internet-changed', onInternetChanged);
      window.removeEventListener('storage', onStorage);
    };
  }, []);

  async function handleToggleInternet() {
    const next = !internetEnabled;
    setBusy(true);
    try {
      const saved = await hostBridge.setTrainingInternetEnabled(next);
      setInternetEnabled(Boolean(saved));
      if (!saved) {
        setNotice(OFFLINE_TOGGLE_NOTICE);
        setResearchNotice(OFFLINE_RESEARCH_NOTICE);
      } else {
        setNotice(null);
        setResearchNotice(null);
      }
    } catch {
      setNotice('Could not update the training internet setting.');
    } finally {
      setBusy(false);
    }
  }

  async function handleLearn(useExcerpt = false) {
    const trimmedUrl = url.trim();
    if (!trimmedUrl) {
      setStatus('blocked');
      setNotice('Enter an https:// documentation or GitHub repository URL first.');
      return;
    }

    if (!useExcerpt && !internetEnabled) {
      setStatus('offline');
      setNotice(OFFLINE_TOGGLE_NOTICE);
      setShowExcerpt(true);
      return;
    }

    setBusy(true);
    setStatus('fetching');
    setNotice(null);
    try {
      const reply = await hostBridge.learnWebWorkflow(
        trimmedUrl,
        useExcerpt ? excerpt.trim() : undefined,
      );
      if (typeof reply.trainingInternetEnabled === 'boolean') {
        setInternetEnabled(reply.trainingInternetEnabled);
      }
      setStatus(reply.status);
      setNotice(reply.message);
      setEntries(reply.entries);
      if (reply.status === 'indexed') {
        setUrl('');
        setExcerpt('');
        setShowExcerpt(false);
        onFeedback(reply.message);
      } else if (
        reply.status === 'offline' ||
        reply.status === 'cors_blocked' ||
        reply.status === 'rate_limited'
      ) {
        setShowExcerpt(true);
      }
    } catch {
      setStatus('cors_blocked');
      setNotice('Offline / CORS blocked. Paste a documentation excerpt or file snippets below to index locally.');
      setShowExcerpt(true);
    } finally {
      setBusy(false);
    }
  }

  async function handleIndexSnippets() {
    const trimmedUrl = url.trim() || 'https://github.com/local/snippets';
    const validSnippets = snippets
      .map((s) => ({ path: s.path.trim(), content: s.content }))
      .filter((s) => s.path.length > 0 && s.content.trim().length >= 4);
    if (validSnippets.length === 0) {
      setStatus('idle');
      setNotice('Add at least one file path and code snippet to index locally.');
      return;
    }

    setBusy(true);
    setStatus('fetching');
    setNotice(null);
    try {
      const reply = await hostBridge.learnRepoSnippets(trimmedUrl, validSnippets);
      if (typeof reply.trainingInternetEnabled === 'boolean') {
        setInternetEnabled(reply.trainingInternetEnabled);
      }
      setStatus(reply.status);
      setNotice(reply.message);
      setEntries(reply.entries);
      if (reply.status === 'indexed') {
        setSnippets([{ path: 'src/main.rs', content: '' }]);
        setUrl('');
        setShowExcerpt(false);
        onFeedback(reply.message);
      }
    } catch {
      setStatus('blocked');
      setNotice('Could not index the pasted file snippets locally.');
    } finally {
      setBusy(false);
    }
  }

  async function handleResearchTopic(useNotes = false) {
    const query = topicQuery.trim();
    if (query.length < 3) {
      setResearchStatus('blocked');
      setResearchNotice('Enter a topic to research (at least 3 characters).');
      return;
    }

    if (!useNotes && !internetEnabled) {
      setResearchStatus('offline');
      setResearchNotice(OFFLINE_RESEARCH_NOTICE);
      focusTopicNotesBox();
      return;
    }

    setBusy(true);
    setResearchStatus('researching');
    setResearchNotice(null);
    try {
      const reply = await hostBridge.researchWebTopic(
        query,
        useNotes ? topicNotes.trim() : undefined,
      );
      if (typeof reply.trainingInternetEnabled === 'boolean') {
        setInternetEnabled(reply.trainingInternetEnabled);
      }
      setResearchStatus(reply.status);
      setResearchNotice(reply.message);
      setEntries(reply.entries);
      if (reply.status === 'indexed') {
        setTopicQuery('');
        setTopicNotes('');
        setShowTopicNotes(false);
        onFeedback(reply.message);
      } else if (
        reply.status === 'offline' ||
        reply.status === 'cors_blocked' ||
        reply.status === 'rate_limited'
      ) {
        focusTopicNotesBox();
      }
    } catch {
      setResearchStatus('cors_blocked');
      setResearchNotice('CORS / preview network blocked. Paste notes below and click Index Research Notes Locally.');
      focusTopicNotesBox();
    } finally {
      setBusy(false);
    }
  }

  async function handleReindex(entry: WebWorkflowEntry) {
    if (!internetEnabled) {
      if (entry.sourceMode === 'topic_research') {
        setResearchStatus('offline');
        setResearchNotice(OFFLINE_RESEARCH_NOTICE);
        setTopicQuery(entry.topicQuery ?? entry.title);
        setShowTopicNotes(true);
      } else {
        setStatus('offline');
        setNotice(OFFLINE_TOGGLE_NOTICE);
        setUrl(entry.url);
        setShowExcerpt(true);
      }
      return;
    }
    setBusy(true);
    if (entry.sourceMode === 'topic_research') {
      setResearchStatus('researching');
      setResearchNotice(null);
      try {
        const reply = await hostBridge.researchWebTopic(entry.topicQuery ?? entry.title);
        if (typeof reply.trainingInternetEnabled === 'boolean') {
          setInternetEnabled(reply.trainingInternetEnabled);
        }
        setResearchStatus(reply.status);
        setResearchNotice(reply.message);
        setEntries(reply.entries);
        if (reply.status === 'indexed') {
          onFeedback(reply.message);
        } else if (
          reply.status === 'offline' ||
          reply.status === 'cors_blocked' ||
          reply.status === 'rate_limited'
        ) {
          setTopicQuery(entry.topicQuery ?? entry.title);
          focusTopicNotesBox();
        }
      } catch {
        setResearchStatus('cors_blocked');
        setResearchNotice('CORS / preview network blocked. Paste notes below and click Index Research Notes Locally.');
        setTopicQuery(entry.topicQuery ?? entry.title);
        focusTopicNotesBox();
      } finally {
        setBusy(false);
      }
      return;
    }

    setStatus('fetching');
    setNotice(null);
    try {
      const reply = await hostBridge.reindexWebWorkflow(entry.url);
      if (typeof reply.trainingInternetEnabled === 'boolean') {
        setInternetEnabled(reply.trainingInternetEnabled);
      }
      setStatus(reply.status);
      setNotice(reply.message);
      setEntries(reply.entries);
      if (reply.status === 'indexed') {
        onFeedback(reply.message);
      } else if (
        reply.status === 'offline' ||
        reply.status === 'cors_blocked' ||
        reply.status === 'rate_limited'
      ) {
        setUrl(entry.url);
        setShowExcerpt(true);
      }
    } catch {
      setStatus('cors_blocked');
      setNotice('Offline / CORS blocked. Paste a documentation excerpt or snippets to update this entry.');
      setUrl(entry.url);
      setShowExcerpt(true);
    } finally {
      setBusy(false);
    }
  }

  async function handleRemove(entryUrl: string) {
    setBusy(true);
    try {
      const reply = await hostBridge.removeWebWorkflow(entryUrl);
      if (typeof reply.trainingInternetEnabled === 'boolean') {
        setInternetEnabled(reply.trainingInternetEnabled);
      }
      setStatus(reply.entries.length > 0 ? 'indexed' : 'idle');
      setNotice(reply.message);
      setEntries(reply.entries);
      onFeedback(reply.message);
    } catch {
      setNotice('Could not remove this learned entry.');
    } finally {
      setBusy(false);
    }
  }

  const updateSnippet = (index: number, patch: Partial<RepoFileSnippet>) => {
    setSnippets((prev) => prev.map((item, i) => (i === index ? { ...item, ...patch } : item)));
  };

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-zinc-800 pb-3">
        <div>
          <h2 className="text-base font-semibold tracking-tight text-zinc-100">
            Training
          </h2>
          <p className="mt-0.5 text-xs text-zinc-400">
            Explicitly index public <span className="font-mono text-zinc-300">https://</span> docs, GitHub source code, and topic research into local workflow notes. Base model weights stay read-only.
          </p>
        </div>
        <span
          role="status"
          aria-live="polite"
          className={`shrink-0 rounded border px-2 py-0.5 text-[11px] font-medium ${
            internetEnabled
              ? 'border-emerald-600/60 bg-emerald-950/60 text-emerald-200'
              : 'border-amber-600/60 bg-amber-950/60 text-amber-200'
          }`}
        >
          {internetEnabled ? 'Online (HTTPS)' : 'Offline'}
        </span>
      </div>

      {/* Training-Only Internet Toggle (default OFF) */}
      <section className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-zinc-800 bg-[#1f2024] p-4">
        <div className="min-w-0 flex-1 space-y-1">
          <div className="flex flex-wrap items-center gap-2">
            <span className="text-xs font-semibold text-zinc-100">
              Internet for Training
            </span>
            <span
              className={`rounded border px-2 py-0.5 text-[10px] font-medium ${
                internetEnabled
                  ? 'border-emerald-600/60 bg-emerald-950/60 text-emerald-200'
                  : 'border-amber-600/60 bg-amber-950/60 text-amber-200'
              }`}
            >
              {internetEnabled ? 'Online (HTTPS)' : 'Offline'}
            </span>
          </div>
          <p className="text-[11px] text-zinc-400">
            Used only when you click Learn Workflow or Research &amp; Train. All trained data stays local.
          </p>
        </div>
        <button
          type="button"
          role="switch"
          aria-checked={internetEnabled}
          aria-label="Internet for Training"
          disabled={busy}
          onClick={() => void handleToggleInternet()}
          className={`relative inline-flex h-6 w-11 shrink-0 cursor-pointer items-center rounded-full border transition-colors focus:outline-none focus:ring-2 focus:ring-blue-500/60 disabled:opacity-50 ${
            internetEnabled
              ? 'border-emerald-500/70 bg-emerald-600'
              : 'border-zinc-600 bg-zinc-700'
          }`}
        >
          <span
            className={`inline-block h-4 w-4 transform rounded-full bg-white transition-transform ${
              internetEnabled ? 'translate-x-6' : 'translate-x-1'
            }`}
          />
        </button>
      </section>

      {/* Documentation / GitHub Repo URL Box */}
      <section className="space-y-3 rounded-lg border border-zinc-800 bg-[#1f2024] p-4">
        <div className="space-y-1.5">
          <label htmlFor="training-url-input" className="block text-xs font-medium text-zinc-300">
            Documentation or GitHub Repository URL
          </label>
          <div className="flex flex-wrap gap-2">
            <input
              id="training-url-input"
              type="url"
              inputMode="url"
              placeholder="https://github.com/owner/repo or https://developer.android.com/..."
              value={url}
              disabled={busy}
              onChange={(e) => setUrl(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter' && !busy && internetEnabled) {
                  e.preventDefault();
                  void handleLearn(false);
                }
              }}
              className="min-w-0 flex-1 rounded-md border border-zinc-700 bg-[#18181b] px-3 py-1.5 text-xs text-zinc-100 placeholder:text-zinc-500 focus:border-blue-500 focus:outline-none"
            />
            <button
              type="button"
              disabled={busy || !internetEnabled}
              title={internetEnabled ? 'Learn Workflow' : OFFLINE_TOGGLE_NOTICE}
              onClick={() => void handleLearn(false)}
              className="shrink-0 rounded-md bg-blue-600 px-3 py-1.5 text-xs font-medium text-white transition-colors hover:bg-blue-500 disabled:cursor-not-allowed disabled:opacity-50"
            >
              Learn Workflow
            </button>
          </div>
          {!internetEnabled ? (
            <p className="text-[11px] text-amber-200/90">
              {OFFLINE_TOGGLE_NOTICE}
            </p>
          ) : (
            <p className="text-[11px] text-zinc-500">
              Supports GitHub repos/trees/files, GitLab, Bitbucket, googlesource, Maven POMs, and HTTPS docs. Blocks localhost &amp; private IPs.
            </p>
          )}
        </div>

        {/* Research & Train Box (directly below the Documentation URL input) */}
        <div className="space-y-1.5 border-t border-zinc-800/90 pt-3">
          <div className="flex items-center justify-between gap-2">
            <label htmlFor="training-topic-input" className="block text-xs font-medium text-zinc-300">
              Research &amp; Train
            </label>
            <span
              role="status"
              aria-live="polite"
              className={`shrink-0 rounded border px-1.5 py-0.5 text-[10px] font-medium ${STATUS_STYLE[researchStatus] ?? STATUS_STYLE.idle}`}
            >
              {STATUS_LABEL[researchStatus] ?? STATUS_LABEL.idle}
            </span>
          </div>
          <div className="flex flex-wrap gap-2">
            <input
              id="training-topic-input"
              type="text"
              placeholder='Type a topic to research & train (e.g., "Kotlin JNI MediaCodec workflow")...'
              value={topicQuery}
              disabled={busy}
              onChange={(e) => setTopicQuery(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter' && !busy && internetEnabled) {
                  e.preventDefault();
                  void handleResearchTopic(false);
                }
              }}
              className="min-w-0 flex-1 rounded-md border border-zinc-700 bg-[#18181b] px-3 py-1.5 text-xs text-zinc-100 placeholder:text-zinc-500 focus:border-blue-500 focus:outline-none"
            />
            <button
              type="button"
              disabled={busy || !internetEnabled}
              title={internetEnabled ? 'Research & Train' : OFFLINE_RESEARCH_NOTICE}
              onClick={() => void handleResearchTopic(false)}
              className="inline-flex shrink-0 items-center gap-1.5 rounded-md border border-sky-600/60 bg-sky-700/80 px-3 py-1.5 text-xs font-medium text-white transition-colors hover:bg-sky-600 disabled:cursor-not-allowed disabled:opacity-50"
            >
              <Search className="h-3.5 w-3.5" aria-hidden="true" />
              Research &amp; Train
            </button>
          </div>
          {!internetEnabled && (
            <p className="text-[11px] text-amber-200/90">
              {OFFLINE_RESEARCH_NOTICE}
            </p>
          )}
          {researchNotice && (
            <div
              role="status"
              className="whitespace-pre-line rounded-md border border-zinc-700/80 bg-[#18181b] px-3 py-2 text-xs text-zinc-200"
            >
              {researchNotice}
            </div>
          )}
          <div className="pt-0.5">
            <button
              type="button"
              onClick={() => setShowTopicNotes((prev) => !prev)}
              className="text-[11px] font-medium text-zinc-400 underline-offset-2 hover:text-zinc-200 hover:underline"
            >
              {showTopicNotes
                ? 'Hide pasted research notes'
                : 'Paste search results / notes locally (offline / CORS fallback)'}
            </button>
            {showTopicNotes && (
              <div className="mt-2 space-y-2">
                <textarea
                  ref={topicNotesRef}
                  aria-label="Research notes"
                  rows={3}
                  placeholder="Paste search snippets, API names, or workflow steps for this topic..."
                  value={topicNotes}
                  disabled={busy}
                  onChange={(e) => setTopicNotes(e.target.value)}
                  className="w-full rounded-md border border-zinc-700 bg-[#18181b] px-3 py-2 text-xs text-zinc-100 placeholder:text-zinc-500 focus:border-blue-500 focus:outline-none"
                />
                <button
                  type="button"
                  disabled={busy || topicQuery.trim().length < 3 || topicNotes.trim().length < 12}
                  onClick={() => void handleResearchTopic(true)}
                  className="rounded-md border border-zinc-600 bg-zinc-800 px-3 py-1.5 text-xs font-medium text-zinc-100 hover:bg-zinc-700 disabled:opacity-50"
                >
                  Index Research Notes Locally
                </button>
              </div>
            )}
          </div>
        </div>

        {notice && (
          <div
            role="status"
            className="rounded-md border border-zinc-700/80 bg-[#18181b] px-3 py-2 text-xs text-zinc-200"
          >
            {notice}
          </div>
        )}

        {/* Offline / CORS Fallback: Single Doc Excerpt OR Multi-File Code Snippets */}
        <div className="space-y-2 border-t border-zinc-800/70 pt-2">
          <button
            type="button"
            onClick={() => setShowExcerpt((prev) => !prev)}
            className="text-xs font-medium text-zinc-400 underline-offset-2 hover:text-zinc-200 hover:underline"
          >
            {showExcerpt
              ? 'Hide offline paste fallback'
              : 'Paste doc excerpt or multiple code files (offline / CORS fallback)'}
          </button>
          {showExcerpt && (
            <div className="space-y-3 rounded-md border border-zinc-800 bg-[#18181b]/60 p-3">
              <div className="space-y-1.5">
                <div className="text-[11px] font-medium text-zinc-300">Single doc excerpt</div>
                <textarea
                  aria-label="Documentation excerpt"
                  rows={3}
                  placeholder="Paste headings, API names, or workflow steps from the page..."
                  value={excerpt}
                  disabled={busy}
                  onChange={(e) => setExcerpt(e.target.value)}
                  className="w-full rounded-md border border-zinc-700 bg-[#18181b] px-3 py-2 text-xs text-zinc-100 placeholder:text-zinc-500 focus:border-blue-500 focus:outline-none"
                />
                <button
                  type="button"
                  disabled={busy || excerpt.trim().length < 12}
                  onClick={() => void handleLearn(true)}
                  className="rounded-md border border-zinc-600 bg-zinc-800 px-3 py-1.5 text-xs font-medium text-zinc-100 hover:bg-zinc-700 disabled:opacity-50"
                >
                  Index Excerpt Locally
                </button>
              </div>

              <div className="space-y-2 border-t border-zinc-800 pt-2.5">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-[11px] font-medium text-zinc-300">
                    Multi-file repo snippets (builds RepoWorkflowSummary)
                  </span>
                  <button
                    type="button"
                    disabled={busy || snippets.length >= 12}
                    onClick={() => setSnippets((prev) => [...prev, { path: '', content: '' }])}
                    className="inline-flex items-center gap-1 rounded border border-zinc-700 bg-zinc-800 px-2 py-0.5 text-[10px] text-zinc-200 hover:bg-zinc-700 disabled:opacity-50"
                  >
                    <Plus className="h-3 w-3" aria-hidden="true" />
                    Add File
                  </button>
                </div>
                {snippets.map((snippet, idx) => (
                  <div key={idx} className="space-y-1.5 rounded border border-zinc-800 bg-[#141417] p-2">
                    <div className="flex items-center gap-2">
                      <input
                        type="text"
                        aria-label={`Snippet file path ${idx + 1}`}
                        placeholder="crates/codecs/src/lib.rs"
                        value={snippet.path}
                        disabled={busy}
                        onChange={(e) => updateSnippet(idx, { path: e.target.value })}
                        className="min-w-0 flex-1 rounded border border-zinc-700 bg-[#18181b] px-2 py-1 font-mono text-[11px] text-zinc-100 placeholder:text-zinc-500 focus:border-blue-500 focus:outline-none"
                      />
                      {snippets.length > 1 && (
                        <button
                          type="button"
                          aria-label={`Remove snippet ${idx + 1}`}
                          onClick={() => setSnippets((prev) => prev.filter((_, i) => i !== idx))}
                          className="rounded border border-zinc-700 p-1 text-zinc-400 hover:bg-zinc-800 hover:text-rose-200"
                        >
                          <X className="h-3 w-3" aria-hidden="true" />
                        </button>
                      )}
                    </div>
                    <textarea
                      aria-label={`Snippet code ${idx + 1}`}
                      rows={3}
                      placeholder="Paste code from this file..."
                      value={snippet.content}
                      disabled={busy}
                      onChange={(e) => updateSnippet(idx, { content: e.target.value })}
                      className="w-full rounded border border-zinc-700 bg-[#18181b] px-2 py-1.5 font-mono text-[11px] text-zinc-100 placeholder:text-zinc-500 focus:border-blue-500 focus:outline-none"
                    />
                  </div>
                ))}
                <button
                  type="button"
                  disabled={busy || !snippets.some((s) => s.path.trim() && s.content.trim().length >= 4)}
                  onClick={() => void handleIndexSnippets()}
                  className="rounded-md border border-zinc-600 bg-zinc-800 px-3 py-1.5 text-xs font-medium text-zinc-100 hover:bg-zinc-700 disabled:opacity-50"
                >
                  Build Repo Workflow Locally
                </button>
              </div>
            </div>
          )}
        </div>
      </section>

      <div className="space-y-2">
        <div className="text-xs font-medium text-zinc-400">
          Learned Workflows &amp; Research ({entries.length})
        </div>
        {entries.length === 0 ? (
          <div className="rounded-lg border border-dashed border-zinc-800 px-4 py-3 text-xs text-zinc-500">
            No workflow links or research notes indexed yet.
          </div>
        ) : (
          entries.map((entry) => (
            <section
              key={entry.id}
              className="space-y-2 rounded-lg border border-zinc-800 bg-[#1f2024] p-3"
            >
              <div className="flex flex-wrap items-start justify-between gap-2">
                <div className="min-w-0 flex-1 space-y-0.5">
                  <div className="truncate text-xs font-semibold text-zinc-100">
                    {entry.title}
                  </div>
                  <div className="truncate font-mono text-[11px] text-zinc-400">
                    {entry.sourceMode === 'topic_research'
                      ? entry.topicQuery ?? entry.title
                      : entry.url}
                  </div>
                </div>
                <div className="flex shrink-0 items-center gap-1.5">
                  <button
                    type="button"
                    disabled={busy}
                    title={internetEnabled ? 'Re-index' : OFFLINE_TOGGLE_NOTICE}
                    aria-label={`Re-index ${entry.title}`}
                    onClick={() => void handleReindex(entry)}
                    className="inline-flex items-center gap-1 rounded border border-zinc-700 bg-zinc-800 px-2 py-1 text-[11px] text-zinc-200 hover:bg-zinc-700 disabled:opacity-50"
                  >
                    <RefreshCw className="h-3 w-3" aria-hidden="true" />
                    Re-index
                  </button>
                  <button
                    type="button"
                    disabled={busy}
                    title="Remove"
                    aria-label={`Remove ${entry.title}`}
                    onClick={() => void handleRemove(entry.url)}
                    className="inline-flex items-center gap-1 rounded border border-zinc-700 bg-zinc-800 px-2 py-1 text-[11px] text-rose-200 hover:bg-rose-950/60 disabled:opacity-50"
                  >
                    <Trash2 className="h-3 w-3" aria-hidden="true" />
                    Remove
                  </button>
                </div>
              </div>
              <p className="line-clamp-2 text-[11px] text-zinc-400">
                {entry.summary}
              </p>
              {entry.repoWorkflow && (
                <div className="space-y-1 rounded border border-zinc-800/90 bg-[#18181b]/70 px-2.5 py-2 text-[10px] text-zinc-300">
                  {entry.repoWorkflow.purpose && (
                    <div>
                      <span className="font-semibold text-zinc-200">Purpose:</span>{' '}
                      <span className="text-zinc-400">{entry.repoWorkflow.purpose}</span>
                    </div>
                  )}
                  {((entry.repoWorkflow.entrypoints?.length ?? 0) > 0 ||
                    (entry.repoWorkflow.workspaceModules?.length ?? 0) > 0) && (
                    <div className="truncate">
                      <span className="font-semibold text-zinc-200">Entry Point &amp; Modules:</span>{' '}
                      <span className="text-zinc-400">
                        {[
                          entry.repoWorkflow.entrypoints?.slice(0, 2).join(', '),
                          entry.repoWorkflow.workspaceModules?.slice(0, 4).join(', '),
                        ]
                          .filter(Boolean)
                          .join(' · ')}
                      </span>
                    </div>
                  )}
                  {(() => {
                    const rawFlow =
                      (entry.repoWorkflow.executionFlow?.length ?? 0) > 0
                        ? entry.repoWorkflow.executionFlow!
                        : entry.repoWorkflow.pipelineStages;
                    const cleanFlow = deduplicateWorkflowSteps(rawFlow, {
                      excludePurpose: entry.repoWorkflow.purpose,
                      maxSteps: 6,
                    });
                    if (cleanFlow.length === 0) return null;
                    return (
                      <div>
                        <span className="font-semibold text-zinc-200">How it works:</span>{' '}
                        <span className="text-zinc-400">{cleanFlow.join(' -> ')}</span>
                      </div>
                    );
                  })()}
                  {(entry.repoWorkflow.dependencyEdges?.length ?? 0) > 0 && (
                    <div className="truncate text-zinc-500">
                      Edges: {entry.repoWorkflow.dependencyEdges.slice(0, 2).join('; ')}
                    </div>
                  )}
                </div>
              )}
              <div className="flex flex-wrap items-center gap-2 text-[10px] text-zinc-500">
                <span>Source: {sourceLabel(entry)}</span>
                {entry.repoWorkflow && (entry.repoWorkflow.filesAnalyzed ?? 0) > 0 && (
                  <span>· {entry.repoWorkflow.filesAnalyzed} files analyzed</span>
                )}
                {(entry.headings?.length ?? 0) > 0 && (
                  <span>· {entry.headings.length} headings</span>
                )}
                {(entry.workflowSteps?.length ?? 0) > 0 && (
                  <span>· {entry.workflowSteps.length} steps</span>
                )}
                {(entry.apiTerms?.length ?? 0) > 0 && (
                  <span>· {entry.apiTerms.slice(0, 3).join(', ')}</span>
                )}
              </div>
            </section>
          ))
        )}
      </div>
    </div>
  );
}
