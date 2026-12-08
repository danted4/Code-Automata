/**
 * Rules behind the new-task and edit-task forms: provider readiness, the default agent, turning
 * the form into an `AgentConfig`, and the patch an edit sends. Pure, so the modals only render.
 */

import type { AgentConfig } from '@/lib/api/types/AgentConfig';
import type { PhaseAgents } from '@/lib/api/types/PhaseAgents';
import type { Preflight } from '@/lib/api/types/Preflight';
import type { Provider } from '@/lib/api/types/Provider';
import type { ProviderInfo } from '@/lib/api/types/ProviderInfo';
import type { Run } from '@/lib/api/types/Run';
import type { Task } from '@/lib/api/types/Task';
import { RUN_PHASE } from '@/lib/task-view';

/** The agent part of a form, as typed. `provider` is null until the providers have loaded. */
export type AgentDraft = { provider: Provider | null; model: string; mode: string };

/**
 * The values each provider's `mode` takes: Claude Code's and Codex's effort, Amp's mode. Cursor's
 * effort is part of its model id and Gemini takes none, so they have no mode.
 */
const MODE_OPTIONS: Partial<Record<Provider, string[]>> = {
  claude: ['low', 'medium', 'high', 'xhigh', 'max'],
  codex: ['minimal', 'low', 'medium', 'high', 'xhigh'],
  amp: ['low', 'medium', 'high', 'ultra'],
};

/** A new choice's mode where the provider takes one: never `xhigh` or `max`. */
export const DEFAULT_MODE = 'high';

export function takesMode(provider: Provider | null): boolean {
  return provider !== null && MODE_OPTIONS[provider] !== undefined;
}

/** The values offered for the provider's mode, plus `current` when it is not one of them. */
export function modeOptions(provider: Provider | null, current = ''): string[] {
  const options = (provider && MODE_OPTIONS[provider]) || [];
  return current && !options.includes(current) ? [...options, current] : options;
}

/** What the mode is called for the provider: effort for Claude Code and Codex, Amp's mode. */
export function modeLabel(provider: Provider | null): string {
  return provider === 'amp' ? 'Mode' : 'Effort';
}

/** A note under the mode select, where the provider's mode has a catch. */
export function modeHint(provider: Provider | null): string | null {
  return provider === 'amp'
    ? 'Used only when no model is set. A resumed Amp thread keeps the mode it started with.'
    : null;
}

/** A note under the model select, where the model also decides the effort. */
export function modelHint(provider: Provider | null): string | null {
  return provider === 'cursor'
    ? "Cursor's effort is part of the model (for example -high or -thinking)."
    : null;
}

/** A fresh draft for a newly chosen provider: no model, the default mode where it takes one. */
export function freshDraft(provider: Provider): AgentDraft {
  return { provider, model: '', mode: takesMode(provider) ? DEFAULT_MODE : '' };
}

export type Readiness = { ready: boolean; label: string };

/** Same rule as the server's `Preflight::ready`: installed, logged in, nothing to fix. */
export function readiness(p: Preflight): Readiness {
  if (p.binary !== null && p.loggedIn === true && p.problem === null) {
    return { ready: true, label: 'Ready' };
  }
  if (p.binary === null) return { ready: false, label: 'Not installed' };
  if (p.loggedIn === false) return { ready: false, label: 'Not logged in' };
  if (p.loggedIn === null) return { ready: false, label: 'Login unknown' };
  return { ready: false, label: 'Not ready' };
}

/** One CLI in a phase row's dropdown: its name, and why it is not ready when it is not. */
export type ProviderChoice = { provider: Provider; label: string };

/**
 * A phase row's CLI dropdown: the ready CLIs, then the ones that are not (each with why: a check
 * that reads the login wrong must not block a CLI that works). CLIs not installed are left out
 * (they are chosen in the grid), except `current`, which is always listed, so a select never
 * shows another CLI than the task has (one not installed, or no longer offered).
 */
export function providerChoices(
  providers: ProviderInfo[],
  current: Provider | null
): { ready: ProviderChoice[]; notReady: ProviderChoice[] } {
  const ready: ProviderChoice[] = [];
  const notReady: ProviderChoice[] = [];
  for (const p of providers) {
    const r = readiness(p.preflight);
    if (r.ready) ready.push({ provider: p.provider, label: p.label });
    else if (p.preflight.binary !== null || p.provider === current) {
      notReady.push({ provider: p.provider, label: `${p.label}: ${r.label.toLowerCase()}` });
    }
  }
  if (current && !providers.some((p) => p.provider === current)) {
    notReady.push({ provider: current, label: `${current}: not offered` });
  }
  return { ready, notReady };
}

/**
 * What a row says when its CLI is not ready: why, and how sure that is (a login that could not be
 * read may still work). Null when it is ready.
 */
export function notReadyText(info: ProviderInfo | undefined, provider: Provider): string | null {
  const name = (info?.label ?? provider).replace(/ \(experimental\)$/, '');
  if (!info) return `${name} is not offered here: choose another CLI.`;
  const p = info.preflight;
  if (readiness(p).ready) return null;
  if (p.binary === null) return `${name} is not installed: choose its file above.`;
  if (p.loggedIn === false) return `${name} is not logged in. Its runs will fail until it is.`;
  if (p.loggedIn === null) return `${name}'s login could not be checked; it may still work.`;
  return `${name} has a problem: see its tile above.`;
}

/** Whether a new task can be created: a title, an agent for every phase, a CLI installed. */
export function canCreate(
  title: string,
  agents: PhaseAgents | null,
  providers: ProviderInfo[] | null
): boolean {
  return title.trim() !== '' && agents !== null && !!providers && anyInstalled(providers);
}

/** Whether any CLI is installed: without one the rows cannot choose anything. */
export function anyInstalled(providers: ProviderInfo[]): boolean {
  return providers.some((p) => p.preflight.binary !== null);
}

/** The first ready provider, else the first installed one, else the first offered, else null. */
export function defaultProvider(providers: ProviderInfo[]): Provider | null {
  const ready = providers.find((p) => readiness(p.preflight).ready);
  const installed = providers.find((p) => p.preflight.binary !== null);
  return (ready ?? installed ?? providers[0])?.provider ?? null;
}

export function draftFromAgent(agent: AgentConfig): AgentDraft {
  return { provider: agent.provider, model: agent.model ?? '', mode: agent.mode ?? '' };
}

/**
 * The agent config a draft stands for, with empty fields left out. `base` is the task's current
 * agent: its `options` are kept while the provider stays the same (the form does not edit them).
 */
export function agentFromDraft(draft: AgentDraft, base?: AgentConfig): AgentConfig | null {
  if (!draft.provider) return null;
  const agent: AgentConfig = { provider: draft.provider };
  const model = draft.model.trim();
  const mode = draft.mode.trim();
  if (model) agent.model = model;
  if (mode && takesMode(draft.provider)) agent.mode = mode;
  if (base && base.provider === draft.provider && base.options) agent.options = base.options;
  return agent;
}

function sameAgent(a: AgentConfig, b: AgentConfig): boolean {
  return (
    a.provider === b.provider &&
    (a.model ?? null) === (b.model ?? null) &&
    (a.mode ?? null) === (b.mode ?? null) &&
    JSON.stringify(a.options ?? null) === JSON.stringify(b.options ?? null)
  );
}

/**
 * Which phase's agent cannot change now, and why: the phase whose step is working (queued,
 * running, or its result being recorded), as the engine decides (`patch_task`). Every other
 * phase's agent can change, and so can a halted step's (it resumes with the new one). The checks
 * run no agent, so they hold none.
 */
export type AgentLock = { phase: AgentPhase; reason: string };

export function agentLock(run: Run | null | undefined): AgentLock | null {
  if (!run || run.kind === 'checks') return null;
  if (run.state !== 'queued' && run.state !== 'running' && run.state !== 'done') return null;
  const phase = RUN_PHASE[run.kind];
  return {
    phase,
    reason: `The ${AGENT_PHASE_LABELS[phase].toLowerCase()} agent cannot change while it is working on this task.`,
  };
}

/** The task's phases, each with its own agent. */
export type AgentPhase = 'planning' | 'dev' | 'qa';

export const AGENT_PHASES: AgentPhase[] = ['planning', 'dev', 'qa'];

export const AGENT_PHASE_LABELS: Record<AgentPhase, string> = {
  planning: 'Planning',
  dev: 'Development',
  qa: 'QA review',
};

/** The agent part of the task forms: one draft per phase, or one for all (`same`). */
export type PhaseDrafts = { same: boolean } & Record<AgentPhase, AgentDraft>;

function sameDraft(a: AgentDraft, b: AgentDraft): boolean {
  return a.provider === b.provider && a.model === b.model && a.mode === b.mode;
}

export function draftsFromAgents(agents: PhaseAgents): PhaseDrafts {
  const drafts = {
    planning: draftFromAgent(agents.planning),
    dev: draftFromAgent(agents.dev),
    qa: draftFromAgent(agents.qa),
  };
  const same = sameDraft(drafts.planning, drafts.dev) && sameDraft(drafts.qa, drafts.dev);
  return { same, ...drafts };
}

/** All three phases on one draft. */
export function sameDrafts(draft: AgentDraft): PhaseDrafts {
  return { same: true, planning: draft, dev: draft, qa: draft };
}

/**
 * Ticking "the same agent for all phases": every phase takes development's choice. `kept` is
 * what the rows held, so unticking can bring it back.
 */
export function mergeDrafts(drafts: PhaseDrafts): { merged: PhaseDrafts; kept: PhaseDrafts } {
  return { merged: sameDrafts(drafts.dev), kept: drafts };
}

/**
 * Unticking it: the per-phase choices held before ticking, unless the merged row was changed
 * meanwhile (`changed`), when every phase starts from that new choice.
 */
export function splitDrafts(
  drafts: PhaseDrafts,
  kept: PhaseDrafts | null,
  changed: boolean
): PhaseDrafts {
  if (kept && !changed) return { ...kept, same: false };
  return { ...drafts, same: false };
}

/** The draft each phase uses: the development one for all when `same`. */
export function effectiveDraft(drafts: PhaseDrafts, phase: AgentPhase): AgentDraft {
  return drafts.same ? drafts.dev : drafts[phase];
}

/**
 * The agents the drafts stand for; null until every phase has a provider. `base` keeps each
 * phase's `options` while its provider stays the same.
 */
export function agentsFromDrafts(drafts: PhaseDrafts, base?: PhaseAgents): PhaseAgents | null {
  const one = (phase: AgentPhase) => agentFromDraft(effectiveDraft(drafts, phase), base?.[phase]);
  const planning = one('planning');
  const dev = one('dev');
  const qa = one('qa');
  return planning && dev && qa ? { planning, dev, qa } : null;
}

/** The recommended models per phase: Fable 5.2 to plan and review, Opus 5.5 to develop. */
const CLAUDE_RECOMMENDED: Record<AgentPhase, string> = {
  planning: 'claude-fable-5-2',
  dev: 'claude-opus-5-5',
  qa: 'claude-fable-5-2',
};

/**
 * A new task's drafts: the last choice while every phase's CLI is still ready, else the first
 * ready CLI. For Claude Code that is the recommended model per phase, the user's choice for 3.2.
 * Claude Code cannot list its models, so nothing here knows whether a login has them: a run that
 * fails says which model it used, and the dialog changes it.
 */
export function defaultDrafts(
  providers: ProviderInfo[],
  last: PhaseDrafts | null
): PhaseDrafts | null {
  const ready = new Set(
    providers.filter((p) => readiness(p.preflight).ready).map((p) => p.provider)
  );
  if (
    last &&
    AGENT_PHASES.every((ph) => {
      const p = effectiveDraft(last, ph).provider;
      return p !== null && ready.has(p);
    })
  ) {
    return last;
  }
  const provider = defaultProvider(providers);
  if (!provider) return null;
  if (provider === 'claude') {
    const draft = (phase: AgentPhase): AgentDraft => ({
      ...freshDraft(provider),
      model: CLAUDE_RECOMMENDED[phase],
    });
    return { same: false, planning: draft('planning'), dev: draft('dev'), qa: draft('qa') };
  }
  return sameDrafts(freshDraft(provider));
}

const LAST_KEY = 'code-automata-last-agents';

/**
 * The version of the saved last choice. Before 2 (3.3.8) Claude Code had no mode at all and
 * Codex's and Amp's were rarely typed, so an empty mode there was never a choice: it reads as
 * the default.
 */
const LAST_VERSION = 2;

/** The last choice made in the new-task form, kept in this browser. */
export function loadLastDrafts(storage: Pick<Storage, 'getItem'> | null): PhaseDrafts | null {
  try {
    const raw = storage?.getItem(LAST_KEY);
    if (!raw) return null;
    const { v, ...value } = JSON.parse(raw) as PhaseDrafts & { v?: number };
    const ok = (d: unknown): d is AgentDraft =>
      typeof d === 'object' &&
      d !== null &&
      typeof (d as AgentDraft).model === 'string' &&
      typeof (d as AgentDraft).mode === 'string';
    if (typeof value.same !== 'boolean' || !AGENT_PHASES.every((ph) => ok(value[ph]))) {
      return null;
    }
    if ((v ?? 1) >= LAST_VERSION) return value;
    const upgrade = (d: AgentDraft): AgentDraft =>
      d.mode === '' && takesMode(d.provider) ? { ...d, mode: DEFAULT_MODE } : d;
    return {
      same: value.same,
      planning: upgrade(value.planning),
      dev: upgrade(value.dev),
      qa: upgrade(value.qa),
    };
  } catch {
    return null;
  }
}

export function saveLastDrafts(storage: Pick<Storage, 'setItem'> | null, drafts: PhaseDrafts) {
  try {
    storage?.setItem(LAST_KEY, JSON.stringify({ ...drafts, v: LAST_VERSION }));
  } catch {
    // Storage full or off: the next form starts from the defaults.
  }
}

export type TaskForm = {
  title: string;
  description: string;
  agents: PhaseDrafts;
  requirePlanApproval: boolean;
};

export function formFromTask(task: Task): TaskForm {
  return {
    title: task.title,
    description: task.description ?? '',
    agents: draftsFromAgents(task.agents),
    requirePlanApproval: task.requirePlanApproval,
  };
}

export type TaskPatch = Partial<
  Pick<Task, 'title' | 'description' | 'agents' | 'requirePlanApproval'>
>;

/**
 * The fields of `form` that differ from `task`. The agents are compared after both sides go
 * through the same normalisation, so an untouched form never produces an agent change; the phase
 * whose step is working keeps its agent (`agentLock`).
 */
export function taskChanges(task: Task, form: TaskForm): TaskPatch {
  const changes: TaskPatch = {};
  const title = form.title.trim();
  if (title !== task.title) changes.title = title;
  const description = form.description.trim();
  if (description !== (task.description ?? '').trim()) changes.description = description;
  if (form.requirePlanApproval !== task.requirePlanApproval) {
    changes.requirePlanApproval = form.requirePlanApproval;
  }
  const next = agentsFromDrafts(form.agents, task.agents);
  const current = agentsFromDrafts(draftsFromAgents(task.agents), task.agents);
  // The working phase keeps the agent it runs with, whatever the form shows, and is not compared.
  const lock = agentLock(task.run);
  const free = AGENT_PHASES.filter((ph) => ph !== lock?.phase);
  if (next && current && free.some((ph) => !sameAgent(next[ph], current[ph]))) {
    if (lock) next[lock.phase] = task.agents[lock.phase];
    changes.agents = next;
  }
  return changes;
}

/**
 * The form's agents with the working phase put back as the task has it (all of them while one
 * agent stands for every phase), and whether that undid a change: the step started while the
 * dialog was open.
 */
export function keepLockedPhase(
  drafts: PhaseDrafts,
  agents: PhaseAgents,
  lock: AgentLock | null
): { drafts: PhaseDrafts; undone: boolean } {
  if (!lock) return { drafts, undone: false };
  const task = draftsFromAgents(agents);
  if (drafts.same) {
    const undone = AGENT_PHASES.some((ph) => !sameDraft(drafts[ph], task[ph]));
    return { drafts: undone ? task : drafts, undone };
  }
  const undone = !sameDraft(drafts[lock.phase], task[lock.phase]);
  return { drafts: undone ? { ...drafts, [lock.phase]: task[lock.phase] } : drafts, undone };
}
