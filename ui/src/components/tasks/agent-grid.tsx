/**
 * "Agents on this machine": one compact tile per CLI with whether it is ready (its version and
 * login, or what to fix, in that label's tooltip), the file the app runs, and what to do about a
 * problem: Log in (a terminal in the app, the command to copy in a browser), Check again, "Choose
 * its file…" (one chooser at a time, full width under the grid) or the copy found under another
 * Node. Information only: the phase rows choose the agents. Used by the task dialogs and Settings.
 */

import { useState, type ReactNode } from 'react';
import { AlertTriangle, CheckCircle2, Copy, Loader2, Terminal } from 'lucide-react';
import { Button } from '@/components/ui/button';
import type { Provider } from '@/lib/api/types/Provider';
import type { ProviderInfo } from '@/lib/api/types/ProviderInfo';
import { readiness } from '@/lib/agent-form';
import { loginText, loginWaitText, offersLogin } from '@/lib/cli-login';
import { canChooseCli, offerCliChoice, sourceText } from '@/lib/cli-path';
import { native } from '@/lib/native';
import { useProjectStore } from '@/store/project-store';
import { isPending, startLogin, useProviderStore } from '@/store/provider-store';
import { CliPathChooser, OtherNodeOffer } from './cli-path-chooser';

const muted = { color: 'var(--color-text-muted)' };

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
  const pending = useProviderStore((s) => isPending(s, info.provider));
  const source = sourceText(p.source);
  const detail = tileDetail(p);
  const choose = canChoose && (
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
  );
  return (
    <div
      className="min-w-0 space-y-1 rounded-md border px-3 py-2"
      style={{ borderColor: r.ready ? 'var(--color-border)' : 'var(--color-warning)' }}
      data-testid={`agent-tile-${info.provider}`}
    >
      <div className="flex items-center justify-between gap-2">
        <span className="text-sm font-medium">{info.label}</span>
        {/* The version and login, or what to fix, in its tooltip (keyboard: focus it). */}
        <span
          className="flex shrink-0 cursor-help items-center gap-1 rounded-sm text-xs focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          style={{ color: r.ready ? 'var(--color-success)' : 'var(--color-warning)' }}
          title={detail ?? undefined}
          tabIndex={detail ? 0 : undefined}
          data-testid={`agent-readiness-${info.provider}`}
          data-ready={r.ready}
        >
          {r.ready ? (
            <CheckCircle2 className="h-3.5 w-3.5" />
          ) : (
            <AlertTriangle className="h-3.5 w-3.5" />
          )}
          {r.label}
          {detail && (
            <span
              className="sr-only"
              data-testid={p.problem ? `agent-problem-${info.provider}` : undefined}
            >
              {`: ${detail}`}
            </span>
          )}
        </span>
      </div>
      {p.binary && (
        <div className="truncate font-mono text-xs" style={muted} title={p.binary}>
          {`${p.binary}${source ? ` (${source})` : ''}`}
        </div>
      )}
      {!disabled && !r.ready && <LoginActions info={info} pending={pending} extra={choose} />}
      {!disabled && p.otherNode && (
        <OtherNodeOffer
          provider={info.provider}
          otherNode={p.otherNode}
          onChosen={useProviderStore.getState().replace}
        />
      )}
      {(disabled || r.ready) && choose}
    </div>
  );
}

/**
 * The readiness label's tooltip: what to fix when the CLI has a problem, else its version and
 * login.
 */
export function tileDetail(p: ProviderInfo['preflight']): string | null {
  if (p.problem) return `Fix: ${p.problem}`;
  if (!p.binary) return null;
  return `${p.version ? `${p.version} · ` : ''}${loginText(p.loggedIn)}`;
}

/**
 * Log in and Check again for a CLI that is not ready. In the app Log in opens a terminal running
 * the CLI's login; in a browser, or when no terminal could be opened, it shows that command to
 * copy. Either way the CLI is then checked again each time the window regains focus, for a while
 * (`LOGIN_WATCH_MS`); Log in again starts over.
 */
export function LoginActions({
  info,
  pending,
  always = false,
  extra,
}: {
  info: ProviderInfo;
  pending: boolean;
  /** Offer Log in whenever there is a command (a task stopped for a login), not only when the
   * CLI's check says it is not logged in. */
  always?: boolean;
  /** Shown after the buttons on the same row (a tile's "Choose its file…"). */
  extra?: ReactNode;
}) {
  const inApp = Boolean(native?.loginInTerminal);
  /** The terminal could not be opened (here or from a row's Log in): the command is shown. */
  const failed = useProviderStore((s) => s.noTerminal.includes(info.provider));
  const [starting, setStarting] = useState(false);
  const [checking, setChecking] = useState(false);
  const projectPath = useProjectStore((s) => s.projectPath);
  const login = always ? info.preflight.binary !== null && info.login !== null : offersLogin(info);
  const showCommand = info.login !== null && (failed || (!inApp && pending));

  const start = async () => {
    if (starting) return;
    setStarting(true);
    if (inApp) await startLogin(info.provider, projectPath);
    else useProviderStore.getState().watchLogin(info.provider);
    setStarting(false);
  };
  const recheck = async () => {
    setChecking(true);
    await useProviderStore.getState().recheck(info.provider);
    setChecking(false);
  };

  return (
    <div className="space-y-1.5 pt-1">
      {pending && (
        <p className="text-xs" style={{ color: 'var(--color-text-secondary)' }}>
          {loginWaitText(info.label, inApp && !failed)}
        </p>
      )}
      {showCommand && info.login && <CommandLine text={info.login} provider={info.provider} />}
      <div className="flex flex-wrap items-center gap-1.5">
        {login && (
          <Button
            type="button"
            size="sm"
            className="h-7 text-xs"
            disabled={starting}
            onClick={() => void start()}
            data-testid={`agent-login-${info.provider}`}
          >
            {starting ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : (
              <Terminal className="h-3.5 w-3.5" />
            )}
            {pending ? 'Log in again' : 'Log in'}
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
        {extra && <span className="pl-1">{extra}</span>}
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
      {/^(& |Remove-Item )/.test(text) && (
        <span className="shrink-0 text-xs" style={muted}>
          PowerShell
        </span>
      )}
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
