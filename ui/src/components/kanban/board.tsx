/**
 * Kanban Board
 *
 * The five workflow columns. Dragging a card only moves it: the server decides whether the move
 * is allowed, and agents start from buttons, never from a drop. The list stays current through
 * the project's event stream (see store/project-sync.ts); there is no polling.
 */

import { useEffect, useState } from 'react';
import {
  DndContext,
  DragEndEvent,
  DragStartEvent,
  DragOverlay,
  PointerSensor,
  useSensor,
  useSensors,
} from '@dnd-kit/core';
import { toast } from 'sonner';
import { api } from '@/lib/api';
import type { Phase } from '@/lib/api/types/Phase';
import type { Task } from '@/lib/api/types/Task';
import type { Provider } from '@/lib/api/types/Provider';
import { loggedOutProviders, PHASES } from '@/lib/task-view';
import { useProviderStore } from '@/store/provider-store';
import { act, useTaskStore } from '@/store/task-store';
import { useSyncStore } from '@/store/project-sync';
import { useSidebarWidth } from '@/store/sidebar-store';
import { useProjectStore } from '@/store/project-store';
import { Loader2 } from 'lucide-react';
import { boardNotice, CONNECTING_GRACE_MS } from '@/lib/board-notice';
import { TOAST_MS } from '@/lib/toast-policy';
import { KanbanColumn } from './column';
import { TaskCard } from './task-card';
import { TaskDialogs } from './task-dialogs';
import { useUnreadableToast } from './unreadable-tasks';

/** The one toast that says how the board's connection is. */
const NOTICE_TOAST = 'board-notice';

export function KanbanBoard() {
  const tasks = useTaskStore((s) => s.tasks);
  const skipped = useTaskStore((s) => s.skipped);
  const loadError = useTaskStore((s) => s.error);
  const stream = useSyncStore((s) => s.stream);
  const streamError = useSyncStore((s) => s.streamError);
  const [activeTask, setActiveTask] = useState<Task | null>(null);
  const sidebarWidth = useSidebarWidth();

  // A task stopped for a login: its CLI is checked again when the window regains focus (the user
  // coming back from logging in), so its card's Log in becomes Resume.
  const waitingFor = loggedOutProviders(tasks).join(',');
  useEffect(() => {
    const store = useProviderStore.getState();
    const providers = waitingFor ? (waitingFor.split(',') as Provider[]) : [];
    store.setWatched(providers);
    if (providers.length && !store.providers) void store.load();
  }, [waitingFor]);

  // The connection's state as one toast at the bottom right, replaced as it changes and gone when
  // it is fine again. A refused project or tasks that cannot load are fatal and stay; connecting
  // shows only past the grace and goes on its own (lib/board-notice.ts, lib/toast-policy.ts).
  const projectOpen = useProjectStore((s) => s.projectPath !== null);
  const notice = boardNotice(projectOpen, stream, streamError, loadError);
  const noticeKind = notice?.kind;
  const noticeText = notice?.text;
  useEffect(() => {
    if (!noticeKind || !noticeText) {
      toast.dismiss(NOTICE_TOAST);
      return;
    }
    const show = () => {
      if (noticeKind === 'connecting') {
        // Not `toast.loading`: sonner never closes that one and gives it no close button.
        toast(noticeText, {
          id: NOTICE_TOAST,
          duration: TOAST_MS.connecting,
          icon: <Loader2 className="h-4 w-4 animate-spin" />,
        });
      } else {
        toast.error(noticeText, {
          id: NOTICE_TOAST,
          // Sonner merges an update into the toast of the same id: without this a connecting
          // toast turned error would keep its spinner instead of the error icon.
          icon: undefined,
          duration: TOAST_MS.untilFixed,
          action:
            noticeKind === 'load'
              ? {
                  label: 'Retry now',
                  onClick: (e) => {
                    // Sonner closes a toast after its action unless told not to: a retry that
                    // fails the same way would leave the board empty with nothing saying why.
                    e.preventDefault();
                    void useTaskStore.getState().load();
                  },
                }
              : undefined,
        });
      }
    };
    if (noticeKind !== 'connecting') return show();
    toast.dismiss(NOTICE_TOAST); // an earlier error is over
    const timer = setTimeout(show, CONNECTING_GRACE_MS);
    return () => clearTimeout(timer);
  }, [noticeKind, noticeText]);
  useEffect(() => () => void toast.dismiss(NOTICE_TOAST), []);
  useUnreadableToast(skipped);

  const sensors = useSensors(
    useSensor(PointerSensor, {
      activationConstraint: { distance: 8 }, // a click is not a drag
    })
  );

  const handleDragStart = (event: DragStartEvent) => {
    setActiveTask(tasks.find((t) => t.id === event.active.id) ?? null);
  };

  const handleDragEnd = async (event: DragEndEvent) => {
    setActiveTask(null);
    const { active, over } = event;
    if (!over) return;
    const task = tasks.find((t) => t.id === active.id);
    const to = over.id as Phase;
    if (!task || task.phase === to) return;
    await act(() => api.tasks.move(task.id, to));
  };

  return (
    <>
      <DndContext sensors={sensors} onDragStart={handleDragStart} onDragEnd={handleDragEnd}>
        {/* Extends under the fixed sidebar so columns slide under it when scrolling sideways */}
        <div
          data-testid="board-columns"
          className="flex gap-4 p-4 overflow-x-auto h-full transition-[margin,padding,width] duration-200 motion-reduce:transition-none"
          style={{
            paddingLeft: sidebarWidth + 16,
            marginLeft: -sidebarWidth,
            width: `calc(100% + ${sidebarWidth}px)`,
          }}
        >
          {PHASES.map((phase) => (
            <KanbanColumn
              key={phase}
              phase={phase}
              tasks={tasks.filter((t) => t.phase === phase)}
            />
          ))}
        </div>
        <DragOverlay dropAnimation={null}>
          {activeTask ? (
            <div className="rotate-3 scale-105">
              <TaskCard task={activeTask} />
            </div>
          ) : null}
        </DragOverlay>
      </DndContext>
      <TaskDialogs />
    </>
  );
}
