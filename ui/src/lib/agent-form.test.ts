import { describe, expect, it } from 'vitest';
import type { Preflight } from '@/lib/api/types/Preflight';
import type { ProviderInfo } from '@/lib/api/types/ProviderInfo';
import type { Run } from '@/lib/api/types/Run';
import type { Task } from '@/lib/api/types/Task';
import {
  type PhaseDrafts,
  agentsFromDrafts,
  defaultDrafts,
  loadLastDrafts,
  saveLastDrafts,
  sameDrafts,
  agentFromDraft,
  agentLock,
  draftsFromAgents,
  canCreate,
  notReadyText,
  keepLockedPhase,
  splitDrafts,
  mergeDrafts,
  anyInstalled,
  providerChoices,
  defaultProvider,
  formFromTask,
  freshDraft,
  modeHint,
  modeLabel,
  modeOptions,
  modelHint,
  readiness,
  takesMode,
  taskChanges,
} from './agent-form';

function preflight(over: Partial<Preflight> = {}): Preflight {
  return {
    provider: 'claude',
    binary: '/usr/local/bin/claude',
    source: 'path',
    chosen: null,
    otherNode: null,
    version: '1.0.0',
    loggedIn: true,
    problem: null,
    ...over,
  };
}

function info(provider: ProviderInfo['provider'], over: Partial<Preflight> = {}): ProviderInfo {
  return { provider, label: provider, login: null, preflight: preflight({ provider, ...over }) };
}

function task(over: Partial<Task> = {}): Task {
  return {
    schema: 1,
    id: 'task-1',
    title: 'T',
    description: 'D',
    createdAt: 0,
    updatedAt: 0,
    phase: 'planning',
    agents: {
      planning: { provider: 'claude' },
      dev: { provider: 'claude' },
      qa: { provider: 'claude' },
    },
    requirePlanApproval: false,
    planning: { stage: 'not_started' },
    ...over,
  };
}

const run: Run = {
  id: 'r',
  kind: 'plan',
  state: 'running',
  attempt: 1,
  startedAt: 0,
  updatedAt: 0,
};

describe('readiness', () => {
  it('needs the binary, a confirmed login and no problem', () => {
    expect(readiness(preflight())).toEqual({ ready: true, label: 'Ready' });
    expect(readiness(preflight({ binary: null, loggedIn: null, problem: 'not found' })).label).toBe(
      'Not installed'
    );
    expect(readiness(preflight({ loggedIn: false, problem: 'log in' })).label).toBe(
      'Not logged in'
    );
    expect(readiness(preflight({ loggedIn: null, problem: 'could not check' })).label).toBe(
      'Login unknown'
    );
    expect(readiness(preflight({ problem: 'something' })).ready).toBe(false);
  });
});

describe('defaultProvider', () => {
  it('picks the first ready provider in display order', () => {
    expect(
      defaultProvider([info('claude', { loggedIn: false }), info('cursor'), info('amp')])
    ).toBe('cursor');
  });

  it('falls back to the first provider when none is ready, and null when there are none', () => {
    expect(defaultProvider([info('claude', { binary: null }), info('amp', { binary: null })])).toBe(
      'claude'
    );
    expect(defaultProvider([])).toBeNull();
    // An installed CLI that is not logged in beats one that is not installed.
    expect(
      defaultProvider([info('claude', { binary: null }), info('codex', { loggedIn: false })])
    ).toBe('codex');
  });
});

describe('agentFromDraft', () => {
  it('omits empty fields and never invents options', () => {
    expect(agentFromDraft({ provider: 'claude', model: '  ', mode: '' })).toEqual({
      provider: 'claude',
    });
    expect(agentFromDraft({ provider: 'amp', model: '', mode: ' low ' })).toEqual({
      provider: 'amp',
      mode: 'low',
    });
  });

  it('drops mode for providers that ignore it and keeps the effort of Claude Code', () => {
    expect(agentFromDraft({ provider: 'cursor', model: 'gpt-5', mode: 'low' })).toEqual({
      provider: 'cursor',
      model: 'gpt-5',
    });
    expect(agentFromDraft({ provider: 'claude', model: '', mode: 'high' })).toEqual({
      provider: 'claude',
      mode: 'high',
    });
  });

  it('keeps the base options only while the provider is the same', () => {
    const base = { provider: 'claude' as const, options: { permissionMode: 'plan' } };
    expect(agentFromDraft({ provider: 'claude', model: '', mode: '' }, base)).toEqual(base);
    expect(agentFromDraft({ provider: 'amp', model: '', mode: '' }, base)).toEqual({
      provider: 'amp',
    });
  });

  it('is null without a provider', () => {
    expect(agentFromDraft({ provider: null, model: 'x', mode: '' })).toBeNull();
  });
});

describe('effort and mode', () => {
  it('offers each CLI its own levels, and none to Cursor and Gemini', () => {
    expect(modeOptions('claude')).toEqual(['low', 'medium', 'high', 'xhigh', 'max']);
    expect(modeOptions('codex')).toEqual(['minimal', 'low', 'medium', 'high', 'xhigh']);
    expect(modeOptions('amp')).toEqual(['low', 'medium', 'high', 'ultra']);
    expect(takesMode('cursor')).toBe(false);
    expect(takesMode('gemini')).toBe(false);
    expect(modeOptions('cursor')).toEqual([]);
    expect(modeLabel('claude')).toBe('Effort');
    expect(modeLabel('amp')).toBe('Mode');
  });

  it('keeps a saved value the list does not know', () => {
    expect(modeOptions('codex', 'turbo')).toEqual([
      'minimal',
      'low',
      'medium',
      'high',
      'xhigh',
      'turbo',
    ]);
    expect(modeOptions('codex', 'high')).toHaveLength(5);
  });

  it('starts a newly chosen CLI at high where it takes a level', () => {
    expect(freshDraft('claude')).toEqual({ provider: 'claude', model: '', mode: 'high' });
    expect(freshDraft('codex').mode).toBe('high');
    expect(freshDraft('amp').mode).toBe('high');
    expect(freshDraft('cursor').mode).toBe('');
  });

  it('notes the catches: Amp ignores its mode with a model, Cursor puts effort in the model', () => {
    expect(modeHint('amp')).toMatch(/no model is set/);
    expect(modeHint('codex')).toBeNull();
    expect(modelHint('cursor')).toMatch(/part of the model/);
    expect(modelHint('claude')).toBeNull();
  });
});

describe('taskChanges', () => {
  it('is empty for an untouched form', () => {
    const amp = { provider: 'amp' as const, mode: 'low', options: { a: 1 } };
    const t = task({ agents: { planning: amp, dev: amp, qa: amp } });
    expect(taskChanges(t, formFromTask(t))).toEqual({});
  });

  it('sends only the fields that changed, trimmed', () => {
    const t = task();
    const form = formFromTask(t);
    expect(taskChanges(t, { ...form, title: ' New ' })).toEqual({ title: 'New' });
    expect(taskChanges(t, { ...form, description: '' })).toEqual({ description: '' });
    expect(taskChanges(t, { ...form, requirePlanApproval: true })).toEqual({
      requirePlanApproval: true,
    });
    expect(
      taskChanges(t, {
        ...form,
        agents: sameDrafts({ provider: 'claude', model: 'opus', mode: '' }),
      })
    ).toEqual({
      agents: {
        planning: { provider: 'claude', model: 'opus' },
        dev: { provider: 'claude', model: 'opus' },
        qa: { provider: 'claude', model: 'opus' },
      },
    });
  });

  it('keeps the agent of the working phase and sends the others', () => {
    const t = task({ run: { ...run, kind: 'dev' } });
    const form = formFromTask(t);
    expect(
      taskChanges(t, { ...form, agents: sameDrafts({ provider: 'amp', model: '', mode: '' }) })
    ).toEqual({
      agents: {
        planning: { provider: 'amp' },
        dev: t.agents.dev,
        qa: { provider: 'amp' },
      },
    });
    // Only the working phase changed: nothing to send.
    const devOnly = {
      ...form.agents,
      same: false,
      dev: { provider: 'amp' as const, model: '', mode: '' },
    };
    expect(taskChanges(t, { ...form, agents: devOnly })).toEqual({});
  });
});

describe('agentLock', () => {
  it('holds only the working phase', () => {
    expect(agentLock(null)).toBeNull();
    expect(agentLock(run)).toEqual({
      phase: 'planning',
      reason: 'The planning agent cannot change while it is working on this task.',
    });
    expect(agentLock({ ...run, kind: 'subtask_gen', state: 'queued' })?.phase).toBe('planning');
    expect(agentLock({ ...run, kind: 'qa', state: 'done' })?.phase).toBe('qa');
    // The checks run no agent.
    expect(agentLock({ ...run, kind: 'checks' })).toBeNull();
  });

  it('lets a halted step take another agent', () => {
    for (const state of [
      'paused',
      'interrupted',
      'failed',
      'rate_limited',
      'logged_out',
    ] as const) {
      expect(agentLock({ ...run, kind: 'dev', state })).toBeNull();
    }
  });
});

describe('per-phase agents', () => {
  const claudeInfo = (ready: boolean) => ({
    provider: 'claude' as const,
    label: 'Claude Code',
    login: null,
    preflight: {
      provider: 'claude' as const,
      binary: ready ? '/bin/claude' : null,
      source: null,
      chosen: null,
      otherNode: null,
      version: null,
      loggedIn: ready,
      problem: null,
    },
  });
  const mockInfo = {
    provider: 'mock' as const,
    label: 'Mock',
    login: null,
    preflight: { ...claudeInfo(true).preflight, provider: 'mock' as const },
  };

  it('changes only the phase the form changed, keeping the others and their options', () => {
    const t = task({
      agents: {
        planning: { provider: 'claude', model: 'claude-fable-5-2' },
        dev: { provider: 'claude', options: { maxTurns: 40 } },
        qa: { provider: 'claude' },
      },
    });
    const form = formFromTask(t);
    expect(form.agents.same).toBe(false);
    const agents = { ...form.agents, qa: { provider: 'cursor' as const, model: '', mode: '' } };
    expect(taskChanges(t, { ...form, agents })).toEqual({
      agents: {
        planning: { provider: 'claude', model: 'claude-fable-5-2' },
        dev: { provider: 'claude', options: { maxTurns: 40 } },
        qa: { provider: 'cursor' },
      },
    });
    // "Same for all" puts the development agent in every phase.
    expect(agentsFromDrafts({ ...form.agents, same: true })).toEqual({
      planning: { provider: 'claude' },
      dev: { provider: 'claude' },
      qa: { provider: 'claude' },
    });
  });

  it('recommends Fable to plan and review and Opus to develop with Claude Code', () => {
    const d = defaultDrafts([claudeInfo(true), mockInfo], null)!;
    expect(d.same).toBe(false);
    expect([d.planning.model, d.dev.model, d.qa.model]).toEqual([
      'claude-fable-5-2',
      'claude-opus-5-5',
      'claude-fable-5-2',
    ]);
    expect([d.planning.mode, d.dev.mode, d.qa.mode]).toEqual(['high', 'high', 'high']);
    // Another first ready CLI: the same agent everywhere, its default model.
    const other = defaultDrafts([claudeInfo(false), mockInfo], null)!;
    expect(other).toEqual(sameDrafts({ provider: 'mock', model: '', mode: '' }));
  });

  it('starts from the last choice while its CLIs are ready', () => {
    const last = sameDrafts({ provider: 'mock', model: 'm', mode: '' });
    expect(defaultDrafts([claudeInfo(true), mockInfo], last)).toBe(last);
    expect(defaultDrafts([claudeInfo(true)], last)?.dev.provider).toBe('claude');
    // Its CLI logged out since: not reused.
    const claudeLast = sameDrafts({ provider: 'claude', model: '', mode: '' });
    expect(defaultDrafts([claudeInfo(false), mockInfo], claudeLast)?.dev.provider).toBe('mock');
    const store = new Map<string, string>();
    const storage = {
      getItem: (k: string) => store.get(k) ?? null,
      setItem: (k: string, v: string) => void store.set(k, v),
    };
    saveLastDrafts(storage, last);
    expect(loadLastDrafts(storage)).toEqual(last);
    store.set('code-automata-last-agents', '{"same":1}');
    expect(loadLastDrafts(storage)).toBeNull();
    expect(loadLastDrafts(null)).toBeNull();
  });

  it('reads an empty effort in a choice saved before 3.3.8 as high, once', () => {
    const store = new Map<string, string>();
    const storage = {
      getItem: (k: string) => store.get(k) ?? null,
      setItem: (k: string, v: string) => void store.set(k, v),
    };
    const old = {
      same: false,
      planning: { provider: 'claude', model: 'claude-fable-5-2', mode: '' },
      dev: { provider: 'codex', model: '', mode: 'low' },
      qa: { provider: 'cursor', model: '', mode: '' },
    };
    store.set('code-automata-last-agents', JSON.stringify(old));
    const read = loadLastDrafts(storage)!;
    expect(read.planning.mode).toBe('high');
    expect(read.dev.mode).toBe('low');
    expect(read.qa.mode).toBe('');
    // Saved again (3.3.8 on), a deliberate "Default" stays empty.
    saveLastDrafts(storage, { ...read, planning: { ...read.planning, mode: '' } });
    expect(loadLastDrafts(storage)!.planning.mode).toBe('');
  });
});

describe('the phase rows', () => {
  const d = (provider: 'claude' | 'codex' | 'amp', model = '') => ({ provider, model, mode: '' });

  it('offers ready CLIs, then installed ones with why, never ones not installed', () => {
    const list = [
      info('claude'),
      info('codex', { loggedIn: false }),
      info('amp', { binary: null, loggedIn: null }),
    ];
    expect(providerChoices(list, 'claude')).toEqual({
      ready: [{ provider: 'claude', label: 'claude' }],
      notReady: [{ provider: 'codex', label: 'codex: not logged in' }],
    });
    // The current CLI is always there, installed or offered or not.
    expect(providerChoices(list, 'amp').notReady.map((c) => c.provider)).toEqual(['codex', 'amp']);
    expect(providerChoices(list, 'mock').notReady.at(-1)).toEqual({
      provider: 'mock',
      label: 'mock: not offered',
    });
    expect(anyInstalled(list)).toBe(true);
    expect(anyInstalled([info('amp', { binary: null })])).toBe(false);
  });

  it('merges every phase into development and brings the rest back unless changed', () => {
    const drafts: PhaseDrafts = {
      same: false,
      planning: d('claude', 'f'),
      dev: d('claude', 'o'),
      qa: d('codex'),
    };
    const { merged, kept } = mergeDrafts(drafts);
    expect(merged).toEqual(sameDrafts(d('claude', 'o')));
    expect(splitDrafts(merged, kept, false)).toEqual(drafts);
    const changed = sameDrafts(d('amp'));
    expect(splitDrafts(changed, kept, true)).toEqual({ ...changed, same: false });
    // Opened ticked: there is nothing kept, so each phase gets the one choice.
    expect(splitDrafts(merged, null, false)).toEqual({ ...merged, same: false });
  });
});

describe('the edit dialog under a lock', () => {
  const d = (provider: 'claude' | 'codex', model = '') => ({ provider, model, mode: '' });
  const agents = {
    planning: { provider: 'claude' as const, model: 'f' },
    dev: { provider: 'claude' as const, model: 'o' },
    qa: { provider: 'claude' as const, model: 'f' },
  };
  const lock = { phase: 'dev' as const, reason: 'r' };

  it('puts back a change to the phase whose step started', () => {
    const drafts: PhaseDrafts = {
      same: false,
      planning: d('claude', 'f'),
      dev: d('codex'),
      qa: d('codex'),
    };
    const kept = keepLockedPhase(drafts, agents, lock);
    expect(kept.undone).toBe(true);
    expect(kept.drafts).toEqual({ ...drafts, dev: d('claude', 'o') });
    expect(keepLockedPhase(kept.drafts, agents, lock).undone).toBe(false);
    expect(keepLockedPhase(drafts, agents, null)).toEqual({ drafts, undone: false });
    // One agent for every phase: all of them, as the task has them.
    const merged = sameDrafts(d('codex'));
    expect(keepLockedPhase(merged, agents, lock).drafts).toEqual(draftsFromAgents(agents));
    // Ticked onto the working phase's own agent: a real change for the others, kept.
    const ontoDev = sameDrafts(d('claude', 'o'));
    expect(keepLockedPhase(ontoDev, agents, lock)).toEqual({ drafts: ontoDev, undone: false });
  });

  it('does not compare the locked phase, so an untouched form sends nothing', () => {
    const odd = { ...agents, dev: { provider: 'claude' as const, model: '', mode: '' } };
    const t = task({ agents: odd, run: { ...run, kind: 'dev' } });
    expect(taskChanges(t, formFromTask(t))).toEqual({});
  });
});

describe('the rows say why a CLI is not ready', () => {
  it('names the reason, softly where it is only unknown', () => {
    expect(notReadyText(info('claude'), 'claude')).toBeNull();
    expect(notReadyText(info('codex', { loggedIn: false }), 'codex')).toBe(
      'codex is not logged in. Its runs will fail until it is.'
    );
    expect(notReadyText(info('codex', { loggedIn: null }), 'codex')).toBe(
      "codex's login could not be checked; it may still work."
    );
    expect(notReadyText(info('codex', { binary: null }), 'codex')).toBe(
      'codex is not installed: choose its file above.'
    );
    expect(notReadyText(undefined, 'mock')).toBe('mock is not offered here: choose another CLI.');
  });

  it('creates a task only with a title, agents and an installed CLI', () => {
    const agents = {
      planning: { provider: 'claude' as const },
      dev: { provider: 'claude' as const },
      qa: { provider: 'claude' as const },
    };
    expect(canCreate('T', agents, [info('claude')])).toBe(true);
    expect(canCreate(' ', agents, [info('claude')])).toBe(false);
    expect(canCreate('T', null, [info('claude')])).toBe(false);
    expect(canCreate('T', agents, [info('claude', { binary: null })])).toBe(false);
    expect(canCreate('T', agents, null)).toBe(false);
  });
});
