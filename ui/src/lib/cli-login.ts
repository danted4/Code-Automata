/**
 * Rules behind logging a CLI in from the app: when Log in is offered, what a tile says about the
 * login, and how long a started login is waited for (checked again on each window focus).
 */

import type { Provider } from '@/lib/api/types/Provider';
import type { ProviderInfo } from '@/lib/api/types/ProviderInfo';

/** How long a login started from the app is checked again on focus; after that only on a click. */
export const LOGIN_WATCH_MS = 15 * 60_000;

/** Log in is offered when the CLI is there, says it is not logged in, and has a login command. */
export function offersLogin(info: ProviderInfo): boolean {
  return info.preflight.binary !== null && info.preflight.loggedIn === false && info.login !== null;
}

/** The login part of a tile's version line. */
export function loginText(loggedIn: boolean | null): string {
  if (loggedIn === true) return 'logged in';
  if (loggedIn === false) return 'not logged in';
  return 'login unknown';
}

/** The logins still waited for at `now`: started less than `LOGIN_WATCH_MS` ago. */
export function waitedLogins(started: Partial<Record<Provider, number>>, now: number): Provider[] {
  return (Object.entries(started) as [Provider, number][])
    .filter(([, at]) => now - at < LOGIN_WATCH_MS)
    .map(([provider]) => provider)
    .sort();
}

/**
 * What a tile says while its login is waited for: a terminal was opened (`inTerminal`), or the
 * command is shown below to run by hand.
 */
export function loginWaitText(label: string, inTerminal: boolean): string {
  return inTerminal
    ? `Finish logging in, in the terminal. Coming back to this window checks ${label} again.`
    : `Run the command below in a terminal and log in. Coming back to this window checks ${label} again.`;
}
