// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from 'vitest';
import {
  SIDEBAR_CLOSED_WIDTH,
  SIDEBAR_OPEN_WIDTH,
  sidebarWidth,
  useSidebarStore,
} from './sidebar-store';

describe('sidebar store', () => {
  beforeEach(() => {
    localStorage.clear();
    useSidebarStore.setState({ collapsed: false, toggled: false });
  });

  it('is as wide as the open sidebar or the closed rail', () => {
    expect(sidebarWidth(false)).toBe(SIDEBAR_OPEN_WIDTH);
    expect(sidebarWidth(true)).toBe(SIDEBAR_CLOSED_WIDTH);
    expect(SIDEBAR_CLOSED_WIDTH).toBeLessThan(SIDEBAR_OPEN_WIDTH);
  });

  it('closes and opens, and remembers that the user did', () => {
    useSidebarStore.getState().toggle();
    expect(useSidebarStore.getState()).toMatchObject({ collapsed: true, toggled: true });
    useSidebarStore.getState().toggle();
    expect(useSidebarStore.getState().collapsed).toBe(false);
  });

  it('keeps only whether it is closed across restarts', () => {
    useSidebarStore.getState().toggle();
    const saved = JSON.parse(localStorage.getItem('code-automata-sidebar') ?? '{}');
    expect(saved.state).toEqual({ collapsed: true });
  });

  it('reads anything but a saved true as open', async () => {
    for (const value of [undefined, 'yes', 1, null]) {
      localStorage.setItem(
        'code-automata-sidebar',
        JSON.stringify({ state: { collapsed: value }, version: 0 })
      );
      await useSidebarStore.persist.rehydrate();
      expect(useSidebarStore.getState().collapsed).toBe(false);
    }
    localStorage.setItem(
      'code-automata-sidebar',
      JSON.stringify({ state: { collapsed: true }, version: 0 })
    );
    await useSidebarStore.persist.rehydrate();
    expect(useSidebarStore.getState()).toMatchObject({ collapsed: true, toggled: false });
  });
});
