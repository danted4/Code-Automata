/**
 * The task commands behind a primary action, in one table for the card, the details and the
 * discussion dialog. Actions that open a view (discuss, review the plan, decide, Human Review)
 * have no command here.
 */

import { api } from '@/lib/api';
import type { Task } from '@/lib/api/types/Task';
import type { PrimaryAction } from '@/lib/task-view';
import { act } from './task-store';

const COMMANDS: Partial<Record<Exclude<PrimaryAction, null>, (id: string) => Promise<Task>>> = {
  pause: api.tasks.pause,
  resume: api.tasks.resume,
  retry: api.tasks.resume,
  resume_now: api.tasks.resume,
  start: api.tasks.start,
};

/** Whether `action` is a command (rather than a view to open). */
export function isCommand(action: PrimaryAction): boolean {
  return action !== null && COMMANDS[action] !== undefined;
}

/** Run the command behind `action`: the task it returns is stored, a refusal toasted. */
export async function runTaskAction(taskId: string, action: PrimaryAction): Promise<Task | null> {
  const command = action ? COMMANDS[action] : undefined;
  return command ? act(() => command(taskId)) : null;
}
