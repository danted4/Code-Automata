import { describe, expect, it } from 'vitest';
import type { Run } from '@/lib/api/types/Run';
import type { Task } from '@/lib/api/types/Task';
import {
  discussionPath,
  discussionState,
  draftKey,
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
    expect(discussionState(task({ planning: { stage: 'plan_ready' } })).kind).toBe('over');
    expect(discussionState(task({ planning: { stage: 'not_started' } })).kind).toBe('stopped');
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
    expect(discussionPath('task 1')).toBe('/tasks/task%201/discussion');
  });
});
