import { describe, expect, it } from 'vitest';
import type { Planning } from '@/lib/api/types/Planning';
import type { Run } from '@/lib/api/types/Run';
import type { Task } from '@/lib/api/types/Task';
import { planReviewState } from './planning';

function task(planning: Partial<Planning>, over: Partial<Task> = {}): Task {
  return {
    schema: 1,
    id: 'task-1',
    title: 'T',
    createdAt: 0,
    updatedAt: 0,
    phase: 'planning',
    agents: {
      planning: { provider: 'claude' },
      dev: { provider: 'claude' },
      qa: { provider: 'claude' },
    },
    requirePlanApproval: true,
    planning: { stage: 'plan_ready', plan: '# Plan', ...planning },
    ...over,
  };
}

function run(over: Partial<Run> = {}): Run {
  return {
    id: 'run-1',
    kind: 'plan',
    state: 'running',
    attempt: 1,
    startedAt: 0,
    updatedAt: 0,
    ...over,
  };
}

describe('planReviewState', () => {
  it('is reviewable at plan_ready with nothing running', () => {
    expect(planReviewState(task({})).kind).toBe('reviewable');
  });

  it('stays reviewable while a diagram is being fixed', () => {
    const fixing = task({ diagramFix: [{ index: 0, error: 'x' }] }, { run: run() });
    expect(planReviewState(fixing).kind).toBe('reviewable');
  });

  it('shows a revision from the moment it is asked for until the new plan arrives', () => {
    // No run yet: waiting for Start (the server may have stopped before the run began).
    expect(planReviewState(task({ revision: 'more tests' }))).toEqual({
      kind: 'revision_halted',
      status: { kind: 'ready' },
    });
    expect(planReviewState(task({ revision: 'more tests' }, { run: run() })).kind).toBe('revising');
    expect(
      planReviewState(task({ revision: 'x' }, { run: run({ state: 'failed', error: 'boom' }) }))
    ).toEqual({ kind: 'revision_halted', status: { kind: 'failed', error: 'boom' } });
  });

  it('is closed when the task moved on or the plan was approved', () => {
    expect(planReviewState(task({ stage: 'approved' }))).toEqual({
      kind: 'closed',
      message: 'The plan has been approved.',
    });
    expect(planReviewState(task({}, { phase: 'in_progress' }))).toEqual({
      kind: 'closed',
      message: 'The task has moved to In Progress.',
    });
    expect(planReviewState(task({ stage: 'not_started' })).kind).toBe('closed');
  });
});
