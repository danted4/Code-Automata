import { describe, expect, it } from 'vitest';
import { isCommand } from './task-actions';

describe('isCommand', () => {
  it('is true for the actions that send a command, false for those that open a view', () => {
    for (const action of ['pause', 'resume', 'retry', 'resume_now', 'start'] as const) {
      expect(isCommand(action)).toBe(true);
    }
    for (const action of ['discuss', 'review_plan', 'decide', 'human_review', null] as const) {
      expect(isCommand(action)).toBe(false);
    }
  });
});
