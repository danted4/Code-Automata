// @vitest-environment jsdom
import { act, fireEvent, render } from '@testing-library/react';
import { MemoryRouter } from 'react-router';
import { beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('@/components/tasks/new-task-modal', () => ({ NewTaskModal: () => null }));
vi.mock('@/components/project/open-project-modal', () => ({ OpenProjectModal: () => null }));

import { Sidebar } from './sidebar';
import { SIDEBAR_CLOSED_WIDTH, SIDEBAR_OPEN_WIDTH, useSidebarStore } from '@/store/sidebar-store';

function renderSidebar() {
  const { container } = render(
    <MemoryRouter>
      <Sidebar />
    </MemoryRouter>
  );
  const get = (id: string) =>
    container.querySelector(`[data-testid="${id}"]`) as HTMLElement | null;
  return { container, get };
}

describe('Sidebar', () => {
  beforeEach(() => {
    localStorage.clear();
    useSidebarStore.setState({ collapsed: false, toggled: false });
  });

  it('opens with the brand, the sections and labelled links', () => {
    const { container, get } = renderSidebar();
    expect(get('sidebar')!.style.width).toBe(`${SIDEBAR_OPEN_WIDTH}px`);
    expect(get('brand-lockup')).not.toBeNull();
    expect(get('project-section')).not.toBeNull();
    expect(get('nav-kanban-board')!.textContent).toBe('Kanban Board');
    expect(get('new-task-button')!.textContent).toContain('New Task');
    expect(container.textContent).toContain('Theme');
  });

  it('closes to a rail of icons, each named, and opens again', () => {
    const { get } = renderSidebar();
    const toggle = get('sidebar-toggle')!;
    expect(toggle.getAttribute('aria-expanded')).toBe('true');
    expect(toggle.getAttribute('aria-label')).toBe('Close the sidebar');

    act(() => fireEvent.click(toggle));
    expect(get('sidebar')!.style.width).toBe(`${SIDEBAR_CLOSED_WIDTH}px`);
    expect(get('brand-lockup')).toBeNull();
    expect(get('project-section')).toBeNull();
    for (const [id, name] of [
      ['nav-kanban-board', 'Kanban Board'],
      ['nav-settings', 'Settings'],
      ['nav-git-worktrees', 'Git Worktrees'],
      ['new-task-button', 'New Task'],
      ['sidebar-open-project', 'Open Project'],
    ]) {
      expect(get(id)!.textContent).toBe('');
      expect(get(id)!.getAttribute('aria-label')).toBe(name);
    }
    expect(get('theme-switcher-compact')).not.toBeNull();
    expect(get('sidebar-toggle')!.getAttribute('aria-expanded')).toBe('false');

    act(() => fireEvent.click(get('sidebar-toggle')!));
    expect(get('brand-lockup')).not.toBeNull();
    expect(useSidebarStore.getState().collapsed).toBe(false);
  });

  it('colors an inactive link by class, so hovering it can change its color', () => {
    const { get } = renderSidebar();
    const settings = get('nav-settings')!;
    expect(settings.style.color).toBe('');
    expect(settings.className).toContain('hover:text-[color:var(--color-text-primary)]');
    const board = get('nav-kanban-board')!; // the current page
    expect(board.style.color).toBe('var(--color-text-primary)');
  });

  it('keeps the chevron inside its own edge, never over the page', () => {
    const { get } = renderSidebar();
    const toggle = get('sidebar-toggle')!;
    expect(toggle.className).toContain('right-0');
    expect(toggle.style.left).toBe('');
  });

  it('fades the new content in only after the user opened or closed it', () => {
    const { get } = renderSidebar();
    expect(get('sidebar')!.innerHTML).not.toContain('sidebar-appear-soon');
    act(() => fireEvent.click(get('sidebar-toggle')!));
    expect(get('sidebar')!.innerHTML).toContain('sidebar-appear-soon');
  });
});
