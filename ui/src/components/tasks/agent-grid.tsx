/**
 * "Agents on this machine": one tile per CLI with whether it is ready, the file the app runs, its
 * version and login, and what to do about a problem: Log in (a terminal in the app, the command to
 * copy in a browser), Check again, "Choose its file…" (one chooser at a time, full width under the
 * grid) or the copy found under another Node. Information only: the phase rows choose the agents.
 * Used by the task dialogs and Settings.
 */

import { useState } from 'react';
import { AlertTriangle, CheckCircle2, Copy, Loader2, Terminal } from 'lucide-react';
import { Button } from '@/components/ui/button';
import type { Provider } from '@/lib/api/types/Provider';
import type { ProviderInfo } from '@/lib/api/types/ProviderInfo';
import { readiness } from '@/lib/agent-form';
import { canChooseCli, offerCliChoice, sourceText } from '@/lib/cli-path';
import { native } from '@/lib/native';
import { useProjectStore } from '@/store/project-store';
import { useProviderStore } from '@/store/provider-store';
import { CliPathChooser, OtherNodeOffer } from './cli-path-chooser';

const muted = { color: 'var(--color-text-muted)' };
const warning = { color: 'var(--color-warning)' };

function loginText(loggedIn: boolean | null): string {
  if (loggedIn === true) return 'logged in';
  if (loggedIn === false) return 'not logged in';
  return 'login unknown';
}

/** Whether a tile offers Log in: the CLI is there and says it is not logged in. */
export function offersLogin(info: ProviderInfo): boolean {
  return info.preflight.binary !== null && info.preflight.loggedIn === false && info.login !== null;
}

export function AgentGrid({
  providers,
  chooseAlways = false,
  disabled = false,
}: {
  providers: ProviderInfo[];
  /** Offer "Choose another file…" on every tile (Settings), not only where the CLI has a problem. */
  chooseAlways?: boolean;
  /** Read-only: no Log in, no chooser (a dialog whose agents cannot change). */
  disabled?: boolean;
}) {
  const [choosing, setChoosing] = useState<Provider | null>(null);
  const chosen = providers.find((p) => p.provider === choosing);
  return (
    <div className="space-y-2" data-testid="agent-grid">
      <div className="grid gap-2 sm:grid-cols-2">
        {providers.map((info) => (
          <AgentTile
            key={info.provider}
            info={info}
            disabled={disabled}
            canChoose={
              !disabled &&
              canChooseCli(info.provider) &&
              (chooseAlways || offerCliChoice(info.preflight))
            }
            choosing={choosing === info.provider}
            onChoose={() => setChoosing(choosing === info.provider ? null : info.provider)}
          />
        ))}
      </div>
      {chosen && (
        <div
          className="space-y-1.5 rounded-md border p-3"
          style={{ borderColor: 'var(--color-border)' }}
        >
          <p className="text-xs font-medium">{chosen.label}&apos;s file</p>
          <p className="text-xs" style={muted}>
            {chosen.preflight.binary
              ? `Using a different ${chosen.label} install? Choose its file:`
              : `Installed somewhere the app does not look? Choose the ${chosen.label} file:`}
          </p>
          <CliPathChooser
            key={chosen.provider}
            provider={chosen.provider}
            label={chosen.label}
            chosen={chosen.preflight.chosen}
            otherNode={null}
            onChosen={(info) => {
              useProviderStore.getState().replace(info);
              setChoosing(null);
            }}
          />
        </div>
      )}
    </div>
  );
}

function AgentTile({
  info,
  disabled,
  canChoose,
  choosing,
  onChoose,
}: {
  info: ProviderInfo;
  disabled: boolean;
  canChoose: boolean;
  choosing: boolean;
  onChoose: () => void;
}) {
  const p = info.preflight;
  const r = readiness(p);
  const pending = useProviderStore((s) => s.pending.includes(info.provider));
  const source = sourceText(p.source);
  return (
    <div
      className="min-w-0 space-y-1 rounded-md border px-3 py-2.5"
      style={{ borderColor: r.ready ? 'var(--color-border)' : 'var(--color-warning)' }}
      data-testid={`agent-tile-${info.provider}`}
    >
      <div className="flex items-center justify-between gap-2">
        <span className="text-sm font-medium">{info.label}</span>
        <span
          className="flex shrink-0 items-center gap-1 text-xs"
          style={{ color: r.ready ? 'var(--color-success)' : 'var(--color-warning)' }}
          data-testid={`agent-readiness-${info.provider}`}
          data-ready={r.ready}
        >
          {r.ready ? (
            <CheckCircle2 className="h-3.5 w-3.5" />
          ) : (
            <AlertTriangle className="h-3.5 w-3.5" />
          )}
          {r.label}
        </span>
      </div>
      <div className="truncate font-mono text-xs" style={muted} title={p.binary ?? undefined}>
        {p.binary ? `${p.binary}${source ? ` (${source})` : ''}` : 'CLI not found'}
      </div>
      {p.binary && (
        <div className="text-xs" style={muted}>
          {p.version ? `${p.version} · ` : ''}
          {loginText(p.loggedIn)}
        </div>
      )}
      {p.problem && !pending && (
        <div className="text-xs" style={warning} data-testid={`agent-problem-${info.provider}`}>
          Fix: {p.problem}
        </div>
      )}
      {!disabled && !r.ready && <LoginActions info={info} pending={pending} />}
      {!disabled && p.otherNode && (
        <OtherNodeOffer
          provider={info.provider}
          otherNode={p.otherNode}
          onChosen={useProviderStore.getState().replace}
        />
      )}
      {canChoose && (
        <button
          type="button"
          className="text-xs underline"
          style={{ color: 'var(--color-primary)' }}
          onClick={onChoose}
          aria-expanded={choosing}
          data-testid={`agent-choose-${info.provider}`}
        >
          {p.binary ? 'Choose another file…' : 'Choose its file…'}
        </button>
      )}
    </div>
  );
}

/**
 * Log in and Check again for a CLI that is not ready. In the app Log in opens a terminal running
 * the CLI's login; in a browser it shows that command to copy. Either way the CLI is then checked
 * again each time the window regains focus, until it is ready.
 */
export function LoginActions({ info, pending }: { info: ProviderInfo; pending: boolean }) {
  const [shown, setShown] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [checking, setChecking] = useState(false);
  const projectPath = useProjectStore((s) => s.projectPath);
  const login = offersLogin(info);
  const store = useProviderStore.getState;

  const start = async () => {
    setError(null);
    const open = native?.loginInTerminal;
    if (open && projectPath) {
      const result = await open(info.provider, projectPath);
      if (!result.success) {
        setError(result.error ?? 'The terminal could not be opened.');
        setShown(true);
        return;
      }
    } else {
      setShown(true);
    }
    store().watchLogin(info.provider);
  };
  const recheck = async () => {
    setChecking(true);
    await store().recheck(info.provider);
    setChecking(false);
  };

  return (
    <div className="space-y-1.5 pt-1">
      {pending && (
        <p className="text-xs" style={{ color: 'var(--color-text-secondary)' }}>
          {native?.loginInTerminal && !shown
            ? `Finish logging in, in the terminal. Coming back to this window checks ${info.label} again.`
            : `Run the command below in a terminal and log in. Coming back to this window checks ${info.label} again.`}
        </p>
      )}
      {error && (
        <p className="text-xs" style={{ color: 'var(--color-error)' }}>
          {error}
        </p>
      )}
      {shown && info.login && <CommandLine text={info.login} provider={info.provider} />}
      <div className="flex flex-wrap gap-1.5">
        {login && !pending && (
          <Button
            type="button"
            size="sm"
            className="h-7 text-xs"
            onClick={() => void start()}
            data-testid={`agent-login-${info.provider}`}
          >
            <Terminal className="h-3.5 w-3.5" />
            Log in
          </Button>
        )}
        <Button
          type="button"
          size="sm"
          variant="outline"
          className="h-7 text-xs"
          disabled={checking}
          onClick={() => void recheck()}
          data-testid={`agent-recheck-${info.provider}`}
        >
          {checking && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
          Check again
        </Button>
      </div>
    </div>
  );
}

function CommandLine({ text, provider }: { text: string; provider: Provider }) {
  const [copied, setCopied] = useState(false);
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
    } catch {
      // The command stays selectable.
    }
  };
  return (
    <div
      className="flex items-center gap-1.5 rounded border px-2 py-1"
      style={{ borderColor: 'var(--color-border)' }}
    >
      <code
        className="min-w-0 flex-1 truncate select-all text-xs"
        title={text}
        data-testid={`agent-login-command-${provider}`}
      >
        {text}
      </code>
      <button
        type="button"
        className="flex shrink-0 items-center gap-1 text-xs"
        style={muted}
        onClick={() => void copy()}
        aria-label="Copy the command"
      >
        <Copy className="h-3.5 w-3.5" />
        {copied ? 'Copied' : 'Copy'}
      </button>
    </div>
  );
}
