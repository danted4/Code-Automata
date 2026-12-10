/**
 * The agents of a task, in the new-task and edit-task dialogs: "Agents on this machine" (folded
 * to a tick or warning per CLI; open, the grid: each CLI's readiness, file, login and fixes)
 * above one row per phase (Planning,
 * Development, QA review), each a CLI, a model and, where the CLI takes one, an effort. "Use the
 * same agent…" folds the rows into one ("Agent"); unticking brings back the per-phase choices.
 */

import { useEffect, useId, useState } from 'react';
import { AlertTriangle, CheckCircle2, ChevronDown, Loader2, Lock } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { NativeSelect } from '@/components/ui/native-select';
import { api } from '@/lib/api';
import type { ModelList } from '@/lib/api/types/ModelList';
import type { Provider } from '@/lib/api/types/Provider';
import type { ProviderInfo } from '@/lib/api/types/ProviderInfo';
import {
  AGENT_PHASES,
  AGENT_PHASE_LABELS,
  type AgentDraft,
  type AgentLock,
  type AgentPhase,
  type PhaseDrafts,
  anyInstalled,
  freshDraft,
  mergeDrafts,
  modeHint,
  modeLabel,
  modeOptions,
  modelHint,
  notReadyText,
  providerChoices,
  readiness,
  sameDrafts,
  splitDrafts,
  takesMode,
} from '@/lib/agent-form';
import { offersLogin } from '@/lib/cli-login';
import { useProjectStore } from '@/store/project-store';
import { startLogin, useProviderStore } from '@/store/provider-store';
import { AgentGrid } from './agent-grid';

export type ProvidersState = {
  /** Null while loading. */
  providers: ProviderInfo[] | null;
  error: string | null;
  retry: () => void;
};

/**
 * The server's providers with their preflight, from the shared store (`store/provider-store.ts`),
 * checked again each time a calling dialog mounts.
 */
export function useProviders(): ProvidersState {
  const providers = useProviderStore((s) => s.providers);
  const error = useProviderStore((s) => s.error);
  useEffect(() => {
    void useProviderStore.getState().load();
  }, []);
  const store = useProviderStore.getState();
  return { providers, error, retry: store.retry };
}

/** Each CLI's model list, asked once per page load (the server keeps it fresh). */
const modelLists = new Map<Provider, Promise<ModelList>>();

function useModels(provider: Provider | null): ModelList | null {
  const [list, setList] = useState<ModelList | null>(null);
  useEffect(() => {
    if (!provider) return;
    let cancelled = false;
    let pending = modelLists.get(provider);
    if (!pending) {
      pending = api.models(provider);
      // A failed ask is tried again next time.
      pending.catch(() => modelLists.delete(provider));
      modelLists.set(provider, pending);
    }
    pending
      .then((l) => {
        if (!cancelled) setList(l);
      })
      .catch(() => {
        if (!cancelled) setList(null);
      });
    return () => {
      cancelled = true;
    };
  }, [provider]);
  return list && list.provider === provider ? list : null;
}

const OTHER = '__other__';

/**
 * The provider's effort (or Amp's mode): "Default" (the CLI decides) or one of its levels. A
 * value the list does not know, saved on the task earlier, is kept and shown as it is.
 */
export function ModeField({
  id,
  provider,
  value,
  disabled,
  named,
  onChange,
  ariaLabel,
}: {
  id: string;
  provider: Provider | null;
  value: string;
  disabled?: boolean;
  /** Name the field in each option ("Effort: high"), where no label sits above it. */
  named?: boolean;
  /** The select's name for assistive tech, where several rows each have one. */
  ariaLabel?: string;
  onChange: (mode: string) => void;
}) {
  const label = modeLabel(provider);
  const levels = modeOptions(provider);
  const known = value === '' || levels.includes(value);
  const [typing, setTyping] = useState(false);
  const other = typing || !known;
  const text = (t: string) => (named ? `${label}: ${t}` : t);
  return (
    <div className="space-y-1.5">
      <NativeSelect
        id={id}
        data-testid={id}
        aria-label={ariaLabel ?? label}
        className={selectClass}
        value={other ? OTHER : value}
        disabled={disabled}
        onChange={(e) => {
          const v = e.target.value;
          setTyping(v === OTHER);
          onChange(v === OTHER ? value : v);
        }}
      >
        <option value="">{text('Default (the CLI decides)')}</option>
        {levels.map((m) => (
          <option key={m} value={m}>
            {text(m)}
          </option>
        ))}
        <option value={OTHER}>{text('Other…')}</option>
      </NativeSelect>
      {other && (
        <Input
          data-testid={`${id}-other`}
          aria-label={`${label}, as the CLI takes it`}
          placeholder={`${label}, as the CLI takes it`}
          value={value}
          disabled={disabled}
          onChange={(e) => onChange(e.target.value)}
        />
      )}
    </div>
  );
}

const selectClass = 'w-full min-w-0';

/**
 * A model: "Default" (the CLI picks), one of the CLI's own models (or the app's list for a CLI
 * that cannot list them), or "Other…" with a typed id.
 */
export function ModelField({
  id,
  provider,
  value,
  disabled,
  onChange,
  ariaLabel,
}: {
  id: string;
  provider: Provider | null;
  value: string;
  disabled?: boolean;
  ariaLabel?: string;
  onChange: (model: string) => void;
}) {
  const list = useModels(provider);
  const models = list?.models ?? [];
  const known = value === '' || models.some((m) => m.id === value);
  const [typing, setTyping] = useState(false);
  const other = typing || !known;
  return (
    <div className="space-y-1.5">
      <NativeSelect
        id={id}
        data-testid={id}
        aria-label={ariaLabel ?? 'Model'}
        className={selectClass}
        value={other ? OTHER : value}
        disabled={disabled}
        onChange={(e) => {
          const v = e.target.value;
          setTyping(v === OTHER);
          onChange(v === OTHER ? '' : v);
        }}
      >
        <option value="">Default (the CLI picks)</option>
        {models.map((m) => (
          <option key={m.id} value={m.id} title={m.id}>
            {m.label}
          </option>
        ))}
        <option value={OTHER}>Other…</option>
      </NativeSelect>
      {other && (
        <Input
          data-testid={`${id}-other`}
          placeholder="Model id, as the CLI takes it"
          value={value}
          disabled={disabled}
          onChange={(e) => onChange(e.target.value)}
        />
      )}
    </div>
  );
}

/**
 * The agents part of the task dialogs. `lock` is the phase whose step is working (edit dialog):
 * its row cannot change, nor the merged row while it shows. `editing`: the task's agents are
 * already chosen, so with no CLI installed its rows stay in sight, greyed out, rather than go.
 */
export function PhaseAgentPicker({
  state,
  value,
  onChange,
  lock = null,
  editing = false,
}: {
  state: ProvidersState;
  value: PhaseDrafts;
  onChange: (value: PhaseDrafts) => void;
  lock?: AgentLock | null;
  editing?: boolean;
}) {
  const { providers, error, retry } = state;
  /** The per-phase choices held when the box was ticked, and whether the merged row changed. */
  const [kept, setKept] = useState<PhaseDrafts | null>(null);
  const [mergedChanged, setMergedChanged] = useState(false);
  const list = providers ?? [];
  const noneInstalled = list.length > 0 && !anyInstalled(list);
  const showRows = !noneInstalled || editing;

  const toggleSame = (checked: boolean) => {
    if (checked) {
      const { merged, kept: before } = mergeDrafts(value);
      setKept(before);
      setMergedChanged(false);
      onChange(merged);
    } else {
      onChange(splitDrafts(value, kept, mergedChanged));
      setKept(null);
    }
  };
  const setPhase = (phase: AgentPhase, draft: AgentDraft) => {
    if (value.same) {
      setMergedChanged(true);
      onChange(sameDrafts(draft));
    } else {
      onChange({ ...value, [phase]: draft });
    }
  };

  return (
    <div className="space-y-3" data-testid="agent-picker">
      {error ? (
        <div
          className="flex items-center justify-between gap-3 rounded-md border p-3 text-sm"
          style={{ borderColor: 'var(--color-border)', color: 'var(--color-error)' }}
        >
          <span data-testid="agent-providers-error">Could not load the agents: {error}</span>
          <Button
            type="button"
            variant="outline"
            size="sm"
            onClick={retry}
            data-testid="agent-providers-retry"
          >
            Retry
          </Button>
        </div>
      ) : !providers ? (
        <div
          className="flex items-center gap-2 rounded-md border p-3 text-sm"
          style={{ borderColor: 'var(--color-border)', color: 'var(--color-text-muted)' }}
          data-testid="agent-providers-loading"
        >
          <Loader2 className="h-4 w-4 animate-spin" />
          Checking which agents are installed…
        </div>
      ) : list.length === 0 ? (
        <p className="text-sm" style={{ color: 'var(--color-error)' }}>
          The server offers no agents.
        </p>
      ) : (
        <MachineAgents list={list} />
      )}

      {/* Shown once the agents are known: the default (one agent, or one per phase) depends on
          which are ready, and the box must not flip under a click. With no CLI installed there
          is nothing to choose: a new task shows only the tiles and a line saying so; an edited
          one keeps its rows, greyed out, so its agents stay in sight. */}
      {providers && showRows && (
        <div className="flex items-center gap-2 pt-1">
          <Checkbox
            id="agent-same"
            data-testid="agent-same"
            checked={value.same}
            // Ticking copies development's agent to every phase, which a working phase other
            // than development would not take.
            disabled={noneInstalled || (!value.same && lock !== null && lock.phase !== 'dev')}
            onCheckedChange={(checked) => toggleSame(checked === true)}
          />
          <Label htmlFor="agent-same" className="cursor-pointer text-sm">
            Use the same agent for planning, development and QA
          </Label>
        </div>
      )}
      {providers && !noneInstalled && lock && value.same && (
        <p
          className="text-xs"
          style={{ color: 'var(--color-text-muted)' }}
          data-testid="agent-same-locked"
        >
          {lock.reason} Untick the box to change the other phases.
        </p>
      )}

      {providers && (
        <div data-testid="agent-phases">
          {noneInstalled && (
            <p
              className={showRows ? 'pb-2 text-xs' : 'text-xs'}
              style={{ color: 'var(--color-warning)' }}
              data-testid="agent-none-installed"
            >
              No agent is installed: install one, or choose its file above.
            </p>
          )}
          {showRows &&
            AGENT_PHASES.map((phase, i) => {
              const folded = value.same && phase !== 'dev';
              const merged = value.same && phase === 'dev';
              // A folding row keeps showing its own choice while it goes.
              const draft = folded ? (kept?.[phase] ?? value[phase]) : value[phase];
              const locked = lock !== null && (value.same || lock.phase === phase);
              return (
                <div
                  key={phase}
                  className="agent-row-fold"
                  data-folded={folded}
                  aria-hidden={folded || undefined}
                  inert={folded || undefined}
                >
                  <div>
                    <div className={i === 0 ? '' : 'pt-2'}>
                      <PhaseRow
                        id={merged ? 'all' : phase}
                        label={AGENT_PHASE_LABELS[phase]}
                        merged={merged}
                        draft={draft}
                        providers={list}
                        disabled={noneInstalled}
                        lockReason={locked ? lock.reason : null}
                        onChange={(d) => setPhase(phase, d)}
                      />
                    </div>
                  </div>
                </div>
              );
            })}
        </div>
      )}
    </div>
  );
}

/** One phase's CLI, model and effort; `merged`: the one row for every phase ("Agent"). */
function PhaseRow({
  id,
  label,
  merged,
  draft,
  providers,
  disabled,
  lockReason,
  onChange,
}: {
  id: string;
  label: string;
  merged: boolean;
  draft: AgentDraft;
  providers: ProviderInfo[];
  disabled: boolean;
  lockReason: string | null;
  onChange: (draft: AgentDraft) => void;
}) {
  const choices = providerChoices(providers, draft.provider);
  const info = providers.find((p) => p.provider === draft.provider);
  const note = draft.provider ? notReadyText(info, draft.provider) : null;
  const off = disabled || lockReason !== null;
  const hint = modeHint(draft.provider) ?? modelHint(draft.provider);
  return (
    <div className="space-y-1" data-testid={`agent-phase-${id}`}>
      <div className="grid items-center gap-2 sm:grid-cols-[7rem_minmax(0,1.1fr)_minmax(0,1fr)_minmax(0,0.9fr)]">
        <div className="relative flex h-5 items-center text-sm font-medium">
          <span className="agent-row-label absolute left-0" style={{ opacity: merged ? 0 : 1 }}>
            {label}
          </span>
          <span className="agent-row-label absolute left-0" style={{ opacity: merged ? 1 : 0 }}>
            Agent
          </span>
          {lockReason && (
            <span
              className="absolute right-1 flex"
              title={lockReason}
              style={{ color: 'var(--color-text-muted)' }}
              data-testid={`agent-locked-${id}`}
            >
              <Lock className="h-3.5 w-3.5" aria-hidden="true" />
              <span className="sr-only">{lockReason}</span>
            </span>
          )}
        </div>
        <NativeSelect
          data-testid={`agent-provider-${id}`}
          aria-label={`${merged ? 'Agent' : label}: CLI`}
          className={selectClass}
          value={draft.provider ?? ''}
          disabled={off}
          onChange={(e) => onChange(freshDraft(e.target.value as Provider))}
        >
          {draft.provider === null && <option value="">Choose a CLI</option>}
          {choices.ready.length > 0 && (
            <optgroup label="Ready">
              {choices.ready.map((c) => (
                <option key={c.provider} value={c.provider}>
                  {c.label}
                </option>
              ))}
            </optgroup>
          )}
          {choices.notReady.length > 0 && (
            <optgroup label="Not ready">
              {choices.notReady.map((c) => (
                <option key={c.provider} value={c.provider}>
                  {c.label}
                </option>
              ))}
            </optgroup>
          )}
        </NativeSelect>
        <ModelField
          key={`model-${draft.provider}`}
          id={`agent-model-${id}`}
          provider={draft.provider}
          value={draft.model}
          disabled={off}
          ariaLabel={`${merged ? 'Agent' : label}: model`}
          onChange={(model) => onChange({ ...draft, model })}
        />
        {takesMode(draft.provider) ? (
          <ModeField
            key={`mode-${draft.provider}`}
            id={`agent-mode-${id}`}
            provider={draft.provider}
            value={draft.mode}
            disabled={off}
            named
            ariaLabel={`${merged ? 'Agent' : label}: ${modeLabel(draft.provider).toLowerCase()}`}
            onChange={(mode) => onChange({ ...draft, mode })}
          />
        ) : (
          <span className="px-1 text-xs" style={{ color: 'var(--color-text-muted)' }}>
            {draft.provider === 'cursor' ? 'Effort is part of the model' : 'No effort setting'}
          </span>
        )}
      </div>
      {note && <NotReadyNote id={id} text={note} info={info} />}
      {hint && (
        <p
          className="text-xs sm:pl-[7.5rem]"
          style={{ color: 'var(--color-text-muted)' }}
          data-testid={`agent-hint-${id}`}
        >
          {hint}
        </p>
      )}
    </div>
  );
}

/** Under a row whose CLI is not ready: why, and Log in where a login fixes it. */
function NotReadyNote({ id, text, info }: { id: string; text: string; info?: ProviderInfo }) {
  const projectPath = useProjectStore((s) => s.projectPath);
  const [starting, setStarting] = useState(false);
  const login = info !== undefined && offersLogin(info);
  return (
    <div
      className="flex flex-wrap items-center gap-2 text-xs sm:pl-[7.5rem]"
      style={{ color: 'var(--color-warning)' }}
      data-testid={`agent-not-ready-${id}`}
    >
      <span>{text}</span>
      {login && info && (
        <Button
          type="button"
          size="sm"
          className="h-6 px-2 text-xs"
          disabled={starting}
          onClick={async () => {
            setStarting(true);
            // In a browser, or with no terminal, the tile above then shows the command to run
            // (the box of tiles opens when a login starts: MachineAgents).
            if (!(await startLogin(info.provider, projectPath))) {
              useProviderStore.getState().watchLogin(info.provider);
            }
            setStarting(false);
          }}
        >
          Log in
        </Button>
      )}
    </div>
  );
}

/**
 * "Agents on this machine", folded by default: its header shows a tick or a warning per CLI and
 * how many are ready; a click opens the tiles (and the header keeps only the count). It opens on
 * its own when no CLI is ready (at first, or after a check), since then the tiles say what to
 * do, and when a login starts from a phase row, since the tile is where its command and its
 * progress show. It never folds on its own, so never under a login the user started.
 */
export function MachineAgents({ list }: { list: ProviderInfo[] }) {
  const ready = list.filter((p) => readiness(p.preflight).ready).length;
  /** Each login attempt of a listed CLI (its start time) and each terminal that could not be
   * opened for one, so a second Log in on the same row counts as a new start. */
  const logins = useProviderStore((s) =>
    list
      .flatMap((p) => [
        p.provider in s.started ? `${p.provider}@${s.started[p.provider]}` : '',
        s.noTerminal.includes(p.provider) ? `${p.provider}!` : '',
      ])
      .filter(Boolean)
      .join(' ')
  );
  const [open, setOpen] = useState(() => ready === 0);
  // What the last render saw, to open on a change (React's adjust-state-while-rendering).
  const [seen, setSeen] = useState({ ready, logins });
  if (seen.ready !== ready || seen.logins !== logins) {
    const loginStarted = logins.split(' ').some((p) => p && !seen.logins.split(' ').includes(p));
    setSeen({ ready, logins });
    if ((ready === 0 && seen.ready !== 0) || loginStarted) setOpen(true);
  }
  const id = useId();
  return (
    <div
      className="rounded-md border"
      style={{ borderColor: 'var(--color-border)' }}
      data-testid="agent-machine"
    >
      <button
        type="button"
        className="flex w-full items-center justify-between gap-3 rounded-md px-3 py-2.5 text-left text-sm font-medium hover:bg-accent focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        aria-expanded={open}
        aria-controls={id}
        onClick={() => setOpen(!open)}
        data-testid="agent-machine-toggle"
      >
        <span>Agents on this machine</span>
        <span className="flex shrink-0 items-center gap-2">
          {!open && (
            <span className="flex items-center gap-1" data-testid="agent-machine-icons">
              {list.map((p) => {
                const r = readiness(p.preflight);
                const Icon = r.ready ? CheckCircle2 : AlertTriangle;
                return (
                  <span
                    key={p.provider}
                    title={`${p.label}: ${r.label}`}
                    data-testid={`agent-machine-icon-${p.provider}`}
                    data-ready={r.ready}
                  >
                    <span className="sr-only">{`${p.label}: ${r.label}`}</span>
                    <Icon
                      aria-hidden
                      className="h-4 w-4"
                      style={{ color: r.ready ? 'var(--color-success)' : 'var(--color-warning)' }}
                    />
                  </span>
                );
              })}
            </span>
          )}
          <span
            className="text-xs font-normal"
            style={{ color: 'var(--color-text-muted)' }}
            data-testid="agent-machine-count"
          >
            {ready} of {list.length} ready
          </span>
          <ChevronDown
            aria-hidden
            className={`h-4 w-4 transition-transform motion-reduce:transition-none ${open ? 'rotate-180' : ''}`}
            style={{ color: 'var(--color-text-muted)' }}
          />
        </span>
      </button>
      <div
        id={id}
        className="agent-row-fold"
        data-folded={!open}
        aria-hidden={!open || undefined}
        inert={!open || undefined}
      >
        <div>
          <div className="px-3 pb-3 pt-1">
            <AgentGrid providers={list} />
          </div>
        </div>
      </div>
    </div>
  );
}
