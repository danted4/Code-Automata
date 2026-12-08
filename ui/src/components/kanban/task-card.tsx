/**
 * Task Card: one task on the board.
 *
 * The badge and the button come from `lib/task-view.ts`, which reads only the task file: what is
 * running, paused, interrupted (the app quit or crashed mid-step), failed, or waiting on the user.
 * A click opens the view that fits: the planning discussion, plan review, a review decision,
 * human review, else the details.
 */

import { useDraggable } from '@dnd-kit/core';
import { useState, type MouseEvent } from 'react';
import { GitBranch, Info, Loader2, Trash2 } from 'lucide-react';
import { Card, CardHeader, CardTitle, CardDescription, CardContent } from '@/components/ui/card';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import type { Task } from '@/lib/api/types/Task';
import { hasWorktrees } from '@/lib/review-summary';
import {
  ACTION_LABELS,
  primaryAction,
  progress,
  type Progress,
  type LoginState,
  loggedOutText,
  PROVIDER_LABELS,
  rateLimitText,
  repoChips,
  reworkLabel,
  statusBadge,
  taskStatus,
  type TaskStatus,
} from '@/lib/task-view';
import { runTaskAction } from '@/store/task-actions';
import { useProjectStore } from '@/store/project-store';
import { startLogin, useLoginState, useProviderStore } from '@/store/provider-store';
import { useSyncStore } from '@/store/project-sync';
import { useTaskViewStore, type TaskView } from '@/store/task-view-store';

/** The dialog a click opens. */
function viewFor(status: TaskStatus): TaskView {
  switch (status.kind) {
    case 'needs_reply':
      return 'discussion';
    case 'needs_plan_review':
      return 'plan';
    case 'needs_decision':
      return 'decision';
    case 'in_review':
      return 'review';
    default:
      return 'details';
  }
}

/**
 * One continuous bar: finished subtasks solid from the left, then the running subtask's slice
 * (one subtask wide), faded, pulsing while it is worked on and still when its run stopped, then
 * the empty track. The done count pulses with the slice.
 */
export function ProgressRow({ label, done, total, running }: { label: string } & Progress) {
  if (total === 0) return null;
  const pct = (done / total) * 100;
  const slice = running ? 100 / total : 0;
  const working = running === 'working';
  return (
    <div
      className="space-y-1"
      data-testid={`progress-${label.toLowerCase()}`}
      data-running={running ?? ''}
    >
      <div
        className="flex justify-between text-xs"
        style={{ color: 'var(--color-text-secondary)' }}
      >
        <span>{label}</span>
        <span>
          <span className={working ? 'progress-count-pulse' : undefined}>{done}</span>/{total}
        </span>
      </div>
      <div
        className="relative h-1.5 overflow-hidden rounded-full"
        style={{ background: 'var(--color-border)' }}
      >
        <div
          className="absolute inset-y-0 left-0 transition-all"
          style={{ width: `${pct}%`, background: 'var(--color-primary)' }}
        />
        {running && (
          <div
            className={`absolute inset-y-0 transition-all ${working ? 'progress-slice-pulse' : ''}`}
            style={{
              left: `${pct}%`,
              width: `${slice}%`,
              background: 'var(--color-primary)',
              opacity: working ? undefined : 0.4,
            }}
          />
        )}
      </div>
    </div>
  );
}

export function TaskCard({ task }: { task: Task }) {
  const show = useTaskViewStore((s) => s.show);
  const setView = (view: TaskView) => show(task.id, view);
  const [busy, setBusy] = useState(false);
  const reworkLimit = useSyncStore((s) => s.settings?.reworkLimit ?? null);
  const { attributes, listeners, setNodeRef, isDragging } = useDraggable({ id: task.id });

  const status = taskStatus(task);
  const chips = repoChips(task);
  const login = useLoginState();
  const projectPath = useProjectStore((s) => s.projectPath);
  const action = primaryAction(status, login);
  const badge = statusBadge(status);
  const rework = reworkLabel(task, reworkLimit);
  const dev = progress(task, 'dev');
  const qa = progress(task, 'qa');

  const runAction = async (e: MouseEvent) => {
    e.stopPropagation();
    switch (action) {
      case 'discuss':
        return setView('discussion');
      case 'review_plan':
        return setView('plan');
      case 'decide':
        return setView('decision');
      case 'human_review':
        return setView('review');
      case 'log_in': {
        if (busy) return;
        setBusy(true);
        // In a browser the details show the command to run.
        const opened =
          status.kind === 'logged_out' && (await startLogin(status.provider, projectPath));
        setBusy(false);
        if (!opened) setView('details');
        return;
      }
      case null:
        return;
    }
    setBusy(true);
    const done = await runTaskAction(task.id, action);
    // Refused as still logged out: check the CLI again, so the card says so.
    if (!done && status.kind === 'logged_out') {
      void useProviderStore.getState().recheck(status.provider);
    }
    setBusy(false);
  };

  return (
    <>
      <Card
        ref={setNodeRef}
        {...listeners}
        {...attributes}
        data-testid={`task-card-${task.id}`}
        data-status={status.kind}
        className="cursor-grab active:cursor-grabbing hover:shadow-lg transition-shadow"
        style={{
          opacity: isDragging ? 0.3 : 1,
          background: 'var(--color-surface)',
          borderColor: 'var(--color-border)',
        }}
        onClick={() => setView(viewFor(status))}
      >
        <CardHeader className="pb-3">
          <div className="flex items-start justify-between gap-2">
            <CardTitle
              data-testid="task-title"
              className="text-sm font-medium line-clamp-2"
              style={{ color: 'var(--color-text-primary)' }}
            >
              {task.title}
            </CardTitle>
            <div className="flex items-center gap-2 shrink-0">
              {status.kind === 'needs_decision' && (
                <span
                  data-testid="task-needs-you"
                  title="Review stopped with findings open: decide what happens next"
                  className="flex h-5 w-5 items-center justify-center rounded-full text-xs font-bold animate-pulse"
                  style={{
                    background: 'var(--color-warning)',
                    color: '#ffffff',
                    boxShadow: '0 0 8px var(--color-warning)',
                  }}
                >
                  !
                </span>
              )}
              <Badge
                data-testid="task-status"
                className="whitespace-nowrap"
                style={{ background: badge.bg, color: '#ffffff' }}
              >
                {badge.label}
              </Badge>
              <button
                onClick={(e) => {
                  e.stopPropagation();
                  setView('delete');
                }}
                className="p-1 rounded hover:opacity-70 transition-opacity"
                style={{ color: 'var(--color-destructive)' }}
                aria-label="Delete task"
                data-testid="delete-task-button"
              >
                <Trash2 className="w-4 h-4" />
              </button>
            </div>
          </div>
          {task.description && (
            <CardDescription
              data-testid="task-description"
              className="line-clamp-2 text-xs"
              style={{ color: 'var(--color-text-secondary)' }}
            >
              {task.description}
            </CardDescription>
          )}
          <div
            className="flex items-center gap-2 mt-2 text-xs"
            style={{ color: 'var(--color-text-muted)' }}
          >
            <span data-testid="task-agent">
              {PROVIDER_LABELS[task.agents.dev.provider] ?? task.agents.dev.provider}
            </span>
            {hasWorktrees(task) && (
              <span className="flex items-center gap-1 min-w-0">
                <GitBranch className="w-3 h-3 shrink-0" />
                <span className="font-mono truncate">code-automata/{task.id}</span>
              </span>
            )}
          </div>
          {chips.length > 0 && (
            <div className="flex flex-wrap gap-1 mt-1" data-testid="task-repos">
              {chips.map((repo) => (
                <span
                  key={repo}
                  className="px-1.5 py-0.5 rounded font-mono text-[10px]"
                  style={{
                    background: 'var(--color-surface-hover)',
                    color: 'var(--color-text-secondary)',
                  }}
                >
                  {repo}
                </span>
              ))}
            </div>
          )}
        </CardHeader>

        <CardContent className="pt-0 space-y-2">
          {status.kind === 'working' && (
            <div
              data-testid="task-activity"
              className="flex items-center gap-2 text-xs"
              style={{ color: 'var(--color-text-secondary)' }}
            >
              <Loader2 className="w-3 h-3 animate-spin" />
              <span className="truncate">{status.label}</span>
            </div>
          )}
          {status.kind === 'failed' && (
            <p
              data-testid="task-error"
              className="text-xs line-clamp-3"
              style={{ color: 'var(--color-error)' }}
            >
              {status.error}
            </p>
          )}
          {status.kind === 'rate_limited' && (
            <p
              data-testid="task-rate-limited"
              className="text-xs"
              style={{ color: 'var(--color-warning)' }}
              title={status.error}
            >
              {rateLimitText(status.resumesAt, status.estimated)}
            </p>
          )}
          {status.kind === 'interrupted' && (
            <p className="text-xs" style={{ color: 'var(--color-text-secondary)' }}>
              Stopped when the app closed. Resume continues where it left off.
            </p>
          )}
          {status.kind === 'logged_out' && (
            <LoggedOutLine status={status} login={login(status.provider)} />
          )}
          {rework && (
            <Badge
              data-testid="task-rework"
              variant="outline"
              style={{ borderColor: 'var(--color-warning)', color: 'var(--color-warning)' }}
            >
              {rework}
            </Badge>
          )}
          <ProgressRow label="Development" {...dev} />
          <ProgressRow label="QA" {...qa} />
          <div className="flex gap-2">
            {action && (
              <Button
                data-testid={`task-action-${action}`}
                size="sm"
                className="flex-1 text-xs"
                disabled={busy}
                onClick={runAction}
                onPointerDown={(e) => e.stopPropagation()}
                style={{ background: 'var(--color-primary)', color: 'var(--color-primary-text)' }}
              >
                {busy ? <Loader2 className="w-3 h-3 animate-spin" /> : ACTION_LABELS[action]}
              </Button>
            )}
            {/* The card click opens the discussion, plan or review when one is waiting; details are
                always one button away. */}
            <Button
              data-testid="task-details-button"
              size="sm"
              variant="outline"
              className={action ? 'text-xs' : 'flex-1 text-xs'}
              onClick={(e) => {
                e.stopPropagation();
                setView('details');
              }}
              onPointerDown={(e) => e.stopPropagation()}
              aria-label="Task details"
            >
              <Info className="w-3 h-3" />
              {action ? null : <span className="ml-1">Details</span>}
            </Button>
          </div>
        </CardContent>
      </Card>
    </>
  );
}

/** A logged-out card: the CLI's own words, then what to do as its last check stands. */
function LoggedOutLine({
  status,
  login,
}: {
  status: Extract<TaskStatus, { kind: 'logged_out' }>;
  login: LoginState;
}) {
  const { said, next } = loggedOutText(status, login);
  return (
    <div data-testid="task-logged-out" className="space-y-0.5 text-xs">
      <p className="line-clamp-2" style={{ color: 'var(--color-warning)' }} title={status.error}>
        {said}
      </p>
      <p style={{ color: 'var(--color-text-secondary)' }}>{next}</p>
    </div>
  );
}
