// @vitest-environment jsdom
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { Preflight } from '@/lib/api/types/Preflight';
import type { ProviderInfo } from '@/lib/api/types/ProviderInfo';
import { useProviderStore } from '@/store/provider-store';
import { AgentGrid, tileDetail } from './agent-grid';

const mocks = vi.hoisted(() => ({ provider: vi.fn() }));
vi.mock('@/lib/api', async (importActual) => {
  const actual = await importActual<typeof import('@/lib/api')>();
  return { ...actual, api: { ...actual.api, provider: mocks.provider } };
});

function info(provider: 'claude' | 'codex', over: Partial<Preflight> = {}): ProviderInfo {
  return {
    provider,
    label: provider === 'claude' ? 'Claude Code' : 'Codex',
    login: `${provider} login`,
    preflight: {
      provider,
      binary: `/bin/${provider}`,
      source: 'path',
      chosen: null,
      otherNode: null,
      version: '1.0',
      loggedIn: true,
      problem: null,
      ...over,
    },
  };
}

describe('AgentGrid', () => {
  beforeEach(() => {
    useProviderStore.setState({ providers: null, error: null, started: {}, watched: [] });
    mocks.provider.mockReset();
  });

  it('shows each CLI and, in a browser, the login command to run', async () => {
    const out = info('codex', { loggedIn: false, problem: 'not logged in: run `codex login`' });
    useProviderStore.setState({ providers: [info('claude'), out] });
    render(<AgentGrid providers={[info('claude'), out]} />);

    expect(screen.getByTestId('agent-readiness-claude').dataset.ready).toBe('true');
    expect(screen.getByTestId('agent-readiness-codex').dataset.ready).toBe('false');
    expect(screen.queryByTestId('agent-login-claude')).toBeNull();
    expect(screen.getByTestId('agent-problem-codex').textContent).toContain('codex login');

    fireEvent.click(screen.getByTestId('agent-login-codex'));
    await waitFor(() =>
      expect(screen.getByTestId('agent-login-command-codex').textContent).toBe('codex login')
    );
    // Log in can be clicked again, and the problem stays in view.
    expect(screen.getByTestId('agent-login-codex').textContent).toBe('Log in again');
    expect(screen.getByTestId('agent-problem-codex')).toBeTruthy();

    mocks.provider.mockResolvedValue(info('codex'));
    fireEvent.click(screen.getByTestId('agent-recheck-codex'));
    await waitFor(() => expect(mocks.provider).toHaveBeenCalledWith('codex'));
    await waitFor(() =>
      expect(useProviderStore.getState().providers?.[1].preflight.loggedIn).toBe(true)
    );
  });

  it('keeps the version and login, or what to fix, in the readiness tooltip', () => {
    const out = info('codex', { loggedIn: false, problem: 'not logged in: run `codex login`' });
    const missing = info('codex', { binary: null, loggedIn: null, problem: 'not found' });
    render(<AgentGrid providers={[info('claude'), out]} />);
    expect(screen.getByTestId('agent-readiness-claude').title).toBe('1.0 · logged in');
    expect(screen.getByTestId('agent-readiness-codex').title).toBe(
      'Fix: not logged in: run `codex login`'
    );
    // Only the label carries it: a ready tile is its header and its file, no detail lines.
    expect(screen.getByTestId('agent-tile-claude').children).toHaveLength(2);
    expect(tileDetail(missing.preflight)).toBe('Fix: not found');
    expect(tileDetail({ ...missing.preflight, problem: null })).toBeNull();
  });

  it('opens one file chooser under the grid for a CLI that was not found', () => {
    const missing = info('codex', { binary: null, loggedIn: null, problem: 'not found' });
    render(<AgentGrid providers={[missing]} />);
    fireEvent.click(screen.getByTestId('agent-choose-codex'));
    expect(screen.getByTestId('cli-chooser-codex')).toBeTruthy();
    fireEvent.click(screen.getByTestId('agent-choose-codex'));
    expect(screen.queryByTestId('cli-chooser-codex')).toBeNull();
  });
});
