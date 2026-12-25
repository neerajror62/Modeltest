import { useEffect, useRef, useState } from 'react';
import { X } from 'lucide-react';
import { hostBridge, type HostSnapshot } from '../../host/bridge';
import { RamGovernorPanel } from './RamGovernorPanel';
import { RestrictedAreaPanel } from './RestrictedAreaPanel';
import { WorkspaceSwitcher } from './WorkspaceSwitcher';
import { PluginsPanel } from './PluginsPanel';
import { TrainingPanel } from './TrainingPanel';
import { SelfImprovementPanel } from './SelfImprovementPanel';

export function SettingsDrawer({ open, onClose, snapshot, onUpdate, onFeedback, onSwitch }: {
  open: boolean;
  onClose: () => void;
  snapshot: HostSnapshot;
  onUpdate: (snapshot: HostSnapshot, refreshFiles?: boolean) => void;
  onFeedback: (message: string) => void;
  onSwitch: () => void;
}) {
  const drawer = useRef<HTMLDialogElement>(null);
  const [animState, setAnimState] = useState<'open' | 'closing'>('open');

  useEffect(() => {
    const dialog = drawer.current;
    if (!dialog) return;
    if (open) {
      setAnimState('open');
      if (!dialog.open) dialog.showModal();
      return;
    }
    if (!dialog.open) return;
    setAnimState('closing');
    const timer = window.setTimeout(() => {
      if (drawer.current?.open) drawer.current.close();
    }, 200);
    return () => window.clearTimeout(timer);
  }, [open]);

  async function apply(
    request: Promise<{ ok: boolean; snapshot: HostSnapshot }>,
    message: string,
    refreshFiles = false,
    switched = false,
  ) {
    try {
      const response = await request;
      if (response.ok) {
        if (switched) onSwitch();
        onUpdate(response.snapshot, refreshFiles);
      }
      onFeedback(response.ok ? message : 'The setting could not be updated.');
    } catch {
      onFeedback('The setting could not be updated.');
    }
  }

  return (
    <dialog
      ref={drawer}
      data-state={animState}
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
      onClose={() => {
        if (open) onClose();
      }}
      onClick={(e) => {
        if (e.target === drawer.current) onClose();
      }}
      aria-labelledby="settings-title"
      className="settings-drawer-dialog fixed inset-y-0 left-auto right-0 m-0 h-dvh max-h-none w-full max-w-xl overflow-y-auto border-l border-zinc-700 bg-[#18181b] p-0 text-zinc-100 backdrop:bg-black/55"
    >
      <header className="sticky top-0 z-10 flex items-center justify-between border-b border-zinc-800 bg-[#1f2024] px-5 py-3">
        <h1 id="settings-title" className="text-sm font-semibold">Settings</h1>
        <button type="button" autoFocus aria-label="Close Settings" onClick={onClose} className="rounded p-1 hover:bg-zinc-800">
          <X className="h-4 w-4" aria-hidden="true" />
        </button>
      </header>
      <div className="space-y-4 p-5">
        <RamGovernorPanel key={snapshot.max_ram_mb} snapshot={snapshot}
          onUpdateCap={(mb) => void apply(hostBridge.setMaxRam(mb), 'Max RAM updated.')} />
        <RestrictedAreaPanel paths={snapshot.restricted_paths}
          onAdd={(entry) => void apply(hostBridge.addRestrictedPath(entry), 'Restricted path added.', true)}
          onRemove={(entry) => void apply(hostBridge.removeRestrictedPath(entry), 'Restricted path removed.', true)}
          onProbe={async (entry) => {
            try {
              return (await hostBridge.probePath(entry)).allowed ? 'Allowed' : 'Blocked';
            } catch {
              return 'Could not check this path.';
            }
          }} />
        <WorkspaceSwitcher snapshot={snapshot}
          onCreate={(id, name, platform, lang) => void apply(hostBridge.createWorkspace(id, name, platform, lang), 'Workspace created.', true)}
          onSwitch={(id) => void apply(hostBridge.switchWorkspace(id), 'Workspace switched.', true, true)}
          onPromote={(id, lang) => void apply(hostBridge.promoteWorkspaceCache(id, lang, true), 'Workspace reference updated.')} />
        <PluginsPanel plugins={snapshot.plugins}
          onToggle={(id, enabled) => void apply(hostBridge.togglePlugin(id, enabled), 'Plugin updated.')} />
        <TrainingPanel open={open} onFeedback={onFeedback} />
        <SelfImprovementPanel open={open} engineState={snapshot.engine_state} onFeedback={onFeedback} />
      </div>
    </dialog>
  );
}
