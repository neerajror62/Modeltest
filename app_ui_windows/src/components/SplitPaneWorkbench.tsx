import { useEffect, useRef, useState, type ReactNode } from 'react';

const MIN_LEFT_PX = 160;
const MIN_MIDDLE_PX = 240;
const MIN_RIGHT_PX = 220;
const SPLITTER_TOTAL_PX = 12;

interface SplitPaneWorkbenchProps {
  left: ReactNode;
  middle: ReactNode;
  right: ReactNode;
}

export function SplitPaneWorkbench({ left, middle, right }: SplitPaneWorkbenchProps) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const [leftWidth, setLeftWidth] = useState(200);
  const [rightWidth, setRightWidth] = useState(280);
  const [dragging, setDragging] = useState<'left' | 'right' | null>(null);
  const widthsRef = useRef({ left: 200, right: 280 });
  widthsRef.current = { left: leftWidth, right: rightWidth };

  const dragMeta = useRef<{
    side: 'left' | 'right';
    startX: number;
    startWidth: number;
    otherWidth: number;
    containerWidth: number;
  } | null>(null);

  useEffect(() => {
    const el = containerRef.current;
    if (!el || typeof ResizeObserver === 'undefined') return;
    const clampToContainer = (rawWidth: number) => {
      const effective = Math.max(
        rawWidth,
        MIN_LEFT_PX + MIN_MIDDLE_PX + MIN_RIGHT_PX + SPLITTER_TOTAL_PX,
      );
      const { left: curLeft, right: curRight } = widthsRef.current;
      const availableSideBudget = Math.max(
        MIN_LEFT_PX + MIN_RIGHT_PX,
        effective - MIN_MIDDLE_PX - SPLITTER_TOTAL_PX,
      );
      let nextLeft = Math.max(MIN_LEFT_PX, curLeft);
      let nextRight = Math.max(MIN_RIGHT_PX, curRight);
      if (nextLeft + nextRight > availableSideBudget) {
        const overflow = nextLeft + nextRight - availableSideBudget;
        const rightShrink = Math.min(overflow, nextRight - MIN_RIGHT_PX);
        nextRight -= rightShrink;
        const remainingOverflow = overflow - rightShrink;
        nextLeft = Math.max(MIN_LEFT_PX, nextLeft - remainingOverflow);
      }
      if (nextLeft !== curLeft) setLeftWidth(nextLeft);
      if (nextRight !== curRight) setRightWidth(nextRight);
    };

    clampToContainer(el.clientWidth);
    const observer = new ResizeObserver((entries) => {
      const width = entries[0]?.contentRect.width ?? el.clientWidth;
      clampToContainer(width);
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    if (!dragging) return;
    let rafId: number | null = null;
    let pendingClientX = 0;

    const applyResize = () => {
      rafId = null;
      const meta = dragMeta.current;
      if (!meta) return;
      const effectiveWidth = Math.max(
        meta.containerWidth,
        MIN_LEFT_PX + MIN_MIDDLE_PX + MIN_RIGHT_PX + SPLITTER_TOTAL_PX,
      );
      const delta = pendingClientX - meta.startX;

      if (meta.side === 'left') {
        const maxLeft = Math.max(
          MIN_LEFT_PX,
          effectiveWidth - meta.otherWidth - MIN_MIDDLE_PX - SPLITTER_TOTAL_PX,
        );
        setLeftWidth(Math.round(Math.max(MIN_LEFT_PX, Math.min(maxLeft, meta.startWidth + delta))));
      } else {
        const maxRight = Math.max(
          MIN_RIGHT_PX,
          effectiveWidth - meta.otherWidth - MIN_MIDDLE_PX - SPLITTER_TOTAL_PX,
        );
        setRightWidth(Math.round(Math.max(MIN_RIGHT_PX, Math.min(maxRight, meta.startWidth - delta))));
      }
    };

    const handleMove = (event: PointerEvent) => {
      pendingClientX = event.clientX;
      if (rafId === null) {
        rafId = window.requestAnimationFrame(applyResize);
      }
    };

    const handleUp = () => {
      if (rafId !== null) {
        window.cancelAnimationFrame(rafId);
        rafId = null;
      }
      dragMeta.current = null;
      setDragging(null);
    };

    window.addEventListener('pointermove', handleMove, { passive: true });
    window.addEventListener('pointerup', handleUp);
    window.addEventListener('pointercancel', handleUp);
    return () => {
      if (rafId !== null) {
        window.cancelAnimationFrame(rafId);
      }
      window.removeEventListener('pointermove', handleMove);
      window.removeEventListener('pointerup', handleUp);
      window.removeEventListener('pointercancel', handleUp);
    };
  }, [dragging]);

  const startDrag = (side: 'left' | 'right', clientX: number) => {
    const containerWidth = containerRef.current?.clientWidth ?? 1024;
    dragMeta.current = {
      side,
      startX: clientX,
      startWidth: side === 'left' ? leftWidth : rightWidth,
      otherWidth: side === 'left' ? rightWidth : leftWidth,
      containerWidth,
    };
    setDragging(side);
  };

  const stepResize = (side: 'left' | 'right', delta: number) => {
    const containerWidth = containerRef.current?.clientWidth ?? 1024;
    const effective = Math.max(
      containerWidth,
      MIN_LEFT_PX + MIN_MIDDLE_PX + MIN_RIGHT_PX + SPLITTER_TOTAL_PX,
    );
    if (side === 'left') {
      const maxLeft = Math.max(MIN_LEFT_PX, effective - rightWidth - MIN_MIDDLE_PX - SPLITTER_TOTAL_PX);
      setLeftWidth((cur) => Math.max(MIN_LEFT_PX, Math.min(maxLeft, cur + delta)));
    } else {
      const maxRight = Math.max(MIN_RIGHT_PX, effective - leftWidth - MIN_MIDDLE_PX - SPLITTER_TOTAL_PX);
      setRightWidth((cur) => Math.max(MIN_RIGHT_PX, Math.min(maxRight, cur - delta)));
    }
  };

  return (
    <div
      ref={containerRef}
      className={`flex min-h-0 min-w-0 flex-1 overflow-x-auto overflow-y-hidden ${
        dragging ? 'select-none' : ''
      }`}
    >
      <div className={`flex h-full min-h-0 w-full min-w-[632px] flex-1 ${dragging ? 'cursor-col-resize' : ''}`}>
        <div
          className={`workbench-pane flex h-full min-h-0 min-w-[160px] shrink-0 flex-col overflow-hidden ${
            dragging ? 'pointer-events-none will-change-[width]' : ''
          }`}
          style={{ width: `${leftWidth}px` }}
        >
          {left}
        </div>

        <div
          role="separator"
          tabIndex={0}
          aria-orientation="vertical"
          aria-label="Resize Explorer and Code Editor"
          aria-valuenow={leftWidth}
          onPointerDown={(e) => {
            e.preventDefault();
            startDrag('left', e.clientX);
          }}
          onKeyDown={(e) => {
            if (e.key === 'ArrowLeft') {
              e.preventDefault();
              stepResize('left', -16);
            } else if (e.key === 'ArrowRight') {
              e.preventDefault();
              stepResize('left', 16);
            }
          }}
          className={`w-1.5 shrink-0 cursor-col-resize touch-none select-none border-x border-zinc-800 transition-colors ${
            dragging === 'left' ? 'bg-blue-500' : 'bg-[#1b1c20] hover:bg-blue-500/70'
          }`}
        />

        <main
          aria-label="Code Editor"
          className={`workbench-pane flex h-full min-h-0 min-w-[240px] flex-1 flex-col overflow-hidden ${
            dragging ? 'pointer-events-none' : ''
          }`}
        >
          {middle}
        </main>

        <div
          role="separator"
          tabIndex={0}
          aria-orientation="vertical"
          aria-label="Resize Code Editor and Chat"
          aria-valuenow={rightWidth}
          onPointerDown={(e) => {
            e.preventDefault();
            startDrag('right', e.clientX);
          }}
          onKeyDown={(e) => {
            if (e.key === 'ArrowLeft') {
              e.preventDefault();
              stepResize('right', -16);
            } else if (e.key === 'ArrowRight') {
              e.preventDefault();
              stepResize('right', 16);
            }
          }}
          className={`w-1.5 shrink-0 cursor-col-resize touch-none select-none border-x border-zinc-800 transition-colors ${
            dragging === 'right' ? 'bg-blue-500' : 'bg-[#1b1c20] hover:bg-blue-500/70'
          }`}
        />

        <aside
          aria-label="Chat"
          className={`workbench-pane flex h-full min-h-0 min-w-[220px] shrink-0 flex-col overflow-hidden ${
            dragging ? 'pointer-events-none will-change-[width]' : ''
          }`}
          style={{ width: `${rightWidth}px` }}
        >
          {right}
        </aside>
      </div>
    </div>
  );
}
