// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ProviderInfo } from '@/lib/api/types/ProviderInfo';
import { LOGIN_WATCH_MS } from '@/lib/cli-login';

const api = vi.hoisted(() => ({
  providers: vi.fn<() => Promise<ProviderInfo[]>>(),
  provider: vi.fn<(p: string) => Promise<ProviderInfo>>(),
}));
vi.mock('@/lib/api', async (importActual) => ({
  ...(await importActual<typeof import('@/lib/api')>()),
  api,
}));

import { focusTargets, isPending, isReady, loginState, useProviderStore } from './provider-store';

function info(provider: 'claude' | 'codex', loggedIn: boolean | null, binary = 'a'): ProviderInfo {
  return {
    provider,
    label: provider,
    login: `${provider} login`,
    preflight: {
      provider,
      binary: `/bin/${binary}/${provider}`,
      source: 'path',
      chosen: null,
      otherNode: null,
      version: '1.0',
      loggedIn,
      problem: loggedIn ? null : 'not logged in',
    },
  };
}

/** A promise and its resolve, to answer requests in any order. */
function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((r) => (resolve = r));
  return { promise, resolve };
}

describe('the provider store', () => {
  beforeEach(() => {
    useProviderStore.setState({ providers: null, error: null, started: {}, watched: [] });
    api.providers.mockReset();
    api.provider.mockReset();
  });
  afterEach(() => vi.useRealTimers());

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

  it('reports a first load that failed, and forgets it when loading again', async () => {
    api.providers.mockRejectedValue(new Error('down'));
    await useProviderStore.getState().load();
    expect(useProviderStore.getState().error).toContain('down');
    const answer = deferred<ProviderInfo[]>();
    api.providers.mockReturnValue(answer.promise);
    const loading = useProviderStore.getState().load();
    expect(useProviderStore.getState().error).toBeNull();
    answer.resolve([info('claude', true)]);
    await loading;
  });

  it('checks a CLI whose login was started until it is ready', async () => {
    api.providers.mockResolvedValue([info('claude', false), info('codex', true)]);
    await useProviderStore.getState().load();
    useProviderStore.getState().watchLogin('claude');
    expect(isPending(useProviderStore.getState(), 'claude')).toBe(true);

    api.provider.mockResolvedValue(info('claude', false));
    window.dispatchEvent(new Event('focus'));
    await vi.waitFor(() => expect(api.provider).toHaveBeenCalledWith('claude'));
    expect(isPending(useProviderStore.getState(), 'claude')).toBe(true);

    api.provider.mockResolvedValue(info('claude', true));
    await useProviderStore.getState().recheck('claude');
    expect(isPending(useProviderStore.getState(), 'claude')).toBe(false);
    expect(isReady(useProviderStore.getState().providers, 'claude')).toBe(true);

    // Nothing is waited for: focus checks nothing.
    api.provider.mockClear();
    window.dispatchEvent(new Event('focus'));
    expect(api.provider).not.toHaveBeenCalled();
  });

  it('lets a login go that never becomes ready', async () => {
    vi.useFakeTimers({ toFake: ['Date'] });
    api.providers.mockResolvedValue([info('claude', false)]);
    await useProviderStore.getState().load();
    useProviderStore.getState().watchLogin('claude');
    api.provider.mockResolvedValue(info('claude', false));
    vi.setSystemTime(Date.now() + LOGIN_WATCH_MS + 1);
    expect(isPending(useProviderStore.getState(), 'claude')).toBe(false);
    window.dispatchEvent(new Event('focus'));
    expect(api.provider).not.toHaveBeenCalled();
    expect(useProviderStore.getState().started).toEqual({});
    // Log in again starts over.
    useProviderStore.getState().watchLogin('claude');
    expect(isPending(useProviderStore.getState(), 'claude')).toBe(true);
  });

  it('keeps the newest answer for a CLI when an older one arrives later', async () => {
    api.providers.mockResolvedValue([info('claude', false, 'old')]);
    await useProviderStore.getState().load();

    // A reload is asked, then a file is chosen and answered before the reload comes back.
    const list = deferred<ProviderInfo[]>();
    api.providers.mockReturnValue(list.promise);
    const reloading = useProviderStore.getState().load();
    useProviderStore.getState().replace(info('claude', true, 'new'));
    list.resolve([info('claude', false, 'old')]);
    await reloading;
    expect(useProviderStore.getState().providers?.[0].preflight.binary).toBe('/bin/new/claude');

    // Two checks of one CLI: the one asked later wins, whichever lands first.
    const first = deferred<ProviderInfo>();
    const second = deferred<ProviderInfo>();
    api.provider.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise);
    const a = useProviderStore.getState().recheck('claude');
    const b = useProviderStore.getState().recheck('claude');
    second.resolve(info('claude', true, 'second'));
    await b;
    first.resolve(info('claude', false, 'first'));
    await a;
    expect(useProviderStore.getState().providers?.[0].preflight.binary).toBe('/bin/second/claude');

    // The usual order: the earlier check lands first, then the later one still counts.
    const early = deferred<ProviderInfo>();
    const late = deferred<ProviderInfo>();
    api.provider.mockReturnValueOnce(early.promise).mockReturnValueOnce(late.promise);
    const c = useProviderStore.getState().recheck('claude');
    const d = useProviderStore.getState().recheck('claude');
    early.resolve(info('claude', false, 'early'));
    await c;
    late.resolve(info('claude', true, 'late'));
    await d;
    expect(useProviderStore.getState().providers?.[0].preflight.binary).toBe('/bin/late/claude');

    // A list asked after a check that lands first is newer than it.
    const check = deferred<ProviderInfo>();
    const later = deferred<ProviderInfo[]>();
    api.provider.mockReturnValueOnce(check.promise);
    api.providers.mockReturnValueOnce(later.promise);
    const e = useProviderStore.getState().recheck('claude');
    const f = useProviderStore.getState().load();
    check.resolve(info('claude', false, 'check'));
    await e;
    later.resolve([info('claude', true, 'list')]);
    await f;
    expect(useProviderStore.getState().providers?.[0].preflight.binary).toBe('/bin/list/claude');
  });

  it('stops waiting for a login a reloaded list shows ready', async () => {
    api.providers.mockResolvedValue([info('claude', false)]);
    await useProviderStore.getState().load();
    useProviderStore.getState().watchLogin('claude');
    api.providers.mockResolvedValue([info('claude', true)]);
    await useProviderStore.getState().load();
    expect(useProviderStore.getState().started).toEqual({});
  });

  it('checks a CLI as soon as a task starts waiting for its login', async () => {
    api.provider.mockResolvedValue(info('codex', false));
    useProviderStore.getState().setWatched(['codex']);
    await vi.waitFor(() => expect(api.provider).toHaveBeenCalledWith('codex'));
    api.provider.mockClear();
    useProviderStore.getState().setWatched(['codex', 'claude']);
    await vi.waitFor(() => expect(api.provider).toHaveBeenCalledTimes(1));
    expect(api.provider).toHaveBeenCalledWith('claude');
  });

  it('checks the CLIs tasks wait for, each once', () => {
    api.provider.mockResolvedValue(info('codex', true));
    useProviderStore.getState().setWatched(['codex', 'claude', 'codex']);
    useProviderStore.getState().watchLogin('claude');
    expect(focusTargets(useProviderStore.getState())).toEqual(['claude', 'codex']);
    const before = useProviderStore.getState();
    useProviderStore.getState().setWatched(['claude', 'codex']);
    expect(useProviderStore.getState()).toBe(before);
  });

  it('knows nothing is ready before the list loads', () => {
    expect(isReady(null, 'claude')).toBe(false);
    expect(isReady([info('codex', true)], 'claude')).toBe(false);
  });

  it('tells a plain "not logged in" from a login it could not read', () => {
    expect(loginState(null, 'claude')).toBe('unknown');
    expect(loginState([info('claude', false)], 'claude')).toBe('out');
    expect(loginState([info('claude', true)], 'claude')).toBe('in');
    expect(loginState([info('claude', null)], 'claude')).toBe('unclear');
    const missing = info('claude', false);
    missing.preflight.binary = null;
    expect(loginState([missing], 'claude')).toBe('unclear');
  });
});
