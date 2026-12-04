/**
 * Task files the server could not read, as a toast at the bottom right (never a strip above the
 * columns, which would push the board down). Their tasks are missing from the board, so it stays
 * until no file is broken; closed by its ×, it comes back when the board is opened again or the
 * list of broken files changes. Each can be deleted there: the first click arms, the second
 * deletes the task, its worktree and branch (no browser dialog).
 */

import { useEffect, useState } from 'react';
import { toast } from 'sonner';
import { Button } from '@/components/ui/button';
import { api, errorMessage } from '@/lib/api';
import type { SkippedFile } from '@/lib/api/types/SkippedFile';
import { TOAST_MS } from '@/lib/toast-policy';
import { useTaskStore } from '@/store/task-store';

const TOAST_ID = 'board-unreadable';

/** The toast's body: one row per file, with its Delete. */
export function UnreadableTasks({ skipped }: { skipped: SkippedFile[] }) {
  const [confirm, setConfirm] = useState<string | null>(null);

  const remove = async (id: string) => {
    if (confirm !== id) return setConfirm(id);
    setConfirm(null);
    try {
      await api.tasks.remove(id);
      toast.success('Task deleted');
      void useTaskStore.getState().load();
    } catch (e) {
      toast.error(errorMessage(e));
    }
  };

  return (
    // The toast is 356px wide: a fixed width lets a long error shorten instead of pushing Delete
    // out of it (the whole text is in the tooltip).
    <div data-testid="board-unreadable" className="w-[264px] space-y-1.5 text-xs">
      <p>Fix the file by hand, or delete the task:</p>
      {skipped.map((s) => (
        <div key={s.taskId} className="flex items-center gap-2">
          <span className="min-w-0 flex-1 truncate font-mono" title={`${s.path}\n${s.error}`}>
            {s.taskId}: {s.error}
          </span>
          <Button
            data-testid={`unreadable-delete-${s.taskId}`}
            size="sm"
            variant="outline"
            className="h-6 shrink-0 text-xs"
            onClick={() => void remove(s.taskId)}
          >
            {confirm === s.taskId ? 'Delete task, worktree and branch?' : 'Delete'}
          </Button>
        </div>
      ))}
    </div>
  );
}

export function unreadableTitle(count: number): string {
  return `${count} task file${count === 1 ? '' : 's'} could not be read`;
}

/** Keeps the toast in step with the task list: shown, updated, or gone with the last file. */
export function useUnreadableToast(skipped: SkippedFile[]) {
  // The list's identity changes on every load; its content is what matters.
  const key = skipped.map((s) => `${s.taskId}\u0000${s.error}`).join('\u0001');
  useEffect(() => {
    if (skipped.length === 0) {
      toast.dismiss(TOAST_ID);
      return;
    }
    toast.warning(unreadableTitle(skipped.length), {
      id: TOAST_ID,
      duration: TOAST_MS.untilFixed,
      description: <UnreadableTasks skipped={skipped} />,
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps -- `key` is `skipped`'s content
  }, [key]);
  useEffect(() => () => void toast.dismiss(TOAST_ID), []);
}
