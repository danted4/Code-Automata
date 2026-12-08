/**
 * What the UI shows for a task, derived from the task file alone: the badge, the buttons, the
 * progress. Components render these; they do not reason about run states themselves.
 */

import type { Phase } from '@/lib/api/types/Phase';
import type { Provider } from '@/lib/api/types/Provider';
import type { RunKind } from '@/lib/api/types/RunKind';
import type { RunState } from '@/lib/api/types/RunState';
import type { Subtask } from '@/lib/api/types/Subtask';
import type { Task } from '@/lib/api/types/Task';
import { changedRepos, isWorkspaceTask, taskRepos } from '@/lib/review-summary';
import { reworkLimit } from '@/lib/findings';

export const PHASES: Phase[] = ['planning', 'in_progress', 'ai_review', 'human_review', 'done'];

export const PHASE_LABELS: Record<Phase, string> = {
  planning: 'Planning',
  in_progress: 'In Progress',
  ai_review: 'AI Review',
  human_review: 'Human Review',
  done: 'Done',
};

/** Where the task stands, from the user's point of view. */
export type TaskStatus =
  /** An agent (or the checks) is working on it. */
  | { kind: 'working'; label: string }
  | { kind: 'paused' }
  /** The app quit or crashed mid-step. */
  | { kind: 'interrupted' }
  | { kind: 'failed'; error: string }
  /**
   * The CLI hit its usage limit; the task resumes on its own at `resumesAt` (ms). `estimated`: the
   * CLI gave no reset time, so that is a retry.
   */
  | { kind: 'rate_limited'; resumesAt: number; estimated: boolean; error: string }
  /**
   * The CLI is not logged in (or its login expired): the user logs in, then resumes.
   * `continues`: a dev step, whose session Resume continues; another step starts again.
   */
  | { kind: 'logged_out'; provider: Provider; error: string; continues: boolean }
  /** The planning discussion waits for the user's reply. */
  | { kind: 'needs_reply' }
  | { kind: 'needs_plan_review' }
  /** Review stopped with findings open: the user decides what happens next. */
  | { kind: 'needs_decision' }
  /** Nothing running and nothing waiting on the user: Start continues it. */
  | { kind: 'ready' }
  | { kind: 'in_review' }
  | { kind: 'done' };

/** The one action the card offers for a status. */
export type PrimaryAction =
  | 'pause'
  | 'resume'
  | 'retry'
  | 'resume_now'
  | 'log_in'
  | 'discuss'
  | 'review_plan'
  | 'decide'
  | 'start'
  | 'human_review'
  | null;

function current(task: Task): Subtask | undefined {
  const id = task.run?.subtaskId;
  return id ? task.subtasks?.find((s) => s.id === id) : undefined;
}

function workingLabel(task: Task): string {
  const run = task.run;
  if (!run) return 'Working';
  const sub = current(task);
  switch (run.kind) {
    case 'plan':
      if (task.planning.revision) return 'Revising the plan';
      if ((task.planning.diagramFix ?? []).length > 0) return 'Fixing a diagram';
      return task.planning.stage === 'discussing' ||
        (task.planning.stage === 'not_started' && task.requirePlanApproval)
        ? 'Thinking…'
        : 'Writing the plan';
    case 'subtask_gen':
      return 'Splitting into subtasks';
    case 'checks':
      return 'Running checks';
    case 'dev':
    case 'qa':
      return sub?.progressLabel || sub?.title || (run.kind === 'dev' ? 'Developing' : 'Reviewing');
  }
}

export function taskStatus(task: Task): TaskStatus {
  const run = task.run;
  if (run) {
    switch (run.state) {
      case 'queued':
      case 'running':
        return { kind: 'working', label: workingLabel(task) };
      case 'paused':
        return { kind: 'paused' };
      case 'interrupted':
        return { kind: 'interrupted' };
      case 'failed':
        return { kind: 'failed', error: run.error || 'The step failed.' };
      case 'rate_limited':
        return {
          kind: 'rate_limited',
          resumesAt: (run.resetsAt ?? 0) * 1000,
          estimated: run.resetEstimated ?? false,
          error: run.error || 'The agent hit its usage limit.',
        };
      case 'logged_out':
        return {
          kind: 'logged_out',
          provider: run.provider ?? task.agents[RUN_PHASE[run.kind]].provider,
          error: run.error || 'The agent is not logged in.',
          continues: run.kind === 'dev',
        };
      case 'done':
        break; // a finished run record is not left behind; treat as no run
    }
  }
  if (task.phase === 'done') return { kind: 'done' };
  if (task.phase === 'human_review') return { kind: 'in_review' };
  if (task.phase === 'ai_review' && task.review?.decision) return { kind: 'needs_decision' };
  if (task.phase === 'planning') {
    const p = task.planning;
    if (p.stage === 'discussing' && task.requirePlanApproval && !p.discussion?.pending) {
      return { kind: 'needs_reply' };
    }
    const waitsForApproval = (task.requirePlanApproval || p.hold) && !p.revision;
    if (p.stage === 'plan_ready' && waitsForApproval) return { kind: 'needs_plan_review' };
  }
  return { kind: 'ready' };
}

/**
 * What the shared CLI store knows of a CLI's login: `out` when its check says not logged in, `in`
 * when it says logged in, `unclear` when it could not tell (the login state unread, the CLI not
 * found), `unknown` before it has checked.
 */
export type LoginState = 'out' | 'in' | 'unclear' | 'unknown';

/**
 * The card's one action. A logged-out task offers Log in while its CLI's check says it is not
 * logged in (or has not answered yet), else Resume: the engine refuses only a CLI that still says
 * so, and its refusal says why.
 */
export function primaryAction(
  status: TaskStatus,
  login: (provider: Provider) => LoginState = () => 'unknown'
): PrimaryAction {
  switch (status.kind) {
    case 'logged_out': {
      const state = login(status.provider);
      return state === 'in' || state === 'unclear' ? 'resume' : 'log_in';
    }
    case 'working':
      return 'pause';
    case 'paused':
    case 'interrupted':
      return 'resume';
    case 'failed':
      return 'retry';
    case 'rate_limited':
      return 'resume_now';
    case 'needs_reply':
      return 'discuss';
    case 'needs_plan_review':
      return 'review_plan';
    case 'needs_decision':
      return 'decide';
    case 'ready':
      return 'start';
    case 'in_review':
      return 'human_review';
    case 'done':
      return null;
  }
}

export const ACTION_LABELS: Record<Exclude<PrimaryAction, null>, string> = {
  pause: 'Pause',
  resume: 'Resume',
  retry: 'Retry',
  resume_now: 'Resume now',
  log_in: 'Log in',
  discuss: 'Continue discussion',
  review_plan: 'Review plan',
  decide: 'Decide',
  start: 'Start',
  human_review: 'Review',
};

/**
 * "Reworking (n/m)" while a rework round is under way, else null. The round is
 * `review.reworkCount`, which a user's rework resets; the newest rework subtask carries the same
 * number while its round is current. `m` is the project's limit, or the default when it set none;
 * a round the user allowed past the limit reads "extra round".
 */
export function reworkLabel(task: Task, settingsLimit: number | null | undefined): string | null {
  if (task.phase !== 'in_progress' && task.phase !== 'ai_review') return null;
  if (task.review?.decision) return null;
  const round = task.review?.reworkCount ?? 0;
  if (round === 0) return null;
  const rework = (task.subtasks ?? []).filter((s) => typeof s.reworkRound === 'number');
  if (rework.at(-1)?.reworkRound !== round) return null;
  if (task.review?.granted) return 'Reworking (extra round)';
  return `Reworking (${round}/${reworkLimit(settingsLimit)})`;
}

/**
 * Finished (done or skipped) over all subtasks of a kind, and whether one of them is being worked
 * on now (`working`) or its run stopped part-way (`stopped`: paused, interrupted, failed,
 * rate-limited). The checks between development and QA are no subtask: `running` is null then.
 */
export type Progress = { done: number; total: number; running: 'working' | 'stopped' | null };

export function progress(task: Task, kind: 'dev' | 'qa'): Progress {
  const subs = (task.subtasks ?? []).filter((s) => s.kind === kind);
  const sub = current(task);
  const state = task.run?.state;
  const running =
    sub && sub.kind === kind && sub.status === 'pending' && state ? runningAs(state) : null;
  return { done: subs.filter((s) => s.status !== 'pending').length, total: subs.length, running };
}

/** How a run in `state` shows on its subtask's slice; a recorded (done) run is no run, as for the
 * status. */
function runningAs(state: RunState): Progress['running'] {
  switch (state) {
    case 'queued':
    case 'running':
      return 'working';
    case 'paused':
    case 'interrupted':
    case 'failed':
    case 'rate_limited':
    case 'logged_out':
      return 'stopped';
    case 'done':
      return null;
  }
}

/** Which phase's agent a run of each kind uses (`PhaseAgents::for_kind`). */
export const RUN_PHASE: Record<RunKind, 'planning' | 'dev' | 'qa'> = {
  plan: 'planning',
  subtask_gen: 'planning',
  dev: 'dev',
  qa: 'qa',
  checks: 'qa',
};

/** The CLI's name in a sentence ("Gemini is logged out"). */
export function shortLabel(provider: Provider): string {
  return (PROVIDER_LABELS[provider] ?? provider).replace(/ \(experimental\)$/, '');
}

/**
 * What a logged-out task's card and details say: the CLI's own words, then what to do, as the
 * CLI's last check stands (`login`).
 */
export function loggedOutText(
  status: Extract<TaskStatus, { kind: 'logged_out' }>,
  login: LoginState
): { said: string; next: string } {
  const said = status.error.trim().replace(/\.+$/, '') + '.';
  const resume = status.continues
    ? 'Resume continues the same session'
    : 'Resume runs the step again';
  const next =
    login === 'in'
      ? `${shortLabel(status.provider)} checks logged in now. ${resume}.`
      : login === 'unclear'
        ? `Its login could not be checked: Resume to try again, or change this phase's agent.`
        : `Log in, then ${resume.charAt(0).toLowerCase()}${resume.slice(1)}; or change this phase's agent.`;
  return { said, next };
}

/** The CLIs that tasks stopped for a login wait for, each once, sorted. */
export function loggedOutProviders(tasks: Task[]): Provider[] {
  const providers = tasks.flatMap((t) => {
    const status = taskStatus(t);
    return status.kind === 'logged_out' ? [status.provider] : [];
  });
  return [...new Set(providers)].sort();
}

/** Whether the task has an agent or the checks working right now. */
export function isWorking(task: Task): boolean {
  return taskStatus(task).kind === 'working';
}

export const PROVIDER_LABELS: Record<string, string> = {
  claude: 'Claude Code',
  cursor: 'Cursor',
  amp: 'Amp',
  codex: 'Codex',
  gemini: 'Gemini (experimental)',
  mock: 'Mock',
};

/**
 * "Resumes at 15:42" (or "Retrying at …" when the CLI gave no reset time); the day is named when
 * it is not today.
 */
export function rateLimitText(resumesAt: number, estimated: boolean, now = Date.now()): string {
  const at = new Date(resumesAt);
  const time = at.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' });
  const today = new Date(now).toDateString() === at.toDateString();
  const when = today ? time : `${at.toLocaleDateString(undefined, { weekday: 'short' })} ${time}`;
  return `${estimated ? 'Retrying' : 'Resumes'} at ${when}`;
}

/** The status badge's text and color, the same on the card and in the detail view. */
export function statusBadge(status: TaskStatus): { label: string; bg: string } {
  switch (status.kind) {
    case 'working':
      return { label: 'Running', bg: 'var(--color-status-in-progress)' };
    case 'paused':
      return { label: 'Paused', bg: 'var(--color-warning)' };
    case 'interrupted':
      return { label: 'Interrupted', bg: 'var(--color-warning)' };
    case 'failed':
      return { label: 'Failed', bg: 'var(--color-status-blocked)' };
    case 'rate_limited':
      return { label: 'Rate-limited', bg: 'var(--color-warning)' };
    case 'logged_out':
      return { label: 'Logged out', bg: 'var(--color-warning)' };
    case 'needs_reply':
      return { label: 'Your turn', bg: 'var(--color-info)' };
    case 'needs_plan_review':
      return { label: 'Plan ready', bg: 'var(--color-info)' };
    case 'needs_decision':
      return { label: 'Needs you', bg: 'var(--color-warning)' };
    case 'ready':
      return { label: 'Ready', bg: 'var(--color-status-pending)' };
    case 'in_review':
      return { label: 'Review', bg: 'var(--color-info)' };
    case 'done':
      return { label: 'Done', bg: 'var(--color-status-completed)' };
  }
}

/**
 * The repository chips on a workspace task's card: the repositories its work changed once there
 * are any, else the ones the plan named for its subtasks. None for a one-repository project.
 */
export function repoChips(task: Task): string[] {
  if (!isWorkspaceTask(task)) return [];
  const repos = taskRepos(task);
  const changed = changedRepos(task);
  if (changed.length) return changed;
  const planned = new Set((task.subtasks ?? []).flatMap((s) => s.repos ?? []));
  return repos.filter((r) => planned.has(r)).sort();
}

/** One agent as the task details show it: "Claude Code · claude-opus-5-5 · high". */
function agentText(agent: Task['agents']['dev']): string {
  const label = PROVIDER_LABELS[agent.provider] ?? agent.provider;
  return [label, agent.model, agent.mode].filter(Boolean).join(' · ');
}

/**
 * The task's agents for the details view: one line when every phase uses the same agent, else one
 * per phase.
 */
export function agentLines(task: Task): { phase: string | null; text: string }[] {
  const { planning, dev, qa } = task.agents;
  const texts = [agentText(planning), agentText(dev), agentText(qa)];
  if (texts.every((t) => t === texts[0])) return [{ phase: null, text: texts[0] }];
  return [
    { phase: 'Planning', text: texts[0] },
    { phase: 'Development', text: texts[1] },
    { phase: 'QA', text: texts[2] },
  ];
}
