import { describe, expect, it } from 'vitest';
import type { Run } from '@/lib/api/types/Run';
import type { Task } from '@/lib/api/types/Task';
import {
  discussionEnded,
  discussionState,
  draftKey,
  haltText,
  loadDraft,
  quickReply,
  replyOptions,
  revisitText,
  saveDraft,
  treeGroups,
} from './discussion';

function task(over: Partial<Task> = {}): Task {
  return {
    schema: 4,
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
    planning: { stage: 'discussing', discussion: { turns: 1 } },
    ...over,
  };
}

const running: Run = {
  id: 'r',
  kind: 'plan',
  state: 'running',
  attempt: 1,
  startedAt: 0,
  updatedAt: 0,
};

const question = {
  text: 'Cursor or offset?',
  options: ['offset', 'cursor'],
  recommendation: 'cursor',
};

describe('discussionState', () => {
  it('is the user turn with the question, thinking while a turn runs, over after', () => {
    const asked = task({
      planning: { stage: 'discussing', discussion: { turns: 1, question } },
    });
    expect(discussionState(asked)).toEqual({ kind: 'your_turn', question });
    expect(discussionState({ ...asked, run: running }).kind).toBe('thinking');
    expect(discussionState({ ...asked, run: { ...running, state: 'paused' } }).kind).toBe(
      'stopped'
    );
    expect(discussionState(task({ planning: { stage: 'not_started' } })).kind).toBe('stopped');
    // A reply waiting for its turn with nothing running: stopped (Start continues it).
    const pending = task({
      planning: { stage: 'discussing', discussion: { turns: 1, pending: 'cursor' } },
    });
    expect(discussionState(pending).kind).toBe('stopped');
    for (const state of ['failed', 'rate_limited', 'interrupted'] as const) {
      expect(discussionState({ ...asked, run: { ...running, state } }).kind).toBe('stopped');
    }
  });

  it('follows the plan after the last answer: writing it, ready, halted, or moved on', () => {
    const decided = task({ planning: { stage: 'decided', discussion: { turns: 3 } } });
    expect(discussionState({ ...decided, run: running }).kind).toBe('writing_plan');
    expect(discussionState({ ...decided, run: { ...running, state: 'rate_limited' } }).kind).toBe(
      'plan_stopped'
    );
    expect(discussionState(decided).kind).toBe('plan_stopped');
    expect(discussionState(task({ planning: { stage: 'plan_ready' } })).kind).toBe('plan_ready');
    // Approval switched off: the plan goes on without review.
    expect(
      discussionState(task({ requirePlanApproval: false, planning: { stage: 'plan_ready' } })).kind
    ).toBe('moved_on');
    expect(discussionState(task({ phase: 'in_progress' })).kind).toBe('moved_on');
    expect(discussionState(task({ planning: { stage: 'approved' } })).kind).toBe('moved_on');
    // The plan step sent missed decisions back: the user's turn again.
    const missed = task({
      planning: { stage: 'discussing', discussion: { turns: 4, question } },
    });
    expect(discussionState(missed).kind).toBe('your_turn');
  });

  it('takes replies only while the discussion runs, and says why a run is halted', () => {
    expect(discussionEnded({ kind: 'your_turn', question: null })).toBe(false);
    expect(discussionEnded({ kind: 'stopped' })).toBe(false);
    expect(discussionEnded({ kind: 'writing_plan' })).toBe(true);
    expect(discussionEnded({ kind: 'plan_ready' })).toBe(true);
    expect(haltText({ kind: 'paused' })).toBe('paused');
    expect(haltText({ kind: 'failed', error: 'boom' })).toBe('failed: boom');
    expect(
      haltText({ kind: 'rate_limited', resumesAt: Date.now(), estimated: false, error: '' })
    ).toMatch(/^rate-limited, resumes at /);
  });
});

describe('replies', () => {
  it('puts the recommendation first and pre-fills the reply box', () => {
    expect(replyOptions(question)).toEqual(['cursor', 'offset']);
    expect(replyOptions({ text: 'Why?', recommendation: 'because' })).toEqual(['because']);
    expect(replyOptions(null)).toEqual([]);
    expect(quickReply('cursor', question)).toMatch(/recommendation: cursor/);
    expect(quickReply('offset', question)).toBe("I'll go with offset.");
    expect(revisitText({ id: 'D-3', question: 'q', status: 'resolved', decision: '50' })).toBe(
      'Revisiting D-3 (decided: 50): '
    );
  });
});

describe('the tree', () => {
  it('groups open and reopened first (in their order), then decided, then dropped', () => {
    const t = task({
      planning: {
        stage: 'discussing',
        discussion: {
          turns: 3,
          nodes: [
            { id: 'D-1', question: 'a', status: 'resolved', decision: 'x' },
            { id: 'D-2', question: 'b', status: 'open' },
            { id: 'D-3', question: 'c', status: 'pruned', prunedWhy: 'moot' },
            { id: 'D-4', question: 'd', status: 'reopened' },
          ],
        },
      },
    });
    expect(treeGroups(t).map((g) => [g.title, g.nodes.map((n) => n.id)])).toEqual([
      ['Open', ['D-2', 'D-4']],
      ['Decided', ['D-1']],
      ['Dropped', ['D-3']],
    ]);
  });
});

describe('drafts', () => {
  it('are kept per project and task, and cleared when empty', () => {
    const store = new Map<string, string>();
    const storage = {
      getItem: (k: string) => store.get(k) ?? null,
      setItem: (k: string, v: string) => void store.set(k, v),
      removeItem: (k: string) => void store.delete(k),
    } as unknown as Storage;
    const key = draftKey('/p', 'task-1');
    expect(key).toBe('code-automata-discussion-draft:/p:task-1');
    saveDraft(storage, key, 'half a thought');
    expect(loadDraft(storage, key)).toBe('half a thought');
    saveDraft(storage, key, '');
    expect(store.size).toBe(0);
    expect(loadDraft(null, key)).toBe('');
  });
});
