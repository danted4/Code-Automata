/**
 * The agent CLIs on this computer and whether each is ready, shared by the task dialogs, the
 * board's cards and Settings. Loaded when one of them first needs it and again when a dialog
 * opens; one CLI is checked again on its own after the user logs it in (`watchLogin`) or while a
 * task waits for its login (`setWatched`): each time the window gets focus back, as the user
 * returns from the terminal, and on "Check again".
 */

import { toast } from 'sonner';
import { create } from 'zustand';

import { api, errorMessage } from '@/lib/api';
import type { Provider } from '@/lib/api/types/Provider';
import type { ProviderInfo } from '@/lib/api/types/ProviderInfo';
import { readiness } from '@/lib/agent-form';
import { native } from '@/lib/native';

interface ProviderStore {
  /** Null until the first list has loaded. */
  providers: ProviderInfo[] | null;
  error: string | null;
  /** CLIs the user started logging in from the app, checked again until they are ready. */
  pending: Provider[];
  /** CLIs a task on the board waits for (a logged-out run), checked again on focus too. */
  watched: Provider[];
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
  if (!result.success) {
    toast.error(result.error ?? 'The terminal could not be opened.');
    return false;
  }
  useProviderStore.getState().watchLogin(provider);
  return true;
}

/** The CLIs to check again when the window regains focus. */
export function focusTargets(state: Pick<ProviderStore, 'pending' | 'watched'>): Provider[] {
  return [...new Set([...state.pending, ...state.watched])];
}

let loading: Promise<void> | null = null;

export const useProviderStore = create<ProviderStore>()((set, get) => ({
  providers: null,
  error: null,
  pending: [],
  watched: [],
  load: () => {
    // One load at a time; a dialog opening while one runs shares it.
    loading ??= api
      .providers()
      .then((list) => set({ providers: list, error: null }))
      .catch((e: unknown) => {
        // A list already shown stays; only a first load that failed is an error.
        if (!get().providers) set({ error: errorMessage(e) });
      })
      .finally(() => {
        loading = null;
      });
    return loading;
  },
  retry: () => {
    set({ error: null });
    void get().load();
  },
  replace: (info) =>
    set((s) => {
      const ready = readiness(info.preflight).ready;
      return {
        providers: s.providers?.map((p) => (p.provider === info.provider ? info : p)) ?? null,
        pending: ready ? s.pending.filter((p) => p !== info.provider) : s.pending,
      };
    }),
  recheck: async (provider) => {
    try {
      get().replace(await api.provider(provider));
    } catch {
      // Checked again on the next focus or click.
    }
  },
  watchLogin: (provider) =>
    set((s) => (s.pending.includes(provider) ? s : { pending: [...s.pending, provider] })),
  setWatched: (providers) =>
    set((s) => (sameList(s.watched, providers) ? s : { watched: [...new Set(providers)].sort() })),
}));

function sameList(a: Provider[], b: Provider[]): boolean {
  const sorted = [...new Set(b)].sort();
  return a.length === sorted.length && a.every((p, i) => p === sorted[i]);
}

/** Check the waited-for CLIs each time the window regains focus; listen only while there are any. */
function followFocus() {
  if (typeof window === 'undefined') return;
  const onFocus = () => {
    const store = useProviderStore.getState();
    for (const provider of focusTargets(store)) void store.recheck(provider);
  };
  let listening = false;
  useProviderStore.subscribe((state) => {
    const want = focusTargets(state).length > 0;
    if (want && !listening) window.addEventListener('focus', onFocus);
    if (!want && listening) window.removeEventListener('focus', onFocus);
    listening = want;
  });
}

followFocus();
