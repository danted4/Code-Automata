/**
 * What a task waits for the user to do (as the engine's `Task::attention`), and the toast to show
 * when a task newly starts waiting. The desktop app also sends a system notification, from the
 * engine side, when its window is not focused.
 */

import type { Task } from '@/lib/api/types/Task';
import { PROVIDER_LABELS, RUN_PHASE } from '@/lib/task-view';

export type Attention = 'login' | 'reply' | 'plan_approval' | 'decision' | 'human_review';

export const ATTENTION_TEXT: Record<Attention, string> = {
  login: 'An agent is logged out',
  reply: 'The planner asked a question',
  plan_approval: 'The plan is ready for your approval',
  decision: 'Review needs your decision',
  human_review: 'Ready for your review',
};

export function attention(task: Task): Attention | null {
  const p = task.planning;
  // A diagram fix runs while the plan stays reviewable: it still waits for approval.
  const fixing =
    task.phase === 'planning' && p.stage === 'plan_ready' && (p.diagramFix ?? []).length > 0;
  if (task.run?.state === 'logged_out') return 'login';
  if (task.run && !fixing) return null;
  switch (task.phase) {
    case 'planning':
      if (p.stage === 'discussing' && task.requirePlanApproval && !p.discussion?.pending) {
        return 'reply';
      }
      if (p.stage === 'plan_ready' && (task.requirePlanApproval || p.hold) && !p.revision) {
        return 'plan_approval';
      }
      return null;
    case 'ai_review':
      return task.review?.decision ? 'decision' : null;
    case 'human_review':
      return 'human_review';
    default:
      return null;
  }
}

/** The task dialog where each kind of waiting is answered (`store/task-view-store.ts`). */
export const ATTENTION_VIEW: Record<Attention, string> = {
  login: 'details',
  reply: 'discussion',
  plan_approval: 'plan',
  decision: 'decision',
  human_review: 'review',
};

/**
 * The toast for a task update, or null: only when the task starts waiting for something it was
 * not waiting for before (`previous` is the task as it was, if the page had it), and not while
 * the dialog where the user answers it is open for that task (`onScreen`).
 */
export function attentionToast(
  previous: Task | undefined,
  next: Task,
  onScreen: { taskId: string; view: string } | null = null
): { title: string; description: string } | null {
  if (!previous) return null;
  const now = attention(next);
  if (!now || attention(previous) === now) return null;
  if (onScreen?.taskId === next.id && onScreen.view === ATTENTION_VIEW[now]) return null;
  // The discussion dialog itself offers the plan once it is written.
  if (onScreen?.taskId === next.id && now === 'plan_approval' && onScreen.view === 'discussion') {
    return null;
  }
  return { title: attentionText(next, now), description: next.title };
}

/** The toast's words, naming the CLI a task waits to be logged in (as `Attention::text`). */
export function attentionText(task: Task, kind: Attention): string {
  if (kind !== 'login') return ATTENTION_TEXT[kind];
  const run = task.run;
  const provider = run?.provider ?? (run ? task.agents[RUN_PHASE[run.kind]].provider : null);
  return provider ? `${PROVIDER_LABELS[provider] ?? provider} is logged out` : ATTENTION_TEXT.login;
}
