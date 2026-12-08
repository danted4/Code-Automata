/**
 * Settings section: each agent's CLI on this computer, as the task dialogs show them (the shared
 * grid and store): whether it is ready, the file it runs and how it was found, Log in, and a way to
 * choose another file or go back to finding it. Changes apply at once and are not part of the
 * project's Save: they belong to the computer, not the project.
 */

import { useEffect } from 'react';
import { Loader2 } from 'lucide-react';
import { AgentGrid } from '@/components/tasks/agent-grid';
import { canChooseCli } from '@/lib/cli-path';
import { useProviderStore } from '@/store/provider-store';

const muted = { color: 'var(--color-text-muted)' };

export function AgentClis() {
  const providers = useProviderStore((s) => s.providers);
  const error = useProviderStore((s) => s.error);
  useEffect(() => {
    void useProviderStore.getState().load();
  }, []);

  if (error && !providers) {
    return (
      <p className="text-sm" style={{ color: 'var(--color-error)' }} data-testid="agent-clis-error">
        {error}
      </p>
    );
  }
  if (!providers) {
    return (
      <p className="flex items-center gap-2 text-sm" style={muted}>
        <Loader2 className="h-4 w-4 animate-spin" /> Checking the agents…
      </p>
    );
  }
  return (
    <div data-testid="agent-clis">
      <AgentGrid providers={providers.filter((p) => canChooseCli(p.provider))} chooseAlways />
    </div>
  );
}
