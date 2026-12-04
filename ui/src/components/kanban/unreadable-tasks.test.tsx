// @vitest-environment jsdom
import { act, fireEvent, render } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const remove = vi.fn(async (_id: string) => undefined);
vi.mock('@/lib/api', () => ({
  api: { tasks: { remove: (id: string) => remove(id) } },
  errorMessage: (e: unknown) => String(e),
}));
vi.mock('@/store/task-store', () => ({
  useTaskStore: { getState: () => ({ load: vi.fn(async () => undefined) }) },
}));

import { UnreadableTasks, unreadableTitle } from './unreadable-tasks';

const skipped = [
  { taskId: 'task-a', path: '/p/.code-automata/tasks/task-a', error: 'bad json' },
  { taskId: 'task-b', path: '/p/.code-automata/tasks/task-b', error: 'schema 9' },
];

describe('UnreadableTasks', () => {
  beforeEach(() => remove.mockClear());

  it('counts the files in its title', () => {
    expect(unreadableTitle(1)).toBe('1 task file could not be read');
    expect(unreadableTitle(2)).toBe('2 task files could not be read');
  });

  it('lists each file with why it could not be read', () => {
    const { container } = render(<UnreadableTasks skipped={skipped} />);
    expect(container.textContent).toContain('task-a: bad json');
    expect(container.textContent).toContain('task-b: schema 9');
  });

  it('deletes a task only on the second click', async () => {
    const { container } = render(<UnreadableTasks skipped={skipped} />);
    const button = () =>
      container.querySelector('[data-testid="unreadable-delete-task-b"]') as HTMLButtonElement;
    fireEvent.click(button());
    expect(remove).not.toHaveBeenCalled();
    expect(button().textContent).toBe('Delete task, worktree and branch?');
    await act(async () => {
      fireEvent.click(button());
    });
    expect(remove).toHaveBeenCalledWith('task-b');
  });
});
