/**
 * The planning discussion as its dialog shows it: whose turn it is, the decision tree grouped for
 * the side list, the quick replies that pre-fill the reply box, and the kept draft. Pure functions
 * of the task (and of storage for the draft).
 */

import type { DecisionNode } from '@/lib/api/types/DecisionNode';
import type { NodeStatus } from '@/lib/api/types/NodeStatus';
import type { Task } from '@/lib/api/types/Task';
import type { TurnQuestion } from '@/lib/api/types/TurnQuestion';
import { PROVIDER_LABELS, isWorking, rateLimitText, type TaskStatus } from '@/lib/task-view';

/** Where the discussion stands for the user. */
export type DiscussionState =
  /** The planner is taking a turn (or about to: a reply is waiting for a turn). */
  | { kind: 'thinking' }
  /** The planner asked; the user's reply is awaited. */
  | { kind: 'your_turn'; question: TurnQuestion | null }
  /** The task is halted (paused, failed, rate-limited) or not started. */
  | { kind: 'stopped' }
  /** The discussion is decided and the planner is writing the plan. */
  | { kind: 'writing_plan' }
  /** The plan is written and waits for the user's review. */
  | { kind: 'plan_ready' }
  /** The discussion is decided but the plan step is halted (paused, failed, rate-limited). */
  | { kind: 'plan_stopped' }
  /** The task went on without a plan review (approval switched off) or left planning. */
  | { kind: 'moved_on' }
  /** There is no discussion to show (planning without plan approval, not started). */
  | { kind: 'over' };

export function discussionState(task: Task): DiscussionState {
  const p = task.planning;
  if (task.phase !== 'planning' || p.stage === 'approved') return { kind: 'moved_on' };
  const writing = (): DiscussionState =>
    isWorking(task) ? { kind: 'writing_plan' } : { kind: 'plan_stopped' };
  if (p.stage === 'decided') return writing();
  if (p.stage === 'plan_ready') {
    // As the card and the engine see it: a plan waits for review with approval on or a hold
    // (a replan), unless a revision of it is under way.
    if (p.revision) return writing();
    return task.requirePlanApproval || p.hold ? { kind: 'plan_ready' } : { kind: 'moved_on' };
  }
  const inDiscussion =
    p.stage === 'discussing' || (p.stage === 'not_started' && task.requirePlanApproval);
  if (!inDiscussion) return { kind: 'over' };
  if (isWorking(task)) return { kind: 'thinking' };
  if (task.run) return { kind: 'stopped' };
  if (p.stage === 'not_started') return { kind: 'stopped' };
  if (p.discussion?.pending) return { kind: 'stopped' };
  return { kind: 'your_turn', question: p.discussion?.question ?? null };
}

/**
 * Whether a halt the dialog would show is only the moment between two steps: the engine clears a
 * step's run, writes the transcript, and only then starts the next run, so `decided` or a sent
 * reply with no run is usually that gap, not a stop. A real halt keeps its run (paused, failed,
 * rate-limited). The dialog shows the gap as still working until it has held a while.
 */
export function inStepGap(task: Task, state: DiscussionState): boolean {
  return !task.run && (state.kind === 'stopped' || state.kind === 'plan_stopped');
}

/** What the dialog shows for a state while it may still be the gap between steps. */
export function whileSettling(state: DiscussionState): DiscussionState {
  if (state.kind === 'plan_stopped') return { kind: 'writing_plan' };
  if (state.kind === 'stopped') return { kind: 'thinking' };
  return state;
}

/** How long a run-less halt must hold before the dialog calls it one. */
export const STEP_GAP_MS = 1500;

/** The footer's sentence once the task went on without the dialog. */
export function movedOnText(task: Task): string {
  if (task.phase === 'planning' && task.planning.stage === 'plan_ready') {
    return 'The plan was written without a review; the task goes on to development.';
  }
  if (task.phase === 'planning' && task.planning.stage === 'approved') {
    return 'The plan is approved; the task goes on to its subtasks.';
  }
  return 'The discussion is over and the task has moved on.';
}

/** Whether the discussion has ended, so no reply goes in any more. */
export function discussionEnded(state: DiscussionState): boolean {
  return !['thinking', 'your_turn', 'stopped'].includes(state.kind);
}

/**
 * Why a run is not going, as the footer's sentence about `subject` ("Writing the plan", "The
 * planner"): "… is paused.", "… failed: boom.", "… is rate-limited, resumes at 16:05.".
 */
export function haltText(subject: string, status: TaskStatus): string {
  switch (status.kind) {
    case 'paused':
      return `${subject} is paused.`;
    case 'interrupted':
      return `${subject} was interrupted (the app closed mid-step).`;
    case 'failed': {
      const error = status.error.trim().replace(/[.\s]+$/, '');
      return error ? `${subject} failed: ${error}.` : `${subject} failed.`;
    }
    case 'rate_limited': {
      const when = rateLimitText(status.resumesAt, status.estimated);
      return `${subject} is rate-limited, ${when.charAt(0).toLowerCase()}${when.slice(1)}.`;
    }
    case 'logged_out':
      return `${subject} stopped: ${PROVIDER_LABELS[status.provider] ?? status.provider} is logged out.`;
    default:
      return `${subject} is not running.`;
  }
}

export const NODE_STATUS_LABELS: Record<NodeStatus, string> = {
  open: 'Open',
  resolved: 'Decided',
  reopened: 'Reopened',
  pruned: 'Dropped',
};

/** The tree for the side list: what needs settling first, then what is settled, then dropped. */
export function treeGroups(task: Task): { title: string; nodes: DecisionNode[] }[] {
  const nodes = task.planning.discussion?.nodes ?? [];
  const of = (statuses: NodeStatus[]) => nodes.filter((n) => statuses.includes(n.status));
  return [
    { title: 'Open', nodes: of(['reopened', 'open']) },
    { title: 'Decided', nodes: of(['resolved']) },
    { title: 'Dropped', nodes: of(['pruned']) },
  ].filter((g) => g.nodes.length > 0);
}

/** What a quick reply puts in the reply box (the user may add to it before sending). */
export function quickReply(option: string, question: TurnQuestion | null): string {
  if (question?.recommendation && option === question.recommendation) {
    return `I'll go with your recommendation: ${option}.`;
  }
  return `I'll go with ${option}.`;
}

/** What clicking an earlier decision puts in the reply box. */
export function revisitText(node: DecisionNode): string {
  const was = node.decision ? ` (decided: ${node.decision})` : '';
  return `Revisiting ${node.id}${was}: `;
}

/** The options to offer: the question's, with the recommendation first. */
export function replyOptions(question: TurnQuestion | null): string[] {
  if (!question) return [];
  const options = question.options ?? [];
  const rec = question.recommendation;
  if (rec && !options.includes(rec)) return [rec, ...options];
  if (rec) return [rec, ...options.filter((o) => o !== rec)];
  return options;
}

/** Where the draft of a reply is kept, per project and task. */
export function draftKey(projectPath: string | null, taskId: string): string {
  return `code-automata-discussion-draft:${projectPath ?? ''}:${taskId}`;
}

export function loadDraft(storage: Storage | null, key: string): string {
  try {
    return storage?.getItem(key) ?? '';
  } catch {
    return '';
  }
}

export function saveDraft(storage: Storage | null, key: string, text: string): void {
  try {
    if (text) storage?.setItem(key, text);
    else storage?.removeItem(key);
  } catch {
    // Private mode or a full storage: the draft is simply not kept.
  }
}
