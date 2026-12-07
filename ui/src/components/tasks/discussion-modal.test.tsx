// @vitest-environment jsdom
import { act as run, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { DiscussionEntry } from '@/lib/api/types/DiscussionEntry';
import type { Task } from '@/lib/api/types/Task';
import { useTaskStore } from '@/store/task-store';
import { useTaskViewStore } from '@/store/task-view-store';
import { DiscussionModal } from './discussion-modal';

const mocks = vi.hoisted(() => ({
  discussion: vi.fn(),
  reply: vi.fn(),
  skipDiscussion: vi.fn(),
}));

vi.mock('@/lib/api', async (importActual) => {
  const actual = await importActual<typeof import('@/lib/api')>();
  return {
    ...actual,
    api: { ...actual.api, tasks: { ...actual.api.tasks, ...mocks } },
  };
});

vi.mock('sonner', () => ({ toast: { success: vi.fn(), error: vi.fn() } }));

const question = {
  text: 'Cursor or offset?',
  options: ['offset', 'cursor'],
  recommendation: 'cursor',
};

function task(over: Partial<Task> = {}): Task {
  return {
    schema: 4,
    id: 'task-1',
    title: 'Paginate the list',
    createdAt: 0,
    updatedAt: 1,
    phase: 'planning',
    agents: {
      planning: { provider: 'claude' },
      dev: { provider: 'claude' },
      qa: { provider: 'claude' },
    },
    requirePlanApproval: true,
    planning: {
      stage: 'discussing',
      discussion: {
        turns: 1,
        question,
        nodes: [
          { id: 'D-1', question: 'Cursor or offset?', status: 'open' },
          { id: 'D-2', question: 'Page size?', status: 'resolved', decision: '50' },
        ],
      },
    },
    ...over,
  } as Task;
}

const entries: DiscussionEntry[] = [
  {
    at: 1,
    by: 'agent',
    kind: 'question',
    text: 'I read the list endpoint. First: cursor or offset?',
  },
];

function open(t: Task = task()) {
  useTaskStore.setState({ tasks: [t] });
  const onOpenChange = vi.fn();
  render(<DiscussionModal taskId={t.id} open onOpenChange={onOpenChange} />);
  return onOpenChange;
}

beforeEach(() => {
  vi.clearAllMocks();
  localStorage.clear();
  mocks.discussion.mockResolvedValue(entries);
  useTaskViewStore.setState({ open: null });
});

describe('DiscussionModal', () => {
  it('is a dialog with the conversation above a fixed footer holding the question and reply box', async () => {
    open();
    const dialog = await screen.findByTestId('discussion-modal');
    expect(dialog.getAttribute('role')).toBe('dialog');
    await screen.findByTestId('discussion-entry-agent');

    const log = screen.getByTestId('discussion-log');
    const footer = screen.getByTestId('discussion-footer');
    // The reply box, Send and the question are in the footer, never in the scrolled log.
    for (const id of ['discussion-reply', 'discussion-send', 'discussion-question']) {
      expect(footer.contains(screen.getByTestId(id))).toBe(true);
      expect(log.contains(screen.getByTestId(id))).toBe(false);
    }
    // The log scrolls on its own; the footer does not grow with it.
    expect(log.className).toContain('overflow-y-auto');
    expect(footer.className).toContain('shrink-0');
    // Messages start at the bottom of the log: its one child takes the free space above.
    expect((log.firstElementChild as HTMLElement).className).toContain('mt-auto');
    expect(log.nextElementSibling).toBe(footer);
    // Send sits beside the reply box, centred on it.
    const row = screen.getByTestId('discussion-reply').parentElement as HTMLElement;
    expect(row.contains(screen.getByTestId('discussion-send'))).toBe(true);
    expect(row.className).toContain('items-center');
  });

  it('keeps the log scrolled to the newest message', async () => {
    const scrolled = vi.spyOn(HTMLElement.prototype, 'scrollHeight', 'get').mockReturnValue(900);
    open();
    await screen.findByTestId('discussion-entry-agent');
    expect(screen.getByTestId('discussion-log').scrollTop).toBe(900);
    scrolled.mockRestore();
  });

  it('fills the reply box from a quick reply and sends it', async () => {
    const user = userEvent.setup();
    mocks.reply.mockResolvedValue(task({ updatedAt: 2 }));
    open();
    await user.click(await screen.findByTestId('discussion-option-0'));
    const box = screen.getByTestId('discussion-reply') as HTMLTextAreaElement;
    expect(box.value).toBe("I'll go with your recommendation: cursor.");
    await user.click(screen.getByTestId('discussion-send'));
    expect(mocks.reply).toHaveBeenCalledWith('task-1', "I'll go with your recommendation: cursor.");
    await waitFor(() => expect(box.value).toBe(''));
  });

  it('lists the decisions with ids that do not wrap, and a decided one can be revisited', async () => {
    const user = userEvent.setup();
    open();
    const id = (await screen.findByTestId('discussion-node-D-1')).querySelector('span');
    expect(id?.className).toContain('whitespace-nowrap');
    await user.click(screen.getByRole('button', { name: 'Revisit' }));
    expect((screen.getByTestId('discussion-reply') as HTMLTextAreaElement).value).toBe(
      'Revisiting D-2 (decided: 50): '
    );
  });

  it('focuses the reply box on open, never Skip to plan', async () => {
    open();
    const box = await screen.findByTestId('discussion-reply');
    await waitFor(() => expect(document.activeElement).toBe(box));
    expect(document.activeElement).not.toBe(screen.getByTestId('discussion-skip'));
  });

  it('stays at the end when a message grows after it is drawn, unless the user scrolled up', async () => {
    let grew: () => void = () => undefined;
    class FakeObserver {
      constructor(callback: () => void) {
        grew = callback;
      }
      observe() {}
      disconnect() {}
    }
    vi.stubGlobal('ResizeObserver', FakeObserver);
    const height = vi.spyOn(HTMLElement.prototype, 'scrollHeight', 'get').mockReturnValue(500);
    open();
    await screen.findByTestId('discussion-entry-agent');
    const log = screen.getByTestId('discussion-log');
    expect(log.scrollTop).toBe(500);
    // A diagram draws: the content grows, and the log follows it.
    height.mockReturnValue(800);
    grew();
    expect(log.scrollTop).toBe(800);
    // The user scrolls up to read: growth no longer moves the log.
    log.scrollTop = 100;
    fireEvent.scroll(log);
    height.mockReturnValue(1200);
    grew();
    expect(log.scrollTop).toBe(100);
    height.mockRestore();
    vi.unstubAllGlobals();
  });

  it('ignores an older transcript answer that arrives after a newer one', async () => {
    const user = userEvent.setup();
    let first: (list: DiscussionEntry[]) => void = () => undefined;
    mocks.discussion.mockReturnValueOnce(new Promise((resolve) => (first = resolve)));
    const newer: DiscussionEntry[] = [...entries, { at: 2, by: 'user', text: 'Cursor, please.' }];
    mocks.discussion.mockResolvedValue(newer);
    mocks.reply.mockResolvedValue(task({ updatedAt: 1 }));
    open();
    await user.type(await screen.findByTestId('discussion-reply'), 'Cursor, please.');
    await user.click(screen.getByTestId('discussion-send'));
    await screen.findByTestId('discussion-entry-user');
    await run(async () => first(entries));
    expect(screen.getByTestId('discussion-entry-user').textContent).toContain('Cursor, please.');
  });

  it('keeps an answered question in the log, and shows the open one only in the footer', async () => {
    const asked: DiscussionEntry[] = [
      {
        at: 1,
        by: 'agent',
        kind: 'question',
        text: 'First, paging.',
        question: { text: 'Page size?', recommendation: '50' },
      },
      { at: 2, by: 'user', text: '50' },
      { at: 3, by: 'agent', kind: 'question', text: 'Next.', question },
    ];
    mocks.discussion.mockResolvedValue(asked);
    open();
    await screen.findAllByTestId('discussion-entry-agent');
    const shown = await screen.findAllByTestId('discussion-entry-question');
    expect(shown).toHaveLength(1);
    expect(shown[0].textContent).toContain('Page size?');
    expect(shown[0].textContent).toContain('Recommended: 50');
    expect(screen.getByTestId('discussion-question').textContent).toContain('Cursor or offset?');
  });

  it('hides the decision list on narrow windows', async () => {
    open();
    const tree = await screen.findByTestId('discussion-tree');
    expect(tree.className).toContain('hidden');
    expect(tree.className).toContain('sm:block');
  });

  it('closes after Skip to plan', async () => {
    const user = userEvent.setup();
    mocks.skipDiscussion.mockResolvedValue(task({ planning: { stage: 'decided' } }));
    const onOpenChange = open();
    await user.click(await screen.findByTestId('discussion-skip'));
    await waitFor(() => expect(onOpenChange).toHaveBeenCalledWith(false));
  });

  it('says the plan is being written, without a reply box, while the plan step runs', async () => {
    const running = {
      id: 'r',
      kind: 'plan' as const,
      state: 'running' as const,
      attempt: 1,
      startedAt: 0,
      updatedAt: 0,
    };
    open(task({ planning: { stage: 'decided', discussion: { turns: 3 } }, run: running }));
    await screen.findByTestId('discussion-writing-plan');
    expect(screen.queryByTestId('discussion-reply')).toBeNull();
    expect(screen.queryByTestId('discussion-stopped-action')).toBeNull();
  });

  it('shows a halted plan step with the card action as a button, at once when its run is kept', async () => {
    const paused = {
      id: 'r',
      kind: 'plan' as const,
      state: 'paused' as const,
      attempt: 1,
      startedAt: 0,
      updatedAt: 0,
    };
    open(task({ planning: { stage: 'decided', discussion: { turns: 3 } }, run: paused }));
    expect((await screen.findByTestId('discussion-stopped')).textContent).toBe(
      'Writing the plan is paused.'
    );
    expect(screen.getByTestId('discussion-stopped-action').textContent).toBe('Resume');
  });

  it('shows the gap between steps as still writing, not as stopped', async () => {
    open(task({ planning: { stage: 'decided', discussion: { turns: 3 } } }));
    await screen.findByTestId('discussion-writing-plan');
    expect(screen.queryByTestId('discussion-stopped-action')).toBeNull();
  });

  it('opens the plan review from the end of the discussion', async () => {
    const user = userEvent.setup();
    open(task({ planning: { stage: 'plan_ready', plan: '# Plan' } }));
    await screen.findByTestId('discussion-over');
    expect(screen.queryByTestId('discussion-reply')).toBeNull();
    await user.click(screen.getByRole('button', { name: 'Review the plan' }));
    await run(async () => undefined);
    expect(useTaskViewStore.getState().open).toEqual({ taskId: 'task-1', view: 'plan' });
  });
});
