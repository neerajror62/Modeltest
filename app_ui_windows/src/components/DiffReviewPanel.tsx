import { RotateCcw, Download, FileDiff as FileDiffIcon } from 'lucide-react';
import { useState } from 'react';
import type { ExportManifest, FileDiff } from '../../host/bridge';

interface DiffReviewPanelProps {
  diffs: FileDiff[];
  onRollback: (relativePath: string) => Promise<void>;
  onOpenDiffTab: (relativePath: string) => void;
  onExport: () => Promise<ExportManifest | null>;
}

export function DiffReviewPanel({
  diffs,
  onRollback,
  onOpenDiffTab,
  onExport,
}: DiffReviewPanelProps) {
  const [selectedPath, setSelectedPath] = useState<string | null>(diffs[0]?.relative_path ?? null);
  const [exportManifest, setExportManifest] = useState<ExportManifest | null>(null);
  const [exporting, setExporting] = useState(false);

  const activeDiff =
    diffs.find((d) => d.relative_path === selectedPath) ?? diffs[0] ?? null;

  const handleExport = async () => {
    setExporting(true);
    try {
      const manifest = await onExport();
      if (manifest) setExportManifest(manifest);
    } finally {
      setExporting(false);
    }
  };

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-end justify-between gap-4 border-b border-zinc-800 pb-3">
        <div>
          <h1
            className="text-xl font-semibold tracking-tight text-zinc-100"
            style={{ fontFamily: 'var(--font-display)' }}
          >
            Diff Review &amp; Export
          </h1>
          <p className="mt-1 text-sm text-zinc-400">
            Inspect before/after edits, roll back to saved snapshots, or export a clean workspace bundle.
          </p>
        </div>
        <button
          type="button"
          onClick={handleExport}
          disabled={exporting}
          className="flex items-center gap-1.5 rounded-md bg-blue-600 px-3 py-2 text-xs font-medium text-white hover:bg-blue-500 disabled:opacity-60 transition-colors whitespace-nowrap shrink-0"
        >
          <Download className="h-3.5 w-3.5" aria-hidden="true" />
          {exporting ? 'Packaging...' : 'Export Workspace'}
        </button>
      </div>

      {diffs.length === 0 ? (
        <section className="rounded-lg border border-zinc-800 bg-[#1f2024] p-6 space-y-1.5">
          <h2 className="text-sm font-semibold text-zinc-100">No pending changes</h2>
          <p className="text-xs text-zinc-400">
            Open any file under <span className="font-mono text-zinc-300">local_paths/workspaces/</span> in the Explorer, edit it, and save to generate a backup snapshot and before/after diff here.
          </p>
        </section>
      ) : (
        <div className="grid grid-cols-1 lg:grid-cols-12 gap-4 items-start">
          <section className="lg:col-span-4 rounded-lg border border-zinc-800 bg-[#1f2024] p-3 space-y-2">
            <h2 className="px-1 text-xs font-semibold text-zinc-300">
              Modified Files ({diffs.length})
            </h2>
            <div className="divide-y divide-zinc-800">
              {diffs.map((diff) => {
                const isSelected = activeDiff?.relative_path === diff.relative_path;
                return (
                  <div
                    key={diff.relative_path}
                    className={`py-2 px-2 rounded-md transition-colors ${
                      isSelected ? 'bg-zinc-800/80' : 'hover:bg-zinc-800/40'
                    }`}
                  >
                    <button
                      type="button"
                      onClick={() => setSelectedPath(diff.relative_path)}
                      className="w-full text-left space-y-0.5"
                    >
                      <div className="truncate font-mono text-xs text-zinc-100">
                        {diff.relative_path.split('/').pop()}
                      </div>
                      <div className="text-[11px] font-mono tabular-nums text-zinc-400">
                        <span className="text-emerald-400">+{diff.additions}</span>
                        <span className="mx-1.5 text-zinc-600">·</span>
                        <span className="text-red-400">-{diff.deletions}</span>
                      </div>
                    </button>
                  </div>
                );
              })}
            </div>
          </section>

          {activeDiff && (
            <section className="lg:col-span-8 rounded-lg border border-zinc-800 bg-[#1f2024] overflow-hidden">
              <div className="flex flex-wrap items-center justify-between gap-2 border-b border-zinc-800 px-4 py-2.5">
                <div className="min-w-0">
                  <div className="truncate font-mono text-xs text-zinc-100">
                    {activeDiff.relative_path}
                  </div>
                  <div className="text-[11px] font-mono text-zinc-400 tabular-nums">
                    +{activeDiff.additions} / -{activeDiff.deletions}
                    <span className="mx-1.5 text-zinc-600">·</span>
                    Snapshot saved {activeDiff.created_at.slice(11, 19)}
                  </div>
                </div>
                <div className="flex items-center gap-2 shrink-0">
                  <button
                    type="button"
                    onClick={() => onOpenDiffTab(activeDiff.relative_path)}
                    className="flex items-center gap-1 rounded-md border border-zinc-700 bg-zinc-800 px-2.5 py-1.5 text-xs font-medium text-zinc-100 hover:bg-zinc-700 whitespace-nowrap"
                  >
                    <FileDiffIcon className="h-3.5 w-3.5" aria-hidden="true" />
                    Open Tab
                  </button>
                  <button
                    type="button"
                    onClick={() => void onRollback(activeDiff.relative_path)}
                    className="flex items-center gap-1 rounded-md border border-red-800/70 bg-red-950/50 px-2.5 py-1.5 text-xs font-medium text-red-200 hover:bg-red-900/60 whitespace-nowrap"
                  >
                    <RotateCcw className="h-3.5 w-3.5" aria-hidden="true" />
                    Rollback
                  </button>
                </div>
              </div>

              <div className="max-h-96 overflow-auto font-mono text-xs leading-5">
                <div className="min-w-max">
                  {activeDiff.lines.map((line, idx) => (
                    <div
                      key={`${idx}-${line.kind}`}
                      className={`flex gap-3 px-3 ${
                        line.kind === 'added'
                          ? 'bg-emerald-950/40 text-emerald-200'
                          : line.kind === 'removed'
                            ? 'bg-red-950/40 text-red-200'
                            : 'text-zinc-300'
                      }`}
                    >
                      <span className="w-8 shrink-0 select-none text-right text-zinc-500 tabular-nums">
                        {line.old_line ?? ''}
                      </span>
                      <span className="w-8 shrink-0 select-none text-right text-zinc-500 tabular-nums">
                        {line.new_line ?? ''}
                      </span>
                      <span className="w-3 shrink-0 select-none text-zinc-500">
                        {line.kind === 'added' ? '+' : line.kind === 'removed' ? '-' : ' '}
                      </span>
                      <span className="whitespace-pre pr-4">{line.text}</span>
                    </div>
                  ))}
                </div>
              </div>
            </section>
          )}
        </div>
      )}

      {exportManifest && (
        <section className="rounded-lg border border-zinc-800 bg-[#1f2024] p-4 space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h2 className="text-sm font-semibold text-zinc-100">
              Sanitized Export Package
            </h2>
            <div className="text-xs text-zinc-400 tabular-nums">
              {exportManifest.included_files.length} files included
              <span className="mx-1.5 text-zinc-600">·</span>
              {exportManifest.excluded_count} internal/restricted excluded
              <span className="mx-1.5 text-zinc-600">·</span>
              {exportManifest.redacted_entries} redactions
            </div>
          </div>
          <div className="max-h-48 overflow-auto border-t border-zinc-800 pt-2 font-mono text-[11px] space-y-1 text-zinc-300">
            {exportManifest.included_files.slice(0, 40).map((f) => (
              <div key={f.relative_path} className="flex items-center justify-between gap-4">
                <span className="truncate">{f.relative_path}</span>
                <span className="shrink-0 text-zinc-500 tabular-nums">
                  {f.bytes} B
                </span>
              </div>
            ))}
            {exportManifest.included_files.length > 40 && (
              <div className="text-zinc-500 pt-1">
                ...and {exportManifest.included_files.length - 40} more verified files.
              </div>
            )}
          </div>
        </section>
      )}
    </div>
  );
}

/** Compact batch review for the existing Chat column. */
export function BatchReview({
  paths, busy, canApply, onApply, onCancel,
}: {
  paths: string[];
  busy: boolean;
  canApply: boolean;
  onApply: () => void;
  onCancel: () => void;
}) {
  return (
    <section aria-label="Batch edit review" className="shrink-0 border-b border-zinc-800 p-3 text-xs">
      <h2 className="font-semibold text-zinc-100">Review batch edit</h2>
      <ul aria-label="Affected files" className="mt-2 max-h-28 overflow-y-auto text-zinc-300">
        {paths.map((path) => <li key={path} className="truncate">{path.split('/').at(-1)}</li>)}
      </ul>
      <div className="mt-3 flex flex-wrap gap-2">
        <button type="button" disabled={busy || !canApply} onClick={onApply}
          className="rounded bg-blue-600 px-2.5 py-1.5 text-white hover:bg-blue-500 disabled:opacity-50">
          Apply Batch
        </button>
        <button type="button" disabled={busy} onClick={onCancel}
          className="rounded border border-zinc-700 px-2.5 py-1.5 text-zinc-200 hover:bg-zinc-800 disabled:opacity-50">
          Cancel
        </button>
      </div>
    </section>
  );
}
