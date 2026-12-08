// @vitest-environment jsdom
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import type { Preflight } from '@/lib/api/types/Preflight';
import type { ProviderInfo } from '@/lib/api/types/ProviderInfo';
import type { PhaseDrafts } from '@/lib/agent-form';
import { ModeField, PhaseAgentPicker } from './agent-picker';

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
  it('offers a CLI found under another node version once, however many phases use it', async () => {
    const codex = info('codex', {
      binary: null,
      source: null,
      loggedIn: null,
      otherNode: other,
      problem: 'not on your PATH',
    });
    const replace = vi.fn();
    const chosen = info('codex', { source: 'chosen', binary: other.path });
    mocks.choose.mockResolvedValue(chosen);
    const draft = (provider: 'claude' | 'codex') => ({ provider, model: '', mode: '' });
    const value: PhaseDrafts = {
      same: false,
      planning: draft('claude'),
      dev: draft('codex'),
      qa: draft('codex'),
    };
    render(
      <PhaseAgentPicker
        state={{ providers: [info('claude'), codex], error: null, retry: vi.fn(), replace }}
        value={value}
        onChange={vi.fn()}
      />
    );
    expect(screen.getAllByTestId('cli-other-node-codex')).toHaveLength(1);
    expect(screen.queryByTestId('cli-other-node-claude')).toBeNull();
    fireEvent.click(screen.getByTestId('cli-other-node-use-codex'));
    await waitFor(() => expect(replace).toHaveBeenCalledWith(chosen));
    expect(mocks.choose).toHaveBeenCalledWith('codex', other.path);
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
