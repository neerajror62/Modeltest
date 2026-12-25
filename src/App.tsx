import { Component, type ErrorInfo, type ReactNode } from 'react';
import { App as WinEngineApp } from '../app_ui_windows/src/App';

class WorkbenchErrorBoundary extends Component<
  { children: ReactNode },
  { hasError: boolean }
> {
  state = { hasError: false };

  static getDerivedStateFromError(): { hasError: boolean } {
    return { hasError: true };
  }

  componentDidCatch(_error: Error, _info: ErrorInfo) {
    // Keep error handling quiet inside the UI.
  }

  render() {
    if (this.state.hasError) {
      return (
        <div className="flex h-dvh items-center justify-center bg-[#18181b] p-6 text-zinc-200">
          <div className="max-w-sm space-y-3 rounded-lg border border-zinc-800 bg-[#1f2024] p-5 text-center">
            <h1 className="text-sm font-semibold text-zinc-100">
              Preview could not render
            </h1>
            <p className="text-xs text-zinc-400">
              Something went wrong while loading the workbench. Reload to try again.
            </p>
            <button
              type="button"
              onClick={() => window.location.reload()}
              className="rounded-md bg-blue-600 px-3 py-1.5 text-xs font-medium text-white hover:bg-blue-500"
            >
              Reload
            </button>
          </div>
        </div>
      );
    }
    return this.props.children;
  }
}

export default function App() {
  return (
    <WorkbenchErrorBoundary>
      <WinEngineApp />
    </WorkbenchErrorBoundary>
  );
}
