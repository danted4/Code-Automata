/**
 * The agent CLIs on this computer and whether each is ready, shared by the task dialogs, the
 * board's cards and Settings. Loaded when one of them first needs it and again when a dialog
 * opens; one CLI is checked again on its own after the user starts logging it in (`watchLogin`,
 * for `LOGIN_WATCH_MS`) or while a task waits for its login (`setWatched`): each time the window
 * gets focus back, as the user returns from the terminal, and on "Check again".
 *
 * Answers can arrive out of order (a list asked before a file was chosen, two checks of one CLI):
 * every request is numbered when it is asked, and an answer is put in place only when it was asked
 * after the last one put in place for that CLI (`applied`), so an older one never puts back a stale
 * file or login.
 */

import { toast } from 'sonner';
import { create } from 'zustand';

import { api, errorMessage } from '@/lib/api';
import type { Provider } from '@/lib/api/types/Provider';
import type { ProviderInfo } from '@/lib/api/types/ProviderInfo';
import { readiness } from '@/lib/agent-form';
import { waitedLogins } from '@/lib/cli-login';
import { native } from '@/lib/native';
import type { LoginState } from '@/lib/task-view';

type Started = Partial<Record<Provider, number>>;

interface ProviderStore {
  /** Null until the first list has loaded. */
  providers: ProviderInfo[] | null;
  error: string | null;
  /** When the user started logging each CLI in from the app (ms), until it is ready. */
  started: Started;
  /** CLIs a task on the board waits for (a logged-out run), checked again on focus too. */
  watched: Provider[];
  /** CLIs whose terminal could not be opened for Log in: their tile shows the command instead. */
  noTerminal: Provider[];
  /** Load (or reload) the list; the old one stays shown meanwhile. */
  load: () => Promise<void>;
  retry: () => void;
  /** Put one CLI's fresh check in place (after its file was chosen, or checked again). */
  replace: (info: ProviderInfo) => void;
  /** Check one CLI again now. */
  recheck: (provider: Provider) => Promise<void>;
  /** The user opened this CLI's login: check it again whenever the window regains focus. */
  watchLogin: (provider: Provider) => void;
  setWatched: (providers: Provider[]) => void;
}

/** Whether the store has the CLI and it is ready (false while unknown). */
export function isReady(providers: ProviderInfo[] | null, provider: Provider | null): boolean {
  const info = providers?.find((p) => p.provider === provider);
  return info ? readiness(info.preflight).ready : false;
}

/** Whether a login started from the app is still waited for. */
export function isPending(
  state: Pick<ProviderStore, 'started'>,
  provider: Provider,
  now = Date.now()
): boolean {
  return waitedLogins(state.started, now).includes(provider);
}

/** The CLIs to check again when the window regains focus. */
export function focusTargets(
  state: Pick<ProviderStore, 'started' | 'watched'>,
  now = Date.now()
): Provider[] {
  return [...new Set([...waitedLogins(state.started, now), ...state.watched])].sort();
}

/** A CLI is checked on a window focus at most this often. */
export const FOCUS_RECHECK_MS = 5_000;

let loading: Promise<void> | null = null;
/** Numbers requests as they are asked; `applied` holds, per CLI, the number of the answer shown. */
let asked = 0;
const applied: Partial<Record<Provider, number>> = {};

/** Whether an answer for `provider` to request `n` is newer than the one shown; records it if so. */
function takes(provider: Provider, n: number): boolean {
  if ((applied[provider] ?? 0) > n) return false;
  applied[provider] = n;
  return true;
}

function keep(started: Started, keepIt: (provider: Provider) => boolean): Started {
  return Object.fromEntries(
    Object.entries(started).filter(([p]) => keepIt(p as Provider))
  ) as Started;
}

export const useProviderStore = create<ProviderStore>()((set, get) => ({
  providers: null,
  error: null,
  started: {},
  watched: [],
  noTerminal: [],
  load: () => {
    if (!get().providers) set({ error: null });
    // One load at a time; a dialog opening while one runs shares it.
    loading ??= (async () => {
      const n = ++asked;
      try {
        const list = await api.providers();
        set((s) => {
          // A CLI asked about on its own after this list keeps that newer answer.
          const providers = list.map((info) =>
            takes(info.provider, n)
              ? info
              : (s.providers?.find((p) => p.provider === info.provider) ?? info)
          );
          return {
            providers,
            error: null,
            started: keep(s.started, (p) => !isReady(providers, p)),
          };
        });
      } catch (e) {
        // A list already shown stays; only a first load that failed is an error.
        if (!get().providers) set({ error: errorMessage(e) });
      } finally {
        loading = null;
      }
    })();
    return loading;
  },
  retry: () => {
    set({ error: null });
    void get().load();
  },
  replace: (info) => {
    // An answer handed in directly (a file chosen) is the newest there is.
    applied[info.provider] = ++asked;
    set((s) => ({
      providers: s.providers?.map((p) => (p.provider === info.provider ? info : p)) ?? null,
      started: readiness(info.preflight).ready
        ? keep(s.started, (p) => p !== info.provider)
        : s.started,
    }));
  },
  recheck: async (provider) => {
    const n = ++asked;
    try {
      const info = await api.provider(provider);
      // A check asked later (or a file chosen) already answered for this CLI.
      if (!takes(provider, n)) return;
      set((s) => ({
        providers: s.providers?.map((p) => (p.provider === provider ? info : p)) ?? null,
        started: readiness(info.preflight).ready
          ? keep(s.started, (p) => p !== provider)
          : s.started,
      }));
    } catch {
      // Checked again on the next focus or click.
    }
  },
  watchLogin: (provider) => set((s) => ({ started: { ...s.started, [provider]: Date.now() } })),
  setWatched: (providers) => {
    const before = get().watched;
    if (sameList(before, providers)) return;
    set({ watched: [...new Set(providers)].sort() });
    // A task that has just stopped for a login: its CLI is checked now, not at the next focus
    // (the list may say "ready" from before the login ran out).
    for (const provider of new Set(providers)) {
      if (!before.includes(provider)) void get().recheck(provider);
    }
  },
}));

function sameList(a: Provider[], b: Provider[]): boolean {
  const sorted = [...new Set(b)].sort();
  return a.length === sorted.length && a.every((p, i) => p === sorted[i]);
}

/** What the store's list says of a CLI's login (`LoginState`). */
export function loginState(providers: ProviderInfo[] | null, provider: Provider): LoginState {
  const info = providers?.find((p) => p.provider === provider);
  if (!info) return 'unknown';
  if (info.preflight.binary === null || info.preflight.loggedIn === null) return 'unclear';
  return info.preflight.loggedIn ? 'in' : 'out';
}

/** `loginState` over the store's list, re-rendering when the list changes. */
export function useLoginState(): (provider: Provider) => LoginState {
  const providers = useProviderStore((s) => s.providers);
  return (provider) => loginState(providers, provider);
}

/** `isReady` over the store's list, for a component that re-renders when the list changes. */
export function useIsReady(): (provider: Provider | null) => boolean {
  const providers = useProviderStore((s) => s.providers);
  return (provider) => isReady(providers, provider);
}

/**
 * Log a CLI in from the app: a terminal running its login, then the CLI is checked again each
 * time the window regains focus. False when there is no terminal to open here (a plain browser:
 * show the command instead) or it could not be opened (said in a toast).
 */
export async function startLogin(provider: Provider, projectPath: string | null): Promise<boolean> {
  const open = native?.loginInTerminal;
  if (!open || !projectPath) return false;
  const result = await open(provider, projectPath);
  // Checked again either way: the user may run the command by hand.
  useProviderStore.getState().watchLogin(provider);
  useProviderStore.setState((s) => ({
    noTerminal: result.success
      ? s.noTerminal.filter((p) => p !== provider)
      : [...new Set([...s.noTerminal, provider])],
  }));
  if (!result.success) {
    toast.error(result.error ?? 'The terminal could not be opened.');
    return false;
  }
  return true;
}

/** Check the waited-for CLIs each time the window regains focus; listen only while there are any. */
function followFocus() {
  if (typeof window === 'undefined') return;
  /** When each CLI was last checked on a focus: a window focused often checks it at most once a
   * while (`FOCUS_RECHECK_MS`). */
  const lastChecked: Partial<Record<Provider, number>> = {};
  const onFocus = () => {
    const store = useProviderStore.getState();
    const now = Date.now();
    // A login waited for long enough is let go: only "Check again" checks it from then on.
    const waited = waitedLogins(store.started, now);
    if (waited.length !== Object.keys(store.started).length) {
      useProviderStore.setState({ started: keep(store.started, (p) => waited.includes(p)) });
    }
    for (const provider of focusTargets(store, now)) {
      if (now - (lastChecked[provider] ?? 0) < FOCUS_RECHECK_MS) continue;
      lastChecked[provider] = now;
      void store.recheck(provider);
    }
  };
  let listening = false;
  useProviderStore.subscribe((state) => {
    const want = Object.keys(state.started).length > 0 || state.watched.length > 0;
    if (want && !listening) window.addEventListener('focus', onFocus);
    if (!want && listening) window.removeEventListener('focus', onFocus);
    listening = want;
  });
}

followFocus();
