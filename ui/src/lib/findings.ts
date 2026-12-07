/**
 * The review findings ledger as the UI shows it: what each finding is, where it stands, and
 * what the user can decide when the automatic rounds stop. Pure functions of the task.
 */

import type { DecisionReason } from '@/lib/api/types/DecisionReason';
import type { Finding } from '@/lib/api/types/Finding';
import type { FindingKind } from '@/lib/api/types/FindingKind';
import type { FindingStatus } from '@/lib/api/types/FindingStatus';
import type { Said } from '@/lib/api/types/Said';
import type { Task } from '@/lib/api/types/Task';
import type { Usage } from '@/lib/api/types/Usage';

/** The id of the QA subtask the engine adds after the planner's. */
export const ENGINE_REVIEW_ID = 'qa-review';

/** Rework rounds when the project has not chosen a number (as the engine). */
export const DEFAULT_REWORK_LIMIT = 5;

export const KIND_LABELS: Record<FindingKind, string> = {
  fix: 'To fix',
  person: 'For you',
  note: 'Note',
};

export const STATUS_LABELS: Record<FindingStatus, string> = {
  open: 'Open',
  closed: 'Fixed',
  accepted: 'Accepted',
  duplicate: 'Duplicate',
};

export const SAID_LABELS: Record<Said, string> = {
  fixed: 'fixed',
  disputed: 'disputed',
  open: 'still open',
  closed: 'closed',
  dispute_accepted: 'dispute accepted',
  duplicate: 'duplicate',
  accepted: 'accepted',
};

/** Who said it, as a person reads it. */
export function byLabel(by: string): string {
  if (by === 'you') return 'You';
  if (by === ENGINE_REVIEW_ID) return 'Engine review';
  return by;
}

/** "src/api.rs:40", "src/api.rs", or null. */
export function findingPlace(f: Finding): string | null {
  if (!f.file) return null;
  return typeof f.line === 'number' ? `${f.file}:${f.line}` : f.file;
}

export function findings(task: Task): Finding[] {
  return task.review?.findings ?? [];
}

/** Open findings that send the work back to dev. */
export function openFixes(task: Task): Finding[] {
  return findings(task).filter((f) => f.kind === 'fix' && f.status === 'open');
}

/** Open findings only a person can settle. */
export function openForPerson(task: Task): Finding[] {
  return findings(task).filter((f) => f.kind === 'person' && f.status === 'open');
}

export function acceptedFindings(task: Task): Finding[] {
  return findings(task).filter((f) => f.status === 'accepted');
}

/** What the dev subtasks said they could not try, with the subtask that said it. */
export function unverified(task: Task): { subtask: string; text: string }[] {
  return (task.subtasks ?? [])
    .filter((s) => s.kind === 'dev' && s.status === 'done')
    .flatMap((s) => (s.unverified ?? []).map((text) => ({ subtask: s.id, text })));
}

/** The rework limit in force: the project's, else the default. */
export function reworkLimit(settingsLimit: number | null | undefined): number {
  return typeof settingsLimit === 'number' ? settingsLimit : DEFAULT_REWORK_LIMIT;
}

/** The review round now running or last run: 1, plus one per rework subtask (as the engine). */
export function reviewRound(task: Task): number {
  return 1 + (task.subtasks ?? []).filter((s) => typeof s.reworkRound === 'number').length;
}

const REASONS: Record<DecisionReason, string> = {
  limit: 'The automatic rework rounds are used up',
  stuck: 'The last rework round fixed none of the findings it was sent',
  granted: 'The extra round you allowed has finished',
  checks_timed_out:
    'A check ran past its time limit, so there is nothing for development to fix. Raise Settings → Timeouts → Checks if it needs longer, then run the checks again',
  checks_cannot_run:
    'A check could not run on this computer: the program its command starts was not found or could not be started. Install it, then run the checks again; if it still cannot run, the next round goes to development',
  checks_stuck:
    'The checks failed the same way after a round to fix them: most likely the environment, which development cannot change. Look at the failure, then decide',
};

/** "$4.20" plus a note when some runs reported no cost; null when nothing ran. */
export function costText(u: Usage | undefined): string | null {
  if (!u || u.runs === 0) return null;
  const dollars = `$${u.costUsd.toFixed(2)}`;
  if (u.runsWithoutCost === 0) return dollars;
  if (u.runsWithoutCost === u.runs) return `${u.runs} runs (no cost reported)`;
  return `${dollars} + ${u.runsWithoutCost} runs with no cost reported`;
}

/** What the decision dialog shows, or null when the task is not waiting for one. */
export type DecisionView = {
  reason: string;
  round: number;
  open: Finding[];
  /** The engine review's newest advice, if it gave one. */
  recommendation: string | null;
  checksFailed: boolean;
  /**
   * A check ran out of time or could not run: "one more round" runs the checks again, with no
   * rework.
   */
  rerunChecks: boolean;
  cost: { dev: string | null; qa: string | null };
};

/**
 * `counted` is the repositories whose checks count (`reposToCheck`, as the engine decides): an old
 * failed entry of a workspace repository the task no longer changes does not make a round.
 */
export function decisionView(task: Task, counted: string[]): DecisionView | null {
  const decision = task.review?.decision;
  if (!decision) return null;
  const review = (task.subtasks ?? []).find((s) => s.id === ENGINE_REVIEW_ID);
  const all = task.review?.checks ?? {};
  const checks = counted.map((r) => all[r]).filter((c) => !!c);
  return {
    reason: REASONS[decision.reason],
    round: reviewRound(task),
    open: openFixes(task),
    recommendation: review?.verdict?.recommendation ?? null,
    checksFailed: checks.some((c) => !c.passed),
    // As the engine: checks that could not run are run again once, then go to development.
    rerunChecks: checks.some(
      (c) => !c.passed && (!!c.timedOut || (!!c.cannotRun && !task.review?.checksRerun))
    ),
    cost: { dev: costText(task.usage?.dev), qa: costText(task.usage?.qa) },
  };
}

/**
 * The body of "one more round": the findings the user ticked to accept (with one note each).
 * Null when nothing would go back (everything accepted and checks pass): then it is "accept all".
 */
export function roundRequest(
  view: DecisionView,
  accepted: Record<string, string | undefined>
): { accept: { id: string; note: string }[]; sendsBack: number } {
  const accept = view.open
    .filter((f) => accepted[f.id] !== undefined)
    .map((f) => ({ id: f.id, note: (accepted[f.id] ?? '').trim() }));
  const sendsBack = view.open.length - accept.length + (view.checksFailed ? 1 : 0);
  return { accept, sendsBack };
}

/**
 * What a QA subtask raised in its latest run: the findings it raised in the current round, less
 * those the judge closed as repeats of earlier ones.
 */
export function raisedBy(task: Task, subtaskId: string): Finding[] {
  const round = reviewRound(task);
  return findings(task).filter(
    (f) => f.raisedBy === subtaskId && f.round === round && f.status !== 'duplicate'
  );
}

/**
 * A finding's status as shown: "Duplicate of F-12", with the settled status of the finding it
 * repeats ("(fixed)", "(accepted)"), so a repeat that went with a settled finding does not read as
 * open work. The engine records a repeat against the finding it repeats in the end, so its direct
 * target is the one to read.
 */
export function statusLabel(f: Finding, target?: Finding): string {
  if (f.status !== 'duplicate' || !f.duplicateOf) return STATUS_LABELS[f.status];
  const settled =
    target && target.status !== 'open' ? ` (${STATUS_LABELS[target.status].toLowerCase()})` : '';
  return `${STATUS_LABELS[f.status]} of ${f.duplicateOf}${settled}`;
}

/** The QA subtask's one-line result: what it raised, or that it found nothing new. */
export function verdictText(task: Task, subtaskId: string): string | null {
  const sub = (task.subtasks ?? []).find((s) => s.id === subtaskId);
  if (!sub?.verdict) return null;
  const raised = raisedBy(task, subtaskId);
  const toFix = raised.filter((f) => f.kind === 'fix').length;
  if (raised.length === 0) return 'Nothing new';
  if (toFix === 0) return `${raised.length} noted`;
  return `${toFix} to fix${raised.length > toFix ? `, ${raised.length - toFix} noted` : ''}`;
}

/** The tool calls refused to one review run's subtask in one round; `times` counts repeats. */
export type DenialGroup = { round: number; subtask: string; calls: string[]; times: number };

/**
 * What the CLI's permission check refused the review runs, newest round first, one line per
 * call ("Bash `node tests/_qa2.js` (3 times)"): why a review could not try something. With
 * `round`, that round's only.
 */
export function denialGroups(task: Task, round?: number): DenialGroup[] {
  const groups: DenialGroup[] = [];
  for (const d of task.review?.denials ?? []) {
    if (round !== undefined && d.round !== round) continue;
    let g = groups.find((x) => x.round === d.round && x.subtask === d.subtask);
    if (!g) {
      g = { round: d.round, subtask: d.subtask, calls: [], times: 0 };
      groups.push(g);
    }
    const times = d.times ?? 1;
    const call = d.input ? `${d.tool} \`${d.input}\`` : d.tool;
    g.calls.push(times > 1 ? `${call} (${times} times)` : call);
    g.times += times;
  }
  return groups.sort((a, b) => b.round - a.round);
}

/** One group's heading: "Engine review was refused 2 tool calls in round 2". */
export function denialHeading(g: DenialGroup): string {
  const n = g.times;
  return `${byLabel(g.subtask)} was refused ${n} tool call${n === 1 ? '' : 's'} in round ${g.round}`;
}
