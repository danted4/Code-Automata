/**
 * Planning rules the plan-review modal renders: whether the plan can be reviewed right now. (The
 * planning discussion's are in `discussion.ts`.)
 */

import type { Task } from '@/lib/api/types/Task';
import { PHASE_LABELS, taskStatus, type TaskStatus } from '@/lib/task-view';

/** What the plan review modal can do with the task right now. */
export type PlanReviewState =
  /** A plan waiting for the user: approve, request changes or edit. */
  | { kind: 'reviewable' }
  /** A revision is being written. */
  | { kind: 'revising' }
  /** A revision is waiting: not started yet (Start on the card), or stopped (paused,
   * interrupted or failed) before it finished. */
  | { kind: 'revision_halted'; status: TaskStatus }
  /** Some other run is active on the task. */
  | { kind: 'working'; label: string }
  /** Nothing to review: the task moved on, or the plan was approved or replaced. */
  | { kind: 'closed'; message: string };

export function planReviewState(task: Task): PlanReviewState {
  if (task.phase !== 'planning') {
    return { kind: 'closed', message: `The task has moved to ${PHASE_LABELS[task.phase]}.` };
  }
  const stage = task.planning.stage;
  if (stage === 'approved') return { kind: 'closed', message: 'The plan has been approved.' };
  if (stage !== 'plan_ready') {
    return { kind: 'closed', message: 'There is no plan waiting for review.' };
  }
  const status = taskStatus(task);
  // A diagram fix running is no work on the plan: it stays reviewable (acting drops the fix).
  if ((task.planning.diagramFix ?? []).length > 0 && !task.planning.revision) {
    return { kind: 'reviewable' };
  }
  if (task.planning.revision) {
    if (status.kind === 'working') return { kind: 'revising' };
    return { kind: 'revision_halted', status };
  }
  if (status.kind === 'working') return { kind: 'working', label: status.label };
  return { kind: 'reviewable' };
}
