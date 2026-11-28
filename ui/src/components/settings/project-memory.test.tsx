// @vitest-environment jsdom
import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { toast } from 'sonner';
import { ApiError } from '@/lib/api';
import type { MemoryView } from '@/lib/api/types/MemoryView';
import { ProjectMemory } from './project-memory';

const mocks = vi.hoisted(() => ({
  get: vi.fn(),
  save: vi.fn(),
}));

vi.mock('@/lib/api', async (importActual) => {
  const actual = await importActual<typeof import('@/lib/api')>();
  return {
    ...actual,
    api: { ...actual.api, memory: { get: mocks.get, save: mocks.save } },
  };
});

vi.mock('sonner', () => ({ toast: { success: vi.fn(), error: vi.fn() } }));

const file = (text: string): MemoryView => ({ text, bytes: text.length, truncated: false });
const conflict = () => new ApiError(409, 'invalid', 'The memory file changed meanwhile.');

const START = '- 2026-11-01 · task-a: First\n';
const AGENT = '- 2026-11-28 · task-b: Agent line\n';
const SECOND = '- 2026-11-28 · task-c: Second line\n';
const MINE = '- mine: keep me';

function textarea(): HTMLTextAreaElement {
  return screen.getByTestId('settings-memory-text') as HTMLTextAreaElement;
}

function button(id: string): HTMLButtonElement {
  return screen.getByTestId(id) as HTMLButtonElement;
}

/** Renders the editor on START, replaces its text with MINE and has the save refused. */
async function refusedSave(fileNow: string) {
  const user = userEvent.setup();
  mocks.get.mockResolvedValueOnce(file(START));
  render(<ProjectMemory />);
  await screen.findByTestId('settings-memory-text');
  await user.clear(textarea());
  await user.type(textarea(), MINE);
  mocks.save.mockRejectedValueOnce(conflict());
  mocks.get.mockResolvedValueOnce(file(fileNow));
  await user.click(button('settings-memory-save'));
  return user;
}

beforeEach(() => {
  mocks.get.mockReset();
  mocks.save.mockReset();
  vi.mocked(toast.success).mockClear();
  vi.mocked(toast.error).mockClear();
});

describe('ProjectMemory', () => {
  it('keeps the typed text when the save is refused and lists the added line', async () => {
    await refusedSave(START + AGENT);

    await screen.findByTestId('settings-memory-conflict');
    expect(textarea().value).toBe(MINE);
    expect(screen.getByTestId('settings-memory-added').textContent).toContain('Agent line');
    expect(screen.getByTestId('settings-memory-added').textContent).not.toContain('First');
    expect(button('settings-memory-save').disabled).toBe(true);
    expect(mocks.save).toHaveBeenCalledWith(MINE, START);
    expect(toast.error).not.toHaveBeenCalled();
  });

  it('saves the typed text over the newest file and clears the notice', async () => {
    const user = await refusedSave(START + AGENT);
    await screen.findByTestId('settings-memory-conflict');

    mocks.save.mockResolvedValueOnce(file(MINE));
    await user.click(button('settings-memory-overwrite'));

    expect(mocks.save).toHaveBeenLastCalledWith(MINE, START + AGENT);
    await waitFor(() => expect(screen.queryByTestId('settings-memory-conflict')).toBeNull());
    expect(textarea().value).toBe(MINE);
    expect(toast.success).toHaveBeenCalledWith('Project memory saved');
  });

  it('shows the notice again with every added line when the overwrite is refused too', async () => {
    const user = await refusedSave(START + AGENT);
    await screen.findByTestId('settings-memory-conflict');

    mocks.save.mockRejectedValueOnce(conflict());
    mocks.get.mockResolvedValueOnce(file(START + AGENT + SECOND));
    await user.click(button('settings-memory-overwrite'));

    await waitFor(() =>
      expect(screen.getByTestId('settings-memory-added').textContent).toContain('Second line')
    );
    expect(screen.getByTestId('settings-memory-added').textContent).toContain('Agent line');
    expect(textarea().value).toBe(MINE);

    // The next overwrite goes over the newest file.
    mocks.save.mockResolvedValueOnce(file(MINE));
    await user.click(button('settings-memory-overwrite'));
    expect(mocks.save).toHaveBeenLastCalledWith(MINE, START + AGENT + SECOND);
    await waitFor(() => expect(screen.queryByTestId('settings-memory-conflict')).toBeNull());
  });

  it('reloads the file on request and clears the notice', async () => {
    const user = await refusedSave(START + AGENT);
    await screen.findByTestId('settings-memory-conflict');

    await user.click(button('settings-memory-reload'));

    expect(textarea().value).toBe(START + AGENT);
    expect(screen.queryByTestId('settings-memory-conflict')).toBeNull();
    // Nothing to save now: the text is the file's.
    expect(button('settings-memory-save').disabled).toBe(true);
  });

  it('counts a refused save as saved when the file already holds the typed text', async () => {
    await refusedSave(MINE);

    await waitFor(() => expect(mocks.get).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(button('settings-memory-save').disabled).toBe(true));
    expect(screen.queryByTestId('settings-memory-conflict')).toBeNull();
    expect(textarea().value).toBe(MINE);
    expect(toast.error).not.toHaveBeenCalled();
    expect(toast.success).toHaveBeenCalledWith('Project memory saved');
  });

  it('says the save was refused when the file cannot be read again', async () => {
    const user = userEvent.setup();
    mocks.get.mockResolvedValueOnce(file(START));
    render(<ProjectMemory />);
    await screen.findByTestId('settings-memory-text');
    await user.clear(textarea());
    await user.type(textarea(), MINE);
    mocks.save.mockRejectedValueOnce(conflict());
    mocks.get.mockRejectedValueOnce(new Error('connection refused'));
    await user.click(button('settings-memory-save'));

    await waitFor(() => expect(toast.error).toHaveBeenCalledTimes(1));
    const message = vi.mocked(toast.error).mock.calls[0][0] as string;
    expect(message).toContain('The memory file changed meanwhile.');
    expect(message).toContain('connection refused');
    expect(textarea().value).toBe(MINE);
  });
});
