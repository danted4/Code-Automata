import { describe, expect, it } from 'vitest';
import type { Task } from '@/lib/api/types/Task';
import { attention, attentionText, attentionToast } from './attention';

function task(over: Partial<Task> = {}): Task {
  return {
    schema: 4,
    id: 'task-1',
    title: 'Paging',
    createdAt: 0,
    updatedAt: 0,
    phase: 'planning',
    agents: {
      planning: { provider: 'claude' },
      dev: { provider: 'claude' },
      qa: { provider: 'claude' },
    },
    requirePlanApproval: true,
    planning: { stage: 'discussing', discussion: { turns: 1 } },
    ...over,
  };
}

describe('attention', () => {
  it('asks for a login when a run stopped logged out, naming its CLI', () => {
    const out = task({
      phase: 'in_progress',
      run: {
        id: 'r',
        kind: 'dev',
        state: 'logged_out',
        provider: 'codex',
        attempt: 1,
        startedAt: 0,
        updatedAt: 0,
      },
    });
    expect(attention(out)).toBe('login');
    expect(attentionText(out, 'login')).toBe('Codex is logged out');
    const was = task({ phase: 'in_progress' });
    expect(attentionToast(was, out)).toEqual({
      title: 'Codex is logged out',
      description: 'Paging',
    });
    // Not while its details are open for that task.
    expect(attentionToast(was, out, { taskId: 'task-1', view: 'details' })).toBeNull();
  });

  it('names what the task waits for, as the engine does', () => {
    expect(attention(task())).toBe('reply');
    expect(
      attention(task({ planning: { stage: 'discussing', discussion: { turns: 1, pending: 'x' } } }))
    ).toBeNull();
    expect(attention(task({ planning: { stage: 'plan_ready', plan: 'p' } }))).toBe('plan_approval');
    // A diagram fix running: the plan still waits for approval (no second notification after).
    expect(
      attention(
        task({
          planning: { stage: 'plan_ready', plan: 'p', diagramFix: [{ index: 0, error: 'e' }] },
          run: { id: 'r', kind: 'plan', state: 'running', attempt: 1, startedAt: 0, updatedAt: 0 },
        })
      )
    ).toBe('plan_approval');
    expect(
      attention(
        task({ phase: 'ai_review', review: { reworkCount: 5, decision: { reason: 'limit' } } })
      )
    ).toBe('decision');
    expect(attention(task({ phase: 'human_review' }))).toBe('human_review');
    expect(attention(task({ phase: 'in_progress' }))).toBeNull();
  });

  it('toasts only when a task starts waiting for something new', () => {
    const thinking = task({
      planning: { stage: 'discussing', discussion: { turns: 1, pending: 'x' } },
    });
    expect(attentionToast(thinking, task())).toEqual({
      title: 'The planner asked a question',
      description: 'Paging',
    });
    expect(attentionToast(task(), task({ updatedAt: 5 }))).toBeNull();
    expect(attentionToast(undefined, task())).toBeNull();
  });

  it('is not shown while the dialog that answers it is open for that task', () => {
    const thinking = task({
      planning: { stage: 'discussing', discussion: { turns: 1, pending: 'x' } },
    });
    const asked = task();
    expect(attentionToast(thinking, asked, { taskId: asked.id, view: 'discussion' })).toBeNull();
    // Another task's dialog, or another dialog of this task, does not hide it.
    expect(attentionToast(thinking, asked, { taskId: 'other', view: 'discussion' })).not.toBeNull();
    expect(attentionToast(thinking, asked, { taskId: asked.id, view: 'details' })).not.toBeNull();
    // The discussion dialog offers the written plan itself.
    const writing = task({ planning: { stage: 'decided' } });
    const ready = task({ planning: { stage: 'plan_ready', plan: 'p' } });
    expect(attentionToast(writing, ready, { taskId: ready.id, view: 'discussion' })).toBeNull();
    expect(attentionToast(writing, ready, { taskId: ready.id, view: 'details' })).not.toBeNull();
  });
});
