/**
 * The planning discussion as its dialog shows it: whose turn it is, the decision tree grouped for
 * the side list, the quick replies that pre-fill the reply box, and the kept draft. Pure functions
 * of the task (and of storage for the draft).
 */

import type { DecisionNode } from '@/lib/api/types/DecisionNode';
import type { NodeStatus } from '@/lib/api/types/NodeStatus';
import type { Task } from '@/lib/api/types/Task';
import type { TurnQuestion } from '@/lib/api/types/TurnQuestion';
import { isWorking, rateLimitText, type TaskStatus } from '@/lib/task-view';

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
  if (p.stage === 'decided')
    return isWorking(task) ? { kind: 'writing_plan' } : { kind: 'plan_stopped' };
  if (p.stage === 'plan_ready') {
    return task.requirePlanApproval ? { kind: 'plan_ready' } : { kind: 'moved_on' };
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

/** Whether the discussion has ended, so no reply goes in any more. */
export function discussionEnded(state: DiscussionState): boolean {
  return !['thinking', 'your_turn', 'stopped'].includes(state.kind);
}

/** Why a run is not going, for the dialog's footer: "paused", "rate-limited, resumes at 16:05". */
export function haltText(status: TaskStatus): string {
  switch (status.kind) {
    case 'paused':
      return 'paused';
    case 'interrupted':
      return 'interrupted (the app closed mid-step)';
    case 'failed':
      return status.error ? `failed: ${status.error}` : 'failed';
    case 'rate_limited':
      return `rate-limited, ${rateLimitText(status.resumesAt, status.estimated).toLowerCase()}`;
    default:
      return 'not running';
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
