// @vitest-environment jsdom
import { act, render, screen } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { UpdateMessage } from '@/lib/native';
import { useUpdateStore } from '@/store/update-store';
import { UpdateProgress } from './update-progress';

const listener = vi.hoisted(() => ({ current: null as ((m: UpdateMessage) => void) | null }));

vi.mock('@/lib/native', () => ({
  native: {
    watchUpdates: (onMessage: (m: UpdateMessage) => void) => {
      listener.current = onMessage;
      return Promise.resolve();
    },
  },
}));

function send(message: UpdateMessage) {
  act(() => listener.current!(message));
}

const downloading = (seq: number): UpdateMessage => ({
  seq,
  event: { phase: 'downloading', version: '3.2.1', downloaded: 0, total: null, attempt: 1 },
});

function otherBodyChildren(): Element[] {
  const panel = screen.queryByTestId('update-progress');
  return Array.from(document.body.children).filter((el) => el !== panel);
}

beforeEach(() => {
  useUpdateStore.setState({ event: null, seq: 0 });
  listener.current = null;
});

describe('UpdateProgress', () => {
  it('makes every other body child inert while it shows', () => {
    const dialog = document.createElement('div');
    dialog.setAttribute('role', 'dialog');
    document.body.appendChild(dialog);
    render(<UpdateProgress />);
    send(downloading(1));
    expect(screen.getByTestId('update-progress').textContent).toContain('Downloading');
    const others = otherBodyChildren();
    expect(others).toContain(dialog);
    expect(others.every((el) => el.hasAttribute('inert'))).toBe(true);
    expect(screen.getByTestId('update-progress').hasAttribute('inert')).toBe(false);
    dialog.remove();
  });

  it('never steps back to an older event', () => {
    render(<UpdateProgress />);
    send({ seq: 5, event: { phase: 'installing', version: '3.2.1' } });
    send(downloading(4));
    expect(screen.getByTestId('update-progress').textContent).toContain('Installing');
  });

  it('goes away on failure and lifts inert', () => {
    render(<UpdateProgress />);
    send(downloading(1));
    expect(otherBodyChildren().every((el) => el.hasAttribute('inert'))).toBe(true);
    send({ seq: 2, event: { phase: 'failed', version: '3.2.1' } });
    expect(screen.queryByTestId('update-progress')).toBeNull();
    expect(Array.from(document.body.children).some((el) => el.hasAttribute('inert'))).toBe(false);
  });
});
