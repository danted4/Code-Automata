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
import { useNavigate } from 'react-router';
import { GitBranch, Info, Loader2, Trash2 } from 'lucide-react';
import { Card, CardHeader, CardTitle, CardDescription, CardContent } from '@/components/ui/card';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { api } from '@/lib/api';
import type { Task } from '@/lib/api/types/Task';
import { hasWorktrees } from '@/lib/review-summary';
import { discussionPath } from '@/lib/discussion';
import {
  ACTION_LABELS,
  primaryAction,
  progress,
  PROVIDER_LABELS,
  rateLimitText,
  repoChips,
  reworkLabel,
  statusBadge,
  taskStatus,
  type TaskStatus,
} from '@/lib/task-view';
import { act } from '@/store/task-store';
import { useSyncStore } from '@/store/project-sync';
import { useTaskViewStore, type TaskView } from '@/store/task-view-store';

/** The dialog a click opens (`null`: the discussion page instead). */
function viewFor(status: TaskStatus): TaskView | null {
  switch (status.kind) {
    case 'needs_reply':
      return null;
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

function ProgressRow({ label, done, total }: { label: string; done: number; total: number }) {
  if (total === 0) return null;
  const pct = Math.round((done / total) * 100);
  return (
    <div className="space-y-1">
      <div
        className="flex justify-between text-xs"
        style={{ color: 'var(--color-text-secondary)' }}
      >
        <span>{label}</span>
        <span>
          {done}/{total}
        </span>
      </div>
      <div className="h-1.5 rounded-full" style={{ background: 'var(--color-border)' }}>
        <div
          className="h-1.5 rounded-full transition-all"
          style={{ width: `${pct}%`, background: 'var(--color-primary)' }}
        />
      </div>
    </div>
  );
}

export function TaskCard({ task }: { task: Task }) {
  const show = useTaskViewStore((s) => s.show);
  const setView = (view: TaskView) => show(task.id, view);
  const navigate = useNavigate();
  const [busy, setBusy] = useState(false);
  const reworkLimit = useSyncStore((s) => s.settings?.reworkLimit ?? null);
  const { attributes, listeners, setNodeRef, isDragging } = useDraggable({ id: task.id });

  const status = taskStatus(task);
  const chips = repoChips(task);
  const action = primaryAction(status);
  const badge = statusBadge(status);
  const rework = reworkLabel(task, reworkLimit);
  const dev = progress(task, 'dev');
  const qa = progress(task, 'qa');

  const runAction = async (e: MouseEvent) => {
    e.stopPropagation();
    switch (action) {
      case 'discuss':
        return navigate(discussionPath(task.id));
      case 'review_plan':
        return setView('plan');
      case 'decide':
        return setView('decision');
      case 'human_review':
        return setView('review');
      case null:
        return;
    }
    setBusy(true);
    const command = {
      pause: api.tasks.pause,
      resume: api.tasks.resume,
      retry: api.tasks.resume,
      resume_now: api.tasks.resume,
      start: api.tasks.start,
    }[action];
    await act(() => command(task.id));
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
        onClick={() => {
          const view = viewFor(status);
          if (view) setView(view);
          else navigate(discussionPath(task.id));
        }}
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
          {rework && (
            <Badge
              data-testid="task-rework"
              variant="outline"
              style={{ borderColor: 'var(--color-warning)', color: 'var(--color-warning)' }}
            >
              {rework}
            </Badge>
          )}
          <ProgressRow label="Development" done={dev.done} total={dev.total} />
          <ProgressRow label="QA" done={qa.done} total={qa.total} />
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
