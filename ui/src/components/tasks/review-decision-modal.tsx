/**
 * Review Decision: the automatic rework rounds stopped with findings still open, and the task
 * waits in AI Review for the user. One more round (accepting some findings as they are and
 * sending the rest back), replan with the findings, delete, or accept everything as it is.
 */

import { useState } from 'react';
import { AlertTriangle, Loader2 } from 'lucide-react';
import {
  Dialog,
  DialogBody,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Button } from '@/components/ui/button';
import { Textarea } from '@/components/ui/textarea';
import { api } from '@/lib/api';
import { decisionView, roundRequest } from '@/lib/findings';
import { reposToCheck } from '@/lib/review-summary';
import { act, useTask } from '@/store/task-store';
import { useTaskViewStore } from '@/store/task-view-store';
import { FindingItem } from './findings-list';
import type { TaskModalProps } from './modal-props';

type Busy = 'round' | 'replan' | 'accept' | null;

const secondary = { color: 'var(--color-text-secondary)' };
const muted = { color: 'var(--color-text-muted)' };

export function ReviewDecisionModal({ taskId, open, onOpenChange }: TaskModalProps) {
  const task = useTask(taskId);
  const show = useTaskViewStore((s) => s.show);
  const [busy, setBusy] = useState<Busy>(null);
  /** Findings ticked "accept as is", with the user's note for each. */
  const [accepted, setAccepted] = useState<Record<string, string | undefined>>({});
  const [note, setNote] = useState('');
  const [confirmReplan, setConfirmReplan] = useState(false);
  if (!task) return null;
  const view = decisionView(task, reposToCheck(task));

  if (!view) {
    return (
      <Dialog open={open} onOpenChange={onOpenChange}>
        <DialogContent className="sm:max-w-[600px]" data-testid="decision-modal">
          <DialogHeader>
            <DialogTitle>Review decision</DialogTitle>
            <DialogDescription>{task.title}</DialogDescription>
          </DialogHeader>
          <DialogBody>
            <p className="text-sm" style={secondary} data-testid="decision-none">
              This task is not waiting for a decision.
            </p>
          </DialogBody>
          <DialogFooter>
            <Button variant="outline" onClick={() => onOpenChange(false)}>
              Close
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    );
  }

  const { accept, sendsBack } = roundRequest(view, accepted);
  const toggle = (id: string) =>
    setAccepted((a) => {
      const next = { ...a };
      if (next[id] === undefined) next[id] = '';
      else delete next[id];
      return next;
    });

  const oneMoreRound = async () => {
    setBusy('round');
    const done = await act(
      () => api.tasks.decideRound(task.id, accept, note.trim()),
      view.rerunChecks
        ? 'Running the checks again'
        : sendsBack
          ? 'One more round started'
          : 'Accepted; on to Human Review'
    );
    setBusy(null);
    if (done) onOpenChange(false);
  };

  const replan = async () => {
    setBusy('replan');
    const done = await act(() => api.tasks.move(task.id, 'planning'), 'Back to planning');
    setBusy(null);
    if (done) onOpenChange(false);
  };

  const acceptAll = async () => {
    setBusy('accept');
    const done = await act(
      () => api.tasks.acceptFindings(task.id, note.trim()),
      'Accepted; on to Human Review'
    );
    setBusy(null);
    if (done) onOpenChange(false);
  };

  return (
    <Dialog open={open} onOpenChange={busy ? undefined : onOpenChange}>
      <DialogContent className="sm:max-w-[760px]" data-testid="decision-modal">
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            <AlertTriangle className="w-4 h-4" style={{ color: 'var(--color-warning)' }} />
            Review needs your decision
          </DialogTitle>
          <DialogDescription>{task.title}</DialogDescription>
        </DialogHeader>
        <DialogBody className="space-y-4 py-2 text-sm">
          <p data-testid="decision-reason" style={secondary}>
            {view.reason} (review round {view.round}).
            {view.checksFailed && ' The automated checks are still failing.'}
          </p>
          {(view.cost.dev || view.cost.qa) && (
            <p data-testid="decision-cost" className="text-xs" style={muted}>
              So far: {view.cost.dev && `development ${view.cost.dev}`}
              {view.cost.dev && view.cost.qa && ', '}
              {view.cost.qa && `review ${view.cost.qa}`}.
            </p>
          )}
          {view.recommendation && (
            <div
              data-testid="decision-recommendation"
              className="rounded-md border p-2 text-xs whitespace-pre-wrap"
              style={{ borderColor: 'var(--color-info)', ...secondary }}
            >
              <span className="font-medium" style={{ color: 'var(--color-info)' }}>
                The engine review recommends:{' '}
              </span>
              {view.recommendation}
            </div>
          )}

          <section className="space-y-2">
            <h3 className="font-medium" style={{ color: 'var(--color-text-primary)' }}>
              Open findings ({view.open.length})
            </h3>
            <p className="text-xs" style={muted}>
              Tick a finding to accept it as it is; the others go back to development for one more
              round.
            </p>
            <ul className="space-y-2">
              {view.open.map((f) => {
                const isAccepted = accepted[f.id] !== undefined;
                return (
                  <FindingItem key={f.id} finding={f}>
                    <label className="flex items-center gap-2 pt-1" style={secondary}>
                      <input
                        type="checkbox"
                        data-testid={`decision-accept-${f.id}`}
                        checked={isAccepted}
                        onChange={() => toggle(f.id)}
                      />
                      Accept as is
                    </label>
                    {isAccepted && (
                      <input
                        data-testid={`decision-accept-note-${f.id}`}
                        className="w-full rounded border px-2 py-1 text-xs"
                        style={{
                          borderColor: 'var(--color-border)',
                          background: 'var(--color-background)',
                          color: 'var(--color-text-primary)',
                        }}
                        placeholder="Why (goes into the pull request)"
                        value={accepted[f.id] ?? ''}
                        onChange={(e) => setAccepted((a) => ({ ...a, [f.id]: e.target.value }))}
                      />
                    )}
                  </FindingItem>
                );
              })}
            </ul>
          </section>

          <section className="space-y-1">
            <label className="text-xs font-medium" style={secondary} htmlFor="decision-note">
              A note for development (optional)
            </label>
            <Textarea
              id="decision-note"
              data-testid="decision-note"
              rows={2}
              value={note}
              onChange={(e) => setNote(e.target.value)}
              placeholder="What to focus on, or why you accept the rest"
            />
          </section>

          {confirmReplan && (
            <div
              data-testid="decision-replan-confirm"
              className="flex flex-wrap items-center gap-2 rounded-md border p-2 text-xs"
              style={{ borderColor: 'var(--color-warning)', ...secondary }}
            >
              <span className="flex-1">
                Back to planning: the subtasks are cleared and the planner revises the plan with
                these findings. The work so far stays on the branch.
              </span>
              <Button
                variant="outline"
                size="sm"
                className="h-7 px-2 text-xs"
                onClick={() => setConfirmReplan(false)}
              >
                Cancel
              </Button>
              <Button
                size="sm"
                className="h-7 px-2 text-xs"
                data-testid="decision-replan-yes"
                disabled={busy !== null}
                onClick={replan}
              >
                {busy === 'replan' ? <Loader2 className="w-3 h-3 animate-spin" /> : 'Replan'}
              </Button>
            </div>
          )}
        </DialogBody>
        <DialogFooter className="flex flex-wrap gap-2 sm:justify-between">
          <div className="flex gap-2">
            <Button
              variant="outline"
              data-testid="decision-delete"
              disabled={busy !== null}
              onClick={() => show(task.id, 'delete')}
            >
              Delete task
            </Button>
            <Button
              variant="outline"
              data-testid="decision-replan"
              disabled={busy !== null}
              onClick={() => setConfirmReplan(true)}
            >
              Replan
            </Button>
          </div>
          <div className="flex gap-2">
            <Button
              variant="outline"
              data-testid="decision-accept-all"
              disabled={busy !== null}
              onClick={acceptAll}
            >
              {busy === 'accept' ? (
                <Loader2 className="w-4 h-4 animate-spin" />
              ) : (
                'Accept all as is'
              )}
            </Button>
            <Button
              data-testid="decision-round"
              disabled={busy !== null}
              onClick={oneMoreRound}
              style={{ background: 'var(--color-primary)', color: 'var(--color-primary-text)' }}
            >
              {busy === 'round' ? (
                <Loader2 className="w-4 h-4 animate-spin" />
              ) : view.rerunChecks ? (
                'Run the checks again'
              ) : sendsBack ? (
                `One more round (${sendsBack} back to dev)`
              ) : (
                'Accept ticked and continue'
              )}
            </Button>
          </div>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
