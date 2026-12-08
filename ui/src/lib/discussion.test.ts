import { describe, expect, it } from 'vitest';
import type { Run } from '@/lib/api/types/Run';
import type { Task } from '@/lib/api/types/Task';
import {
  discussionEnded,
  discussionState,
  draftKey,
  haltText,
  inStepGap,
  loadDraft,
  movedOnText,
  whileSettling,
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
    // The plan step sent missed decisions back: a turn is due (thinking while it runs), then it
    // is the user's turn again.
    const missed = task({
      planning: {
        stage: 'discussing',
        discussion: { turns: 4, pending: 'missed', pendingFromEngine: true },
      },
    });
    expect(discussionState({ ...missed, run: running }).kind).toBe('thinking');
    const asked = task({ planning: { stage: 'discussing', discussion: { turns: 5, question } } });
    expect(discussionState(asked)).toEqual({ kind: 'your_turn', question });
    // A replan holds the plan for review even with approval off; a revision under way is the plan
    // being written again, as the card says.
    expect(
      discussionState(
        task({ requirePlanApproval: false, planning: { stage: 'plan_ready', hold: true } })
      ).kind
    ).toBe('plan_ready');
    const revising = task({ planning: { stage: 'plan_ready', revision: 'more detail' } });
    expect(discussionState({ ...revising, run: running }).kind).toBe('writing_plan');
    expect(discussionState({ ...revising, run: { ...running, state: 'failed' } }).kind).toBe(
      'plan_stopped'
    );
  });

  it('takes replies only while the discussion runs, and says why a run is halted', () => {
    expect(discussionEnded({ kind: 'thinking' })).toBe(false);
    expect(discussionEnded({ kind: 'your_turn', question: null })).toBe(false);
    expect(discussionEnded({ kind: 'stopped' })).toBe(false);
    for (const kind of [
      'writing_plan',
      'plan_ready',
      'plan_stopped',
      'moved_on',
      'over',
    ] as const) {
      expect(discussionEnded({ kind })).toBe(true);
    }
    const subject = 'Writing the plan';
    expect(haltText(subject, { kind: 'paused' })).toBe('Writing the plan is paused.');
    expect(haltText(subject, { kind: 'failed', error: 'boom' })).toBe(
      'Writing the plan failed: boom.'
    );
    expect(haltText(subject, { kind: 'failed', error: 'The step failed.' })).toBe(
      'Writing the plan failed: The step failed.'
    );
    expect(haltText(subject, { kind: 'interrupted' })).toMatch(/was interrupted/);
    expect(haltText(subject, { kind: 'ready' })).toBe('Writing the plan is not running.');
    // Another day keeps its weekday's capital; only the sentence's word goes lower case.
    const later = new Date(Date.now() + 3 * 24 * 3600_000).getTime();
    const limited = haltText(subject, {
      kind: 'rate_limited',
      resumesAt: later,
      estimated: false,
      error: '',
    });
    expect(limited).toMatch(/^Writing the plan is rate-limited, resumes at [A-Z]/);
    expect(
      haltText(subject, { kind: 'logged_out', provider: 'claude', error: '', continues: false })
    ).toBe('Writing the plan stopped: Claude Code is logged out.');
  });

  it('shows a run-less halt as still working at first: it is usually the gap between steps', () => {
    const decided = task({ planning: { stage: 'decided', discussion: { turns: 3 } } });
    expect(inStepGap(decided, discussionState(decided))).toBe(true);
    expect(whileSettling(discussionState(decided))).toEqual({ kind: 'writing_plan' });
    expect(whileSettling({ kind: 'stopped' })).toEqual({ kind: 'thinking' });
    // A real halt keeps its run: shown at once.
    const paused = { ...decided, run: { ...running, state: 'paused' as const } };
    expect(inStepGap(paused, discussionState(paused))).toBe(false);
    expect(whileSettling({ kind: 'plan_ready' })).toEqual({ kind: 'plan_ready' });
  });

  it('says how the task went on without the dialog', () => {
    expect(
      movedOnText(task({ requirePlanApproval: false, planning: { stage: 'plan_ready' } }))
    ).toMatch(/without a review/);
    expect(movedOnText(task({ planning: { stage: 'approved' } }))).toMatch(/is approved/);
    expect(movedOnText(task({ phase: 'in_progress' }))).toMatch(/has moved on/);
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
