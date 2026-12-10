// @vitest-environment jsdom
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import type { Preflight } from '@/lib/api/types/Preflight';
import type { ProviderInfo } from '@/lib/api/types/ProviderInfo';
import { sameDrafts, type PhaseDrafts } from '@/lib/agent-form';
import { useProviderStore } from '@/store/provider-store';
import { MachineAgents, ModeField, PhaseAgentPicker } from './agent-picker';

const mocks = vi.hoisted(() => ({
  choose: vi.fn(),
  models: vi.fn(() => new Promise(() => {})),
}));

vi.mock('@/lib/api', async (importActual) => {
  const actual = await importActual<typeof import('@/lib/api')>();
  return {
    ...actual,
    api: {
      ...actual.api,
      models: mocks.models,
      cliPaths: { ...actual.api.cliPaths, choose: mocks.choose },
    },
  };
});

const other = { path: '/u/.nvm/versions/node/v22.19.0/bin/codex', version: 'v22.19.0' };

function info(provider: 'claude' | 'codex', over: Partial<Preflight> = {}): ProviderInfo {
  return {
    provider,
    label: provider === 'claude' ? 'Claude Code' : 'Codex',
    login: null,
    preflight: {
      provider,
      binary: `/bin/${provider}`,
      source: 'path',
      chosen: null,
      otherNode: null,
      version: '1',
      loggedIn: true,
      problem: null,
      ...over,
    },
  };
}

describe('PhaseAgentPicker', () => {
  const draft = (provider: 'claude' | 'codex', model = '') => ({ provider, model, mode: '' });
  const state = (providers: ProviderInfo[]) => ({
    providers,
    error: null,
    retry: vi.fn(),
  });

  it('shows the CLIs in the grid, a copy under another Node once, and chooses it', async () => {
    const codex = info('codex', {
      binary: null,
      source: null,
      loggedIn: null,
      otherNode: other,
      problem: 'not on your PATH',
    });
    const chosen = info('codex', { source: 'chosen', binary: other.path });
    mocks.choose.mockResolvedValue(chosen);
    useProviderStore.setState({ providers: [info('claude'), codex] });
    const value: PhaseDrafts = {
      same: false,
      planning: draft('claude'),
      dev: draft('codex'),
      qa: draft('codex'),
    };
    render(
      <PhaseAgentPicker state={state([info('claude'), codex])} value={value} onChange={vi.fn()} />
    );
    expect(screen.getAllByTestId('cli-other-node-codex')).toHaveLength(1);
    expect(screen.queryByTestId('cli-other-node-claude')).toBeNull();
    fireEvent.click(screen.getByTestId('cli-other-node-use-codex'));
    await waitFor(() =>
      expect(useProviderStore.getState().providers?.[1].preflight.binary).toBe(other.path)
    );
    expect(mocks.choose).toHaveBeenCalledWith('codex', other.path);
  });

  it('lists ready CLIs, then installed ones that are not, and keeps the current one', () => {
    const codex = info('codex', { loggedIn: false, problem: 'not logged in' });
    const value: PhaseDrafts = {
      same: false,
      planning: draft('claude'),
      dev: draft('codex'),
      qa: draft('claude'),
    };
    render(
      <PhaseAgentPicker state={state([info('claude'), codex])} value={value} onChange={vi.fn()} />
    );
    const select = screen.getByTestId('agent-provider-dev') as HTMLSelectElement;
    const groups = [...select.querySelectorAll('optgroup')].map((g) => [
      g.label,
      [...g.querySelectorAll('option')].map((o) => o.textContent),
    ]);
    expect(groups).toEqual([
      ['Ready', ['Claude Code']],
      ['Not ready', ['Codex: not logged in']],
    ]);
    expect(select.value).toBe('codex');
    expect(screen.getByTestId('agent-not-ready-dev').textContent).toContain('not logged in');
  });

  it('folds the rows into one Agent row and brings the per-phase choices back', () => {
    let value: PhaseDrafts = {
      same: false,
      planning: draft('claude', 'claude-fable-5-2'),
      dev: draft('claude', 'claude-opus-5-5'),
      qa: draft('codex'),
    };
    const onChange = vi.fn((v: PhaseDrafts) => (value = v));
    const providers = [info('claude'), info('codex')];
    const { rerender } = render(
      <PhaseAgentPicker state={state(providers)} value={value} onChange={onChange} />
    );
    fireEvent.click(screen.getByTestId('agent-same'));
    expect(value.same).toBe(true);
    expect(value.qa).toEqual(draft('claude', 'claude-opus-5-5'));
    rerender(<PhaseAgentPicker state={state(providers)} value={value} onChange={onChange} />);
    expect(screen.getByTestId('agent-provider-all')).toBeTruthy();
    expect(
      screen
        .getByTestId('agent-phase-planning')
        .closest('[data-folded]')
        ?.getAttribute('data-folded')
    ).toBe('true');

    fireEvent.click(screen.getByTestId('agent-same'));
    expect(value).toEqual({
      same: false,
      planning: draft('claude', 'claude-fable-5-2'),
      dev: draft('claude', 'claude-opus-5-5'),
      qa: draft('codex'),
    });
  });

  it('starts every phase from the merged row once it was changed', () => {
    let value: PhaseDrafts = {
      same: false,
      planning: draft('claude', 'claude-fable-5-2'),
      dev: draft('claude'),
      qa: draft('codex'),
    };
    const onChange = vi.fn((v: PhaseDrafts) => (value = v));
    const providers = [info('claude'), info('codex')];
    const { rerender } = render(
      <PhaseAgentPicker state={state(providers)} value={value} onChange={onChange} />
    );
    fireEvent.click(screen.getByTestId('agent-same'));
    rerender(<PhaseAgentPicker state={state(providers)} value={value} onChange={onChange} />);
    fireEvent.change(screen.getByTestId('agent-provider-all'), { target: { value: 'codex' } });
    rerender(<PhaseAgentPicker state={state(providers)} value={value} onChange={onChange} />);
    fireEvent.click(screen.getByTestId('agent-same'));
    expect(value.same).toBe(false);
    expect([value.planning.provider, value.dev.provider, value.qa.provider]).toEqual([
      'codex',
      'codex',
      'codex',
    ]);
  });

  it('locks only the working phase', () => {
    const value: PhaseDrafts = {
      same: false,
      planning: draft('claude'),
      dev: draft('claude'),
      qa: draft('claude'),
    };
    render(
      <PhaseAgentPicker
        state={state([info('claude')])}
        value={value}
        onChange={vi.fn()}
        lock={{ phase: 'dev', reason: 'The development agent cannot change while it is working.' }}
      />
    );
    expect((screen.getByTestId('agent-provider-dev') as HTMLSelectElement).disabled).toBe(true);
    expect((screen.getByTestId('agent-provider-qa') as HTMLSelectElement).disabled).toBe(false);
    expect(screen.getByTestId('agent-locked-dev').getAttribute('title')).toMatch(/cannot change/);
    // Ticking copies development's agent everywhere: fine under a development lock.
    expect(screen.getByTestId('agent-same').hasAttribute('disabled')).toBe(false);
  });

  it('cannot merge onto development while another phase works', () => {
    const value: PhaseDrafts = {
      same: false,
      planning: draft('claude', 'f'),
      dev: draft('claude', 'o'),
      qa: draft('claude', 'f'),
    };
    render(
      <PhaseAgentPicker
        state={state([info('claude')])}
        value={value}
        onChange={vi.fn()}
        lock={{ phase: 'planning', reason: 'The planning agent cannot change.' }}
      />
    );
    expect(screen.getByTestId('agent-same').hasAttribute('disabled')).toBe(true);
  });

  it('shows only the tiles and a line when no CLI is installed', () => {
    const missing = info('claude', { binary: null, source: null, loggedIn: null, problem: 'x' });
    render(
      <PhaseAgentPicker
        state={state([missing])}
        value={sameDrafts(draft('claude'))}
        onChange={vi.fn()}
        lock={{ phase: 'dev', reason: 'The development agent cannot change.' }}
      />
    );
    expect(screen.getByTestId('agent-none-installed')).toBeTruthy();
    expect(screen.queryByTestId('agent-same-locked')).toBeNull();
    // Nothing to choose: no phase rows and no same-agent box, only the open tiles.
    expect(screen.queryByTestId('agent-provider-all')).toBeNull();
    expect(screen.queryByTestId('agent-same')).toBeNull();
    expect(screen.getByTestId('agent-machine-toggle').getAttribute('aria-expanded')).toBe('true');
  });

  it("keeps an edited task's rows in sight, greyed out, when no CLI is installed", () => {
    const missing = info('claude', { binary: null, source: null, loggedIn: null, problem: 'x' });
    const { rerender } = render(
      <PhaseAgentPicker
        state={state([missing])}
        value={sameDrafts(draft('claude', 'opus'))}
        onChange={vi.fn()}
        lock={{ phase: 'dev', reason: 'The development agent cannot change.' }}
        editing
      />
    );
    expect(screen.getByTestId('agent-none-installed')).toBeTruthy();
    const merged = screen.getByTestId('agent-provider-all') as HTMLSelectElement;
    expect(merged.value).toBe('claude');
    expect(merged.disabled).toBe(true);
    expect(screen.getByTestId('agent-same').hasAttribute('disabled')).toBe(true);
    expect(screen.queryByTestId('agent-same-locked')).toBeNull();

    rerender(
      <PhaseAgentPicker
        state={state([missing])}
        value={{
          same: false,
          planning: draft('claude'),
          dev: draft('codex'),
          qa: draft('claude'),
        }}
        onChange={vi.fn()}
        editing
      />
    );
    for (const phase of ['planning', 'dev', 'qa']) {
      const row = screen.getByTestId(`agent-provider-${phase}`) as HTMLSelectElement;
      expect(row.disabled).toBe(true);
    }
    expect((screen.getByTestId('agent-provider-dev') as HTMLSelectElement).value).toBe('codex');
  });
});

describe('ModeField', () => {
  it('offers the levels, Default and Other, and keeps a saved level the list lacks', () => {
    const onChange = vi.fn();
    const { rerender } = render(
      <ModeField id="m" provider="codex" value="high" named onChange={onChange} />
    );
    const select = screen.getByTestId('m') as HTMLSelectElement;
    const labels = Array.from(select.options).map((o) => o.text);
    expect(labels[0]).toBe('Effort: Default (the CLI decides)');
    expect(labels).toContain('Effort: xhigh');
    expect(labels.at(-1)).toBe('Effort: Other…');
    expect(select.value).toBe('high');
    fireEvent.change(select, { target: { value: 'low' } });
    expect(onChange).toHaveBeenCalledWith('low');

    // A level a newer CLI added, saved earlier: shown in the typed field, not lost.
    rerender(<ModeField id="m" provider="codex" value="turbo" onChange={onChange} />);
    expect((screen.getByTestId('m-other') as HTMLInputElement).value).toBe('turbo');
    fireEvent.change(screen.getByTestId('m-other'), { target: { value: 'turbo2' } });
    expect(onChange).toHaveBeenLastCalledWith('turbo2');
  });
});

describe('MachineAgents', () => {
  const out = info('codex', { loggedIn: false, problem: 'not logged in' });

  it('starts folded to a tick or warning per CLI and the count, and opens on a click', () => {
    render(<MachineAgents list={[info('claude'), out]} />);
    const toggle = screen.getByTestId('agent-machine-toggle');
    expect(toggle.getAttribute('aria-expanded')).toBe('false');
    expect(screen.getByTestId('agent-machine-count').textContent).toBe('1 of 2 ready');
    expect(screen.getByTestId('agent-machine-icon-claude').dataset.ready).toBe('true');
    expect(screen.getByTestId('agent-machine-icon-codex').title).toBe('Codex: Not logged in');
    // Folded tiles stay out of reach (no tab stops, no screen reader).
    const fold = screen.getByTestId('agent-grid').closest('.agent-row-fold') as HTMLElement;
    expect(fold.dataset.folded).toBe('true');
    expect(fold.hasAttribute('inert')).toBe(true);

    fireEvent.click(toggle);
    expect(toggle.getAttribute('aria-expanded')).toBe('true');
    expect(screen.queryByTestId('agent-machine-icons')).toBeNull();
    expect(screen.getByTestId('agent-machine-count').textContent).toBe('1 of 2 ready');
    expect(fold.dataset.folded).toBe('false');
    expect(fold.hasAttribute('inert')).toBe(false);
  });

  it('starts open when no CLI is ready, since the tiles say what to do', () => {
    render(<MachineAgents list={[out]} />);
    expect(screen.getByTestId('agent-machine-toggle').getAttribute('aria-expanded')).toBe('true');
  });

  it('opens when a check finds no CLI ready, and when a login starts from a row', () => {
    useProviderStore.setState({ started: {}, noTerminal: [] });
    const { rerender } = render(<MachineAgents list={[info('claude'), out]} />);
    const toggle = screen.getByTestId('agent-machine-toggle');
    expect(toggle.getAttribute('aria-expanded')).toBe('false');
    rerender(<MachineAgents list={[info('claude', { loggedIn: false }), out]} />);
    expect(toggle.getAttribute('aria-expanded')).toBe('true');

    fireEvent.click(toggle);
    rerender(<MachineAgents list={[info('claude'), out]} />);
    expect(toggle.getAttribute('aria-expanded')).toBe('false');
    // A row's Log in (a browser, or no terminal): the tile shows the command, so the box opens.
    act(() => useProviderStore.getState().watchLogin('codex'));
    expect(toggle.getAttribute('aria-expanded')).toBe('true');
    // Folded again, and the same row's Log in clicked once more: it opens again.
    fireEvent.click(toggle);
    expect(toggle.getAttribute('aria-expanded')).toBe('false');
    act(() => useProviderStore.setState((s) => ({ started: { ...s.started, codex: 1 } })));
    expect(toggle.getAttribute('aria-expanded')).toBe('true');
  });

  it('names each CLI and its state for screen readers while folded', () => {
    render(<MachineAgents list={[info('claude'), out]} />);
    expect(screen.getByTestId('agent-machine-toggle').textContent).toContain(
      'Codex: Not logged in'
    );
  });
});
