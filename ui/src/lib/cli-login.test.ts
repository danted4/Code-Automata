import { describe, expect, it } from 'vitest';
import type { Preflight } from '@/lib/api/types/Preflight';
import type { ProviderInfo } from '@/lib/api/types/ProviderInfo';
import { LOGIN_WATCH_MS, loginText, loginWaitText, offersLogin, waitedLogins } from './cli-login';

function info(over: Partial<Preflight>, login: string | null = 'claude auth login'): ProviderInfo {
  return {
    provider: 'claude',
    label: 'Claude Code',
    login,
    preflight: {
      provider: 'claude',
      binary: '/bin/claude',
      source: 'path',
      chosen: null,
      otherNode: null,
      version: '2.1',
      loggedIn: false,
      problem: 'not logged in',
      ...over,
    },
  };
}

describe('logging a CLI in', () => {
  it('offers Log in only for a found CLI that says it is not logged in', () => {
    expect(offersLogin(info({}))).toBe(true);
    expect(offersLogin(info({ loggedIn: true, problem: null }))).toBe(false);
    // Login unknown is an old or damaged copy: another file, not a login.
    expect(offersLogin(info({ loggedIn: null }))).toBe(false);
    expect(offersLogin(info({ binary: null }))).toBe(false);
    expect(offersLogin(info({}, null))).toBe(false);
  });

  it('names the login state', () => {
    expect(loginText(true)).toBe('logged in');
    expect(loginText(false)).toBe('not logged in');
    expect(loginText(null)).toBe('login unknown');
  });

  it('waits for a started login for a while only', () => {
    const now = 1_000_000_000;
    expect(waitedLogins({ codex: now - 1000, claude: now }, now)).toEqual(['claude', 'codex']);
    expect(waitedLogins({ claude: now - LOGIN_WATCH_MS }, now)).toEqual([]);
  });

  it('says where to log in: the terminal opened, or the command shown', () => {
    expect(loginWaitText('Codex', true)).toMatch(/^Finish logging in, in the terminal\./);
    expect(loginWaitText('Codex', false)).toMatch(/^Run the command below/);
    expect(loginWaitText('Codex', false)).toContain('checks Codex again');
  });
});
