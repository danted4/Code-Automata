import { describe, expect, it } from 'vitest';
import type { PromptDefaults } from '@/lib/api/types/PromptDefaults';
import type { RepoChecks } from '@/lib/api/types/RepoChecks';
import type { Settings } from '@/lib/api/types/Settings';
import {
  EMPTY_MCP_ROW,
  mcpDroppedLines,
  mcpDroppedToast,
  memoryAddedLines,
  memoryNote,
  type McpRow,
  checkSourceText,
  checksMode,
  fromForm,
  hasErrors,
  isFormDirty,
  toForm,
  validateForm,
  withChecksMode,
} from './settings-form';

const defaults: PromptDefaults = {
  plan: 'PLAN {{task}}',
  subtasks: 'SUBTASKS {{plan}}',
  discussion: 'GRILL',
  review: 'REVIEW',
};

function settings(over: Partial<Settings> = {}): Settings {
  return {
    schema: 1,
    maxConcurrentAgents: 12,
    timeouts: { idleMinutes: 10, toolMinutes: 30, totalMinutes: 120, checkMinutes: 10 },
    reworkLimit: 2,
    triageOnResume: false,
    useProjectMemory: true,
    ...over,
  };
}

function save(s: Settings, edit: (f: ReturnType<typeof toForm>) => void = () => {}) {
  const form = toForm(s, defaults);
  edit(form);
  return fromForm(form, s, defaults);
}

describe('checks mode', () => {
  it('maps null, [] and a list', () => {
    expect(checksMode(null)).toBe('auto');
    expect(checksMode(undefined)).toBe('auto');
    expect(checksMode([])).toBe('none');
    expect(checksMode([{ name: 'lint', command: 'yarn lint' }])).toBe('custom');
  });

  it('round-trips each mode', () => {
    expect(save(settings())).toEqual({ settings: settings() });
    expect(save(settings({ checks: [] }))).toEqual({ settings: settings({ checks: [] }) });
    const list = [{ name: 'lint', command: 'yarn lint' }];
    expect(save(settings({ checks: list }))).toEqual({ settings: settings({ checks: list }) });
  });

  it('starts a blank row when switching to custom with no list, and keeps a list across modes', () => {
    const form = withChecksMode(toForm(settings(), defaults), 'custom');
    expect(form.checks).toEqual([{ name: '', command: '' }]);
    expect(validateForm(form).checks).toBe('Every check needs a name and a command.');

    const custom = toForm(settings({ checks: [{ name: 'a', command: 'b' }] }), defaults);
    const back = withChecksMode(withChecksMode(custom, 'auto'), 'custom');
    expect(back.checks).toEqual([{ name: 'a', command: 'b' }]);
  });

  it('refuses an empty custom list and sends none for auto', () => {
    const form = { ...toForm(settings(), defaults), checksMode: 'custom' as const };
    expect(validateForm(form).checks).toMatch(/No checks/);
    const r = save(settings({ checks: [{ name: 'a', command: 'b' }] }), (f) => {
      f.checksMode = 'auto';
    });
    expect('settings' in r && 'checks' in r.settings).toBe(false);
  });

  it('trims names and commands', () => {
    const r = save(settings({ checks: [{ name: 'a', command: 'b' }] }), (f) => {
      f.checks = [{ name: ' lint ', command: ' yarn lint ' }];
    });
    expect(r).toEqual({ settings: settings({ checks: [{ name: 'lint', command: 'yarn lint' }] }) });
  });
});

describe('numbers', () => {
  it('requires a positive whole concurrency', () => {
    for (const bad of ['0', '-1', '1.5', '', 'x']) {
      const form = { ...toForm(settings(), defaults), maxConcurrentAgents: bad };
      expect(validateForm(form).maxConcurrentAgents).toBeDefined();
    }
    const r = save(settings(), (f) => (f.maxConcurrentAgents = ' 4 '));
    expect('settings' in r && r.settings.maxConcurrentAgents).toBe(4);
  });

  it('allows a rework limit of 0', () => {
    const r = save(settings(), (f) => (f.reworkLimit = '0'));
    expect('settings' in r && r.settings.reworkLimit).toBe(0);
    const form = { ...toForm(settings(), defaults), reworkLimit: '-1' };
    expect(validateForm(form).reworkLimit).toBeDefined();
    const blank = save(settings(), (f) => (f.reworkLimit = ' '));
    expect('settings' in blank && blank.settings.reworkLimit).toBeNull();
    expect(toForm({ ...settings(), reworkLimit: null }, defaults).reworkLimit).toBe('');
  });

  it('accepts fractional timeouts within the server bounds', () => {
    const r = save(settings(), (f) => (f.timeouts.idle = '0.5'));
    expect('settings' in r && r.settings.timeouts.idleMinutes).toBe(0.5);
    const dot = save(settings(), (f) => (f.timeouts.idle = '.5'));
    expect('settings' in dot && dot.settings.timeouts.idleMinutes).toBe(0.5);
    for (const bad of ['0', '-2', '1441', '', 'abc', 'Infinity', '0x10', '1e2', '1.2.3']) {
      const form = toForm(settings(), defaults);
      form.timeouts.check = bad;
      const errors = validateForm(form);
      expect(errors.timeouts?.check).toBeDefined();
      expect(hasErrors(errors)).toBe(true);
    }
  });
});

describe('prompts', () => {
  it('prefills overrides, or the defaults when unset', () => {
    expect(toForm(settings(), defaults).prompts).toEqual(defaults);
    const form = toForm(settings({ prompts: { plan: 'MINE' } }), defaults);
    expect(form.prompts).toEqual({ ...defaults, plan: 'MINE' });
  });

  it('omits a prompt equal to its default', () => {
    const r = save(
      settings({ prompts: { plan: 'MINE' } }),
      (f) => (f.prompts.plan = defaults.plan)
    );
    expect(r).toEqual({ settings: settings() });
  });

  it('saves the pull request host only when it is not detected', () => {
    expect(toForm(settings(), defaults).pullRequestHost).toBe('detect');
    expect(save(settings(), (f) => (f.pullRequestHost = 'gitlab'))).toEqual({
      settings: settings({ pullRequestHost: 'gitlab' }),
    });
    const set = settings({ pullRequestHost: 'other' });
    expect(save(set)).toEqual({ settings: set });
    expect(save(set, (f) => (f.pullRequestHost = 'detect'))).toEqual({ settings: settings() });
  });

  it('keeps an edited prompt', () => {
    const r = save(settings(), (f) => (f.prompts.subtasks = 'Custom'));
    expect(r).toEqual({ settings: settings({ prompts: { subtasks: 'Custom' } }) });
  });

  it('refuses an empty prompt', () => {
    const form = toForm(settings(), defaults);
    form.prompts.plan = '  ';
    form.prompts.discussion = '';
    form.prompts.review = ' ';
    const errors = validateForm(form);
    expect(errors.promptPlan).toBeDefined();
    expect(errors.promptDiscussion).toBeDefined();
    expect(errors.promptReview).toBeDefined();
  });

  it('saves the discussion and review methods only when changed', () => {
    const r = save(settings(), (f) => {
      f.prompts.discussion = 'Ask about money first.';
      f.prompts.review = defaults.review;
    });
    expect(r).toEqual({
      settings: settings({ prompts: { discussion: 'Ask about money first.' } }),
    });
  });
});

describe('schema and dirty state', () => {
  it('keeps the loaded schema', () => {
    const r = save(settings({ schema: 7 }));
    expect('settings' in r && r.settings.schema).toBe(7);
  });

  it('is clean when unchanged or retyped, dirty when changed', () => {
    const s = settings();
    const form = toForm(s, defaults);
    expect(isFormDirty(form, s, defaults)).toBe(false);
    expect(isFormDirty({ ...form, maxConcurrentAgents: '12 ' }, s, defaults)).toBe(false);
    expect(isFormDirty({ ...form, triageOnResume: true }, s, defaults)).toBe(true);
    expect(isFormDirty({ ...form, reworkLimit: '' }, s, defaults)).toBe(true);
    expect(isFormDirty(withChecksMode(form, 'none'), s, defaults)).toBe(true);
  });
});

describe('workspace repositories', () => {
  const defaults = { plan: 'P', subtasks: 'S', discussion: 'G', review: 'R' };
  const base: Settings = {
    schema: 1,
    maxConcurrentAgents: 12,
    timeouts: { idleMinutes: 10, toolMinutes: 30, totalMinutes: 120, checkMinutes: 10 },
    reworkLimit: 2,
    triageOnResume: false,
    useProjectMemory: true,
    repos: {
      web: { checks: [{ name: 'lint', command: 'yarn lint' }] },
      gone: { pullRequestHost: 'gitlab' },
    },
  };

  it('has a row per repository, keeping one the settings name that is gone', () => {
    const form = toForm(base, defaults, ['api', 'web']);
    expect(Object.keys(form.repos)).toEqual(['api', 'gone', 'web']);
    expect(form.repos.api).toEqual({ checksMode: 'auto', checks: [], pullRequestHost: 'detect' });
    expect(form.repos.web.checksMode).toBe('custom');
    expect(form.repos.gone.pullRequestHost).toBe('gitlab');
    expect(isFormDirty(form, base, defaults)).toBe(false);
  });

  it('saves only repositories with something set', () => {
    const form = toForm(base, defaults, ['api', 'web']);
    form.repos.api = { ...form.repos.api, checksMode: 'none', pullRequestHost: 'github' };
    form.repos.web = { ...form.repos.web, checksMode: 'auto' };
    expect(isFormDirty(form, base, defaults)).toBe(true);
    const out = fromForm(form, base, defaults);
    expect('settings' in out && out.settings.repos).toEqual({
      api: { checks: [], pullRequestHost: 'github' },
      gone: { pullRequestHost: 'gitlab' },
    });
  });

  it('names the repository whose checks are incomplete', () => {
    const form = toForm(base, defaults, ['api', 'web']);
    form.repos.api = {
      checksMode: 'custom',
      checks: [{ name: '', command: 'x' }],
      pullRequestHost: 'detect',
    };
    const out = fromForm(form, base, defaults);
    expect('errors' in out && out.errors.repoChecks).toEqual({
      api: 'Every check needs a name and a command.',
    });
  });
});

describe('checkSourceText', () => {
  it('says where the commands come from', () => {
    const c = (source: RepoChecks['source'], commands: string[]): RepoChecks => ({
      repo: 'api',
      source,
      commands: commands.map((command) => ({ name: command, command })),
    });
    expect(checkSourceText(c('detected', ['yarn lint']))).toBe('Now: yarn lint (detected)');
    expect(checkSourceText(c('detected', []))).toBe('Now: none detected');
    expect(checkSourceText(c('repo', ['make test']))).toBe(
      "Now: make test (the repository's own settings)"
    );
    expect(checkSourceText(c('workspace', []))).toBe('Now: none (these settings)');
    expect(checkSourceText(undefined)).toBe('Not in the workspace now.');
  });
});

describe('MCP servers', () => {
  it('round-trip through the form rows', () => {
    const mcpServers = {
      browser: {
        type: 'stdio' as const,
        command: 'npx',
        args: ['-y', '@playwright/mcp'],
        env: { TOKEN: 'a=b' },
      },
      docs: { type: 'http' as const, url: 'https://d/mcp', headers: { Authorization: 'Bearer x' } },
    };
    const s = settings({ mcpServers });
    const form = toForm(s, defaults);
    expect(form.mcp.map((r) => r.name)).toEqual(['browser', 'docs']);
    expect(form.mcp[0].args).toBe('-y\n@playwright/mcp');
    const saved = fromForm(form, s, defaults);
    expect('settings' in saved && saved.settings.mcpServers).toEqual(mcpServers);
    expect(isFormDirty(form, s, defaults)).toBe(false);
  });

  it('keeps a saved server exactly while its row is not edited', () => {
    // Text rows would lose the empty argument and split the one with a line break.
    const mcpServers = {
      odd: {
        type: 'stdio' as const,
        command: 'sh',
        args: ['-c', 'line1\nline2', '--prefix', ''],
        env: { bad: ' spaced ' },
      },
    };
    const s = settings({ mcpServers });
    const form = toForm(s, defaults);
    const saved = fromForm({ ...form, reworkLimit: '3' }, s, defaults);
    expect('settings' in saved && saved.settings.mcpServers).toEqual(mcpServers);
    expect(isFormDirty(form, s, defaults)).toBe(false);
    // Once edited, the row is what it says.
    const edited = { ...form.mcp[0], command: 'bash' };
    const after = fromForm({ ...form, mcp: [edited] }, s, defaults);
    expect('settings' in after && after.settings.mcpServers?.odd).toMatchObject({
      command: 'bash',
      env: { bad: 'spaced' },
    });
  });

  it('says what is wrong with a row', () => {
    const form = toForm(settings(), defaults);
    const row: McpRow = { ...EMPTY_MCP_ROW, name: 'a' };
    const check = (over: Partial<McpRow>) =>
      validateForm({ ...form, mcp: [{ ...row, ...over }] }).mcp?.[0];
    expect(check({})).toMatch(/command/);
    expect(check({ command: 'x', name: 'a.b' })).toMatch(/name/);
    expect(check({ command: 'x', env: 'NOEQUALS' })).toMatch(/NAME=value/);
    expect(check({ type: 'http' })).toMatch(/address/);
    expect(check({ command: 'x' })).toBeUndefined();
    const two = validateForm({
      ...form,
      mcp: [
        { ...row, command: 'x' },
        { ...row, command: 'y' },
      ],
    });
    expect(two.mcp?.[1]).toMatch(/Two servers/);
  });

  it('are kept as they are when the form saves', () => {
    const mcpServers = { docs: { type: 'http' as const, url: 'https://d/mcp' } };
    const saved = save(settings({ mcpServers }), (f) => {
      f.reworkLimit = '3';
    });
    expect('settings' in saved && saved.settings.mcpServers).toEqual(mcpServers);
  });
});

describe('memoryNote', () => {
  it('gives the size and says when prompts get only part', () => {
    expect(memoryNote({ text: '', bytes: 0, truncated: false })).toBe('Empty.');
    expect(memoryNote({ text: 'x', bytes: 300, truncated: false })).toMatch(/300 bytes.*all of it/);
    expect(memoryNote({ text: 'x', bytes: 20480, truncated: true })).toMatch(/20\.0 KB.*prune/);
  });
});

describe('memoryAddedLines', () => {
  it('lists appended lines in file order', () => {
    expect(memoryAddedLines('- a\n', '- a\n- b\n- c\n')).toEqual(['- b', '- c']);
    expect(memoryAddedLines('', '- a\n')).toEqual(['- a']);
  });

  it('ignores blank lines', () => {
    expect(memoryAddedLines('- a\n', '- a\n\n   \n- b\n\n')).toEqual(['- b']);
  });

  it('counts repeated lines', () => {
    expect(memoryAddedLines('- a\n', '- a\n- b\n- a\n')).toEqual(['- b', '- a']);
    expect(memoryAddedLines('- a\n- a\n', '- a\n- a\n')).toEqual([]);
  });

  it('gives nothing for a removed line and only the new one for a changed line', () => {
    expect(memoryAddedLines('- a\n- b\n', '- a\n')).toEqual([]);
    expect(memoryAddedLines('- a\n- b\n', '- a\n- B\n')).toEqual(['- B']);
  });
});

describe('mcpDroppedLines', () => {
  it('names the server, the variable and the reason', () => {
    expect(
      mcpDroppedLines([
        { server: 'git', variable: 'SSH_AUTH_SOCK', reason: 'SSH_AUTH_SOCK may not be set.' },
        { server: 'bad.name', variable: null, reason: 'Bad name.' },
      ])
    ).toEqual([
      'Server git: variable SSH_AUTH_SOCK was left out. SSH_AUTH_SOCK may not be set.',
      'Server bad.name was left out. Bad name.',
    ]);
  });

  it('gives nothing for an empty list', () => {
    expect(mcpDroppedLines([])).toEqual([]);
  });
});

describe('mcpDroppedToast', () => {
  const one = { server: 'x', variable: null, reason: 'r' };

  it('is null when nothing was left out', () => {
    expect(mcpDroppedToast([])).toBeNull();
  });

  it('uses the singular for one', () => {
    expect(mcpDroppedToast([one])).toBe(
      '1 MCP setting is no longer allowed and was left out. See Settings → MCP servers for agents.'
    );
  });

  it('counts several', () => {
    expect(mcpDroppedToast([one, { ...one, variable: 'V' }])).toBe(
      '2 MCP settings are no longer allowed and were left out. See Settings → MCP servers for agents.'
    );
  });
});
