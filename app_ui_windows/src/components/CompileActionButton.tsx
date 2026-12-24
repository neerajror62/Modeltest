import { useEffect, useRef, useState } from 'react';
import {
  AlertCircle,
  AlertTriangle,
  CheckCircle2,
  Hammer,
  RefreshCw,
  X,
} from 'lucide-react';
import type { ProjectDiagnostic, ProjectScanReport } from '../../host/bridge';

interface CompileActionButtonProps {
  onScan: () => Promise<ProjectScanReport>;
  onSelectDiagnostic: (diagnostic: ProjectDiagnostic) => void;
}

export function CompileActionButton({
  onScan,
  onSelectDiagnostic,
}: CompileActionButtonProps) {
  const [open, setOpen] = useState(false);
  const [scanning, setScanning] = useState(false);
  const [report, setReport] = useState<ProjectScanReport | null>(null);
  const [scanError, setScanError] = useState<string | null>(null);
  const dialogRef = useRef<HTMLDialogElement>(null);

  useEffect(() => {
    const dialog = dialogRef.current;
    if (open && !dialog?.open) dialog?.showModal();
    if (!open && dialog?.open) dialog.close();
  }, [open]);

  const runScan = async () => {
    if (scanning) return;
    setOpen(true);
    setScanning(true);
    setScanError(null);
    try {
      const next = await onScan();
      setReport(next);
    } catch (err) {
      setScanError(
        err instanceof Error && err.message
          ? err.message
          : 'Could not complete the project scan.',
      );
    } finally {
      setScanning(false);
    }
  };

  const totalIssues = report ? report.errors.length + report.unresolved.length : 0;

  return (
    <>
      <button
        type="button"
        aria-label="Compile and scan project for errors"
        aria-haspopup="dialog"
        aria-expanded={open}
        title="Compile Project (Scan for errors & unresolved references)"
        disabled={scanning}
        onClick={() => void runScan()}
        className="flex shrink-0 items-center gap-1.5 rounded border border-zinc-700/80 bg-[#18181b] px-2.5 py-1.5 text-[11px] font-medium text-zinc-200 transition-colors hover:border-emerald-500/60 hover:bg-zinc-800 hover:text-emerald-300 disabled:opacity-50 whitespace-nowrap"
      >
        <Hammer
          className={`h-3.5 w-3.5 ${scanning ? 'animate-pulse text-emerald-400' : 'text-emerald-400'}`}
          aria-hidden="true"
        />
        <span>{scanning ? 'Scanning…' : 'Compile'}</span>
        {report && totalIssues > 0 && (
          <span
            className={`ml-0.5 rounded px-1.5 py-0.2 text-[10px] font-semibold tabular-nums ${
              report.errors.length > 0
                ? 'bg-red-950/80 text-red-300 border border-red-800/70'
                : 'bg-amber-950/80 text-amber-300 border border-amber-800/70'
            }`}
          >
            {totalIssues}
          </span>
        )}
      </button>

      <dialog
        ref={dialogRef}
        onClose={() => setOpen(false)}
        aria-label="Problems and Unresolved References"
        className="fixed inset-0 m-auto max-h-[82dvh] w-[min(92vw,52rem)] overflow-hidden rounded-lg border border-zinc-700 bg-[#18181b] p-0 text-zinc-100 backdrop:bg-black/60"
      >
        <div className="flex flex-col max-h-[82dvh]">
          <div className="flex shrink-0 items-center justify-between gap-3 border-b border-zinc-800 bg-[#1f2024] px-5 py-3">
            <div className="min-w-0">
              <h2 className="text-sm font-semibold text-zinc-100">
                Problems &amp; Unresolved
              </h2>
              {report && !scanning && (
                <p className="text-[11px] text-zinc-400">
                  {report.scannedFiles} file{report.scannedFiles === 1 ? '' : 's'} checked ·{' '}
                  {report.errors.length} error{report.errors.length === 1 ? '' : 's'} ·{' '}
                  {report.unresolved.length} unresolved
                </p>
              )}
            </div>
            <div className="flex items-center gap-2 shrink-0">
              <button
                type="button"
                disabled={scanning}
                onClick={() => void runScan()}
                className="flex items-center gap-1.5 rounded border border-zinc-700 bg-zinc-800 px-2.5 py-1 text-[11px] font-medium text-zinc-200 hover:bg-zinc-700 disabled:opacity-40"
              >
                <RefreshCw
                  className={`h-3 w-3 ${scanning ? 'animate-spin' : ''}`}
                  aria-hidden="true"
                />
                Re-scan
              </button>
              <button
                type="button"
                aria-label="Close Problems"
                onClick={() => setOpen(false)}
                className="rounded p-1 text-zinc-400 hover:bg-zinc-800 hover:text-zinc-100"
              >
                <X className="h-4 w-4" aria-hidden="true" />
              </button>
            </div>
          </div>

          <div className="min-h-0 flex-1 overflow-y-auto p-5 space-y-5">
            {scanning && (
              <div className="py-10 text-center text-xs text-zinc-400">
                Scanning allowed project files for syntax errors and unresolved references…
              </div>
            )}

            {!scanning && scanError && (
              <div className="rounded-md border border-red-800/70 bg-red-950/40 px-4 py-3 text-xs text-red-200">
                {scanError}
              </div>
            )}

            {!scanning && !scanError && report && totalIssues === 0 && (
              <div className="flex flex-col items-center justify-center py-10 text-center space-y-2">
                <CheckCircle2 className="h-8 w-8 text-emerald-400" aria-hidden="true" />
                <p className="text-sm font-medium text-zinc-100">
                  No errors or unresolved references found
                </p>
                <p className="text-xs text-zinc-400">
                  Checked {report.scannedFiles} visible project file
                  {report.scannedFiles === 1 ? '' : 's'}.
                </p>
              </div>
            )}

            {!scanning && !scanError && report && report.errors.length > 0 && (
              <section aria-label="Errors" className="space-y-2">
                <div className="flex items-center gap-2 text-xs font-semibold text-red-300">
                  <AlertCircle className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
                  <span>Errors ({report.errors.length})</span>
                </div>
                <ul className="divide-y divide-zinc-800/80 rounded-md border border-zinc-800 bg-[#1c1d21]">
                  {report.errors.map((item, idx) => (
                    <li key={`err-${item.filePath}-${item.line}-${idx}`}>
                      <button
                        type="button"
                        onClick={() => {
                          setOpen(false);
                          onSelectDiagnostic(item);
                        }}
                        className="flex w-full items-start justify-between gap-3 px-3.5 py-2.5 text-left text-xs transition-colors hover:bg-zinc-800/70"
                      >
                        <div className="min-w-0 flex-1 space-y-0.5">
                          <div className="font-mono text-[11px] text-red-300 truncate">
                            {item.filePath}
                            <span className="text-zinc-500">:{item.line}</span>
                          </div>
                          <div className="text-zinc-200 break-words">{item.reason}</div>
                        </div>
                        <span className="shrink-0 text-[11px] text-zinc-500 tabular-nums">
                          Line {item.line}
                        </span>
                      </button>
                    </li>
                  ))}
                </ul>
              </section>
            )}

            {!scanning && !scanError && report && report.unresolved.length > 0 && (
              <section aria-label="Unresolved" className="space-y-2">
                <div className="flex items-center gap-2 text-xs font-semibold text-amber-300">
                  <AlertTriangle className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
                  <span>Unresolved ({report.unresolved.length})</span>
                </div>
                <ul className="divide-y divide-zinc-800/80 rounded-md border border-zinc-800 bg-[#1c1d21]">
                  {report.unresolved.map((item, idx) => (
                    <li key={`unres-${item.filePath}-${item.line}-${idx}`}>
                      <button
                        type="button"
                        onClick={() => {
                          setOpen(false);
                          onSelectDiagnostic(item);
                        }}
                        className="flex w-full items-start justify-between gap-3 px-3.5 py-2.5 text-left text-xs transition-colors hover:bg-zinc-800/70"
                      >
                        <div className="min-w-0 flex-1 space-y-0.5">
                          <div className="font-mono text-[11px] text-amber-300 truncate">
                            {item.filePath}
                            <span className="text-zinc-500">:{item.line}</span>
                          </div>
                          <div className="text-zinc-200 break-words">{item.reason}</div>
                        </div>
                        <span className="shrink-0 text-[11px] text-zinc-500 tabular-nums">
                          Line {item.line}
                        </span>
                      </button>
                    </li>
                  ))}
                </ul>
              </section>
            )}
          </div>
        </div>
      </dialog>
    </>
  );
}
