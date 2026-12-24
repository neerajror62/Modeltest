import type { HostSnapshot } from '../../host/bridge';

interface PluginsPanelProps {
  plugins: HostSnapshot['plugins'];
  onToggle: (id: string, enabled: boolean) => void;
}

export function PluginsPanel({ plugins, onToggle }: PluginsPanelProps) {
  return (
    <div className="space-y-5">
      <div className="border-b border-zinc-800 pb-3">
        <h1 className="text-xl font-semibold tracking-tight text-zinc-100" style={{ fontFamily: 'var(--font-display)' }}>
          Plugins
        </h1>
        <p className="mt-1 text-sm text-zinc-400">
          Verified extensions running under restricted permissions.
        </p>
      </div>

      <div className="space-y-3">
        {plugins.map((plugin) => (
          <section
            key={plugin.id}
            className="rounded-lg border border-zinc-800 bg-[#1f2024] p-4 flex flex-wrap items-center justify-between gap-4"
          >
            <div className="space-y-1 min-w-0">
              <div className="text-sm font-semibold text-zinc-100">
                {plugin.name}
                <span className="ml-2 font-mono text-xs font-normal text-zinc-400">
                  v{plugin.version}
                </span>
              </div>
              <div className="text-xs text-zinc-400">
                Permissions: <span className="font-mono text-zinc-300">{plugin.capabilities.join(', ')}</span>
              </div>
              <div className="text-[11px] text-zinc-500">
                Integrity verified
              </div>
            </div>

            <button
              type="button"
              onClick={() => onToggle(plugin.id, !plugin.enabled)}
              className={`rounded-md px-3 py-1.5 text-xs font-medium whitespace-nowrap shrink-0 transition-colors ${
                plugin.enabled
                  ? 'border border-zinc-600 bg-zinc-800 text-zinc-100 hover:bg-zinc-700'
                  : 'bg-blue-600 text-white hover:bg-blue-500'
              }`}
            >
              {plugin.enabled ? 'Disable' : 'Enable'}
            </button>
          </section>
        ))}
      </div>
    </div>
  );
}
