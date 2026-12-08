// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { ProviderInfo } from '@/lib/api/types/ProviderInfo';

const api = vi.hoisted(() => ({
  providers: vi.fn<() => Promise<ProviderInfo[]>>(),
  provider: vi.fn<(p: string) => Promise<ProviderInfo>>(),
}));
vi.mock('@/lib/api', async (importActual) => ({
  ...(await importActual<typeof import('@/lib/api')>()),
  api,
}));

import { focusTargets, isReady, useProviderStore } from './provider-store';

function info(provider: 'claude' | 'codex', loggedIn: boolean | null): ProviderInfo {
  return {
    provider,
    label: provider,
    login: `${provider} login`,
    preflight: {
      provider,
      binary: `/bin/${provider}`,
      source: 'path',
      chosen: null,
      otherNode: null,
      version: '1.0',
      loggedIn,
      problem: loggedIn ? null : 'not logged in',
    },
  };
}

describe('the provider store', () => {
  beforeEach(() => {
    useProviderStore.setState({ providers: null, error: null, pending: [], watched: [] });
    api.providers.mockReset();
    api.provider.mockReset();
  });

  it('loads the list once while a load runs and keeps it when a reload fails', async () => {
    api.providers.mockResolvedValue([info('claude', true)]);
    const store = useProviderStore.getState();
    await Promise.all([store.load(), store.load()]);
    expect(api.providers).toHaveBeenCalledTimes(1);
    expect(isReady(useProviderStore.getState().providers, 'claude')).toBe(true);

    api.providers.mockRejectedValue(new Error('down'));
    await useProviderStore.getState().load();
    expect(useProviderStore.getState().providers).toHaveLength(1);
    expect(useProviderStore.getState().error).toBeNull();
  });

  it('reports a first load that failed', async () => {
    api.providers.mockRejectedValue(new Error('down'));
    await useProviderStore.getState().load();
    expect(useProviderStore.getState().error).toContain('down');
  });

  it('checks a CLI whose login was started until it is ready', async () => {
    api.providers.mockResolvedValue([info('claude', false), info('codex', true)]);
    await useProviderStore.getState().load();
    useProviderStore.getState().watchLogin('claude');
    useProviderStore.getState().watchLogin('claude');
    expect(useProviderStore.getState().pending).toEqual(['claude']);

    api.provider.mockResolvedValue(info('claude', false));
    window.dispatchEvent(new Event('focus'));
    await vi.waitFor(() => expect(api.provider).toHaveBeenCalledWith('claude'));
    expect(useProviderStore.getState().pending).toEqual(['claude']);

    api.provider.mockResolvedValue(info('claude', true));
    await useProviderStore.getState().recheck('claude');
    expect(useProviderStore.getState().pending).toEqual([]);
    expect(isReady(useProviderStore.getState().providers, 'claude')).toBe(true);

    // Nothing is waited for: focus checks nothing.
    api.provider.mockClear();
    window.dispatchEvent(new Event('focus'));
    expect(api.provider).not.toHaveBeenCalled();
  });

  it('checks the CLIs tasks wait for, each once', () => {
    useProviderStore.getState().setWatched(['codex', 'claude', 'codex']);
    useProviderStore.getState().watchLogin('claude');
    expect(focusTargets(useProviderStore.getState()).sort()).toEqual(['claude', 'codex']);
    const before = useProviderStore.getState();
    useProviderStore.getState().setWatched(['claude', 'codex']);
    expect(useProviderStore.getState()).toBe(before);
  });

  it('knows nothing is ready before the list loads', () => {
    expect(isReady(null, 'claude')).toBe(false);
    expect(isReady([info('codex', true)], 'claude')).toBe(false);
  });
});
