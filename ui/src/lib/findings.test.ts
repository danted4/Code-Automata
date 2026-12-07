import { describe, expect, it } from 'vitest';
import type { Finding } from '@/lib/api/types/Finding';
import type { Subtask } from '@/lib/api/types/Subtask';
import type { Task } from '@/lib/api/types/Task';
import {
  byLabel,
  costText,
  denialGroups,
  denialHeading,
  decisionView,
  findingPlace,
  reviewRound,
  reworkLimit,
  roundRequest,
  statusLabel,
  verdictText,
} from './findings';

function task(over: Partial<Task> = {}): Task {
  return {
    schema: 4,
    id: 'task-1',
    title: 'T',
    createdAt: 0,
    updatedAt: 0,
    phase: 'ai_review',
    agents: {
      planning: { provider: 'claude' },
      dev: { provider: 'claude' },
      qa: { provider: 'claude' },
    },
    requirePlanApproval: false,
    planning: { stage: 'approved' },
    ...over,
  };
}

function finding(over: Partial<Finding>): Finding {
  return {
    id: 'F-1',
    kind: 'fix',
    title: 'Broken',
    scenario: 'It breaks',
    raisedBy: 'qa-1',
    round: 1,
    status: 'open',
    ...over,
  };
}

function sub(over: Partial<Subtask>): Subtask {
  return { id: 'dev-1', kind: 'dev', title: 'Step', detail: '', status: 'done', ...over };
}

describe('findings', () => {
  it('names who said it and where', () => {
    expect(byLabel('you')).toBe('You');
    expect(byLabel('qa-review')).toBe('Engine review');
    expect(byLabel('qa-1')).toBe('qa-1');
    expect(findingPlace(finding({ file: 'a.rs', line: 3 }))).toBe('a.rs:3');
    expect(findingPlace(finding({ file: 'a.rs' }))).toBe('a.rs');
    expect(findingPlace(finding({}))).toBeNull();
  });

  it('uses the default limit when the project chose none', () => {
    expect(reworkLimit(null)).toBe(5);
    expect(reworkLimit(undefined)).toBe(5);
    expect(reworkLimit(0)).toBe(0);
    expect(reworkLimit(3)).toBe(3);
  });

  it('counts review rounds as the engine does', () => {
    expect(reviewRound(task())).toBe(1);
    expect(
      reviewRound(task({ subtasks: [sub({}), sub({ id: 'rework-2', reworkRound: 1 })] }))
    ).toBe(2);
  });

  it('says what a run cost, and when the CLI did not say', () => {
    expect(costText(undefined)).toBeNull();
    expect(costText({ costUsd: 0, runs: 0, runsWithoutCost: 0 })).toBeNull();
    expect(costText({ costUsd: 4.2, runs: 3, runsWithoutCost: 0 })).toBe('$4.20');
    expect(costText({ costUsd: 1, runs: 3, runsWithoutCost: 1 })).toBe(
      '$1.00 + 1 runs with no cost reported'
    );
    expect(costText({ costUsd: 0, runs: 2, runsWithoutCost: 2 })).toBe('2 runs (no cost reported)');
  });

  it('describes a QA verdict from the findings it raised', () => {
    const t = task({
      subtasks: [
        sub({ id: 'qa-1', kind: 'qa', verdict: { summary: 's' } }),
        sub({ id: 'qa-2', kind: 'qa', verdict: { summary: 's' } }),
        sub({ id: 'qa-3', kind: 'qa', verdict: { summary: 's' } }),
      ],
      review: {
        reworkCount: 0,
        findings: [
          finding({ id: 'F-1' }),
          finding({ id: 'F-2', kind: 'note' }),
          finding({ id: 'F-3', kind: 'note', raisedBy: 'qa-3' }),
          // Raised in an earlier round: not this run's.
          finding({ id: 'F-4', raisedBy: 'qa-3', round: 0 }),
          // Closed by the judge as a repeat of an earlier one: not counted as raised.
          finding({ id: 'F-5', raisedBy: 'qa-2', status: 'duplicate', duplicateOf: 'F-4' }),
        ],
      },
    });
    expect(verdictText(t, 'qa-1')).toBe('1 to fix, 1 noted');
    expect(verdictText(t, 'qa-2')).toBe('Nothing new');
    expect(verdictText(t, 'qa-3')).toBe('1 noted');
    expect(verdictText(t, 'dev-1')).toBeNull();
  });
});

describe('decisionView', () => {
  const waiting = task({
    subtasks: [
      sub({
        id: 'qa-review',
        kind: 'qa',
        verdict: { summary: 's', recommendation: 'Replan: the same two keep coming back' },
      }),
    ],
    review: {
      reworkCount: 5,
      decision: { reason: 'stuck' },
      checks: { '.': { passed: true, summary: 'ok', at: 0, commit: 'c' } },
      findings: [
        finding({ id: 'F-1' }),
        finding({ id: 'F-2' }),
        finding({ id: 'F-3', kind: 'person' }),
        finding({ id: 'F-4', status: 'closed' }),
      ],
    },
    usage: {
      planning: { costUsd: 1, runs: 1, runsWithoutCost: 0 },
      dev: { costUsd: 3, runs: 4, runsWithoutCost: 0 },
      qa: { costUsd: 2, runs: 6, runsWithoutCost: 0 },
    },
  });

  it('is null unless the task waits for a decision', () => {
    expect(decisionView(task(), ['.'])).toBeNull();
  });

  it('shows why, the open findings to fix, the advice and the cost', () => {
    const v = decisionView(waiting, ['.'])!;
    expect(v.reason).toMatch(/fixed none/);
    expect(v.open.map((f) => f.id)).toEqual(['F-1', 'F-2']);
    expect(v.recommendation).toMatch(/Replan/);
    expect(v.checksFailed).toBe(false);
    expect(v.rerunChecks).toBe(false);
    expect(v.cost).toEqual({ dev: '$3.00', qa: '$2.00' });
  });

  it('sends back what is not ticked to accept', () => {
    const v = decisionView(waiting, ['.'])!;
    expect(roundRequest(v, {})).toEqual({ accept: [], sendsBack: 2 });
    expect(roundRequest(v, { 'F-2': '  known  ', 'F-9': 'x' })).toEqual({
      accept: [{ id: 'F-2', note: 'known' }],
      sendsBack: 1,
    });
    expect(roundRequest(v, { 'F-1': '', 'F-2': '' }).sendsBack).toBe(0);
    // Failing checks always go back too.
    const failingIn = (counted: string[]) =>
      decisionView(
        {
          ...waiting,
          review: {
            ...waiting.review!,
            checks: {
              api: { passed: false, summary: 'x', at: 0, commit: 'c' },
              web: { passed: true, summary: 'ok', at: 0, commit: 'c' },
            },
          },
        },
        counted
      )!;
    expect(roundRequest(failingIn(['api', 'web']), { 'F-1': '', 'F-2': '' }).sendsBack).toBe(1);
    // A repository whose checks no longer count (its old failure stays in the file).
    expect(roundRequest(failingIn(['web']), { 'F-1': '', 'F-2': '' }).sendsBack).toBe(0);
  });

  it('runs the checks again, with no rework, when one timed out or could not run', () => {
    const stopped = (reason: 'checks_timed_out' | 'checks_cannot_run' | 'checks_stuck') =>
      decisionView(
        {
          ...waiting,
          review: {
            ...waiting.review!,
            decision: { reason },
            checks: {
              '.': {
                passed: false,
                summary: '✗ test',
                at: 0,
                commit: 'c',
                timedOut: reason === 'checks_timed_out',
                cannotRun: reason === 'checks_cannot_run',
              },
            },
          },
        },
        ['.']
      )!;
    expect(stopped('checks_cannot_run').reason).toMatch(/could not run on this computer/);
    expect(stopped('checks_cannot_run').rerunChecks).toBe(true);
    // After the one rerun, "one more round" goes to development, and the button says so.
    const reran = stopped('checks_cannot_run');
    const again = decisionView(
      {
        ...waiting,
        review: {
          ...waiting.review!,
          decision: { reason: 'limit' },
          checksRerun: true,
          checks: {
            '.': { passed: false, summary: '✗ test', at: 0, commit: 'c', cannotRun: true },
          },
        },
      },
      ['.']
    )!;
    expect(reran.rerunChecks).toBe(true);
    expect(again.rerunChecks).toBe(false);
    expect(stopped('checks_timed_out').rerunChecks).toBe(true);
    // The same failure twice is a decision, but "one more round" is a real round.
    expect(stopped('checks_stuck').reason).toMatch(/failed the same way/);
    expect(stopped('checks_stuck').rerunChecks).toBe(false);
  });
});

describe('statusLabel', () => {
  it('names a duplicate with what it repeats, and says when that one is settled', () => {
    const open = finding({ id: 'F-1' });
    const closed = finding({ id: 'F-2', status: 'closed' });
    expect(statusLabel(open)).toBe('Open');
    const repeat = finding({ id: 'F-3', status: 'duplicate', duplicateOf: 'F-2' });
    expect(statusLabel(repeat, closed)).toBe('Duplicate of F-2 (fixed)');
    expect(statusLabel({ ...repeat, duplicateOf: 'F-1' }, open)).toBe('Duplicate of F-1');
    expect(statusLabel(repeat)).toBe('Duplicate of F-2');
  });
});

describe('denialGroups', () => {
  it('groups refused calls by round and reviewer, newest round first', () => {
    const t = task({
      review: {
        reworkCount: 1,
        findings: [],
        denials: [
          { round: 1, subtask: 'qa-1', tool: 'Bash', input: 'node a.js' },
          { round: 2, subtask: 'qa-review', tool: 'Bash', input: 'node b.js', times: 3 },
          { round: 2, subtask: 'qa-review', tool: 'WebFetch', input: '' },
        ],
      },
    });
    const groups = denialGroups(t);
    expect(groups.map((g) => [g.round, g.subtask])).toEqual([
      [2, 'qa-review'],
      [1, 'qa-1'],
    ]);
    expect(groups[0].calls).toEqual(['Bash `node b.js` (3 times)', 'WebFetch']);
    expect(denialHeading(groups[0])).toBe('Engine review was refused 4 tool calls in round 2');
    expect(denialHeading(groups[1])).toBe('qa-1 was refused 1 tool call in round 1');
    expect(denialGroups(task())).toEqual([]);
    // Human Review shows the last round's only.
    expect(denialGroups(t, 2).map((g) => g.subtask)).toEqual(['qa-review']);
    expect(denialGroups(t, 3)).toEqual([]);
  });
});
