/**
 * Whether the sidebar is open (labels, the brand, the theme picker) or closed to a rail of icons,
 * kept across restarts. Pages that reach under or beside the sidebar read its width from here.
 */

import { create } from 'zustand';
import { persist } from 'zustand/middleware';

/** The open sidebar's width in pixels (Tailwind `w-64`). */
export const SIDEBAR_OPEN_WIDTH = 256;
/** The closed rail's width in pixels: room for a 36px icon button with 10px either side. */
export const SIDEBAR_CLOSED_WIDTH = 56;

export function sidebarWidth(collapsed: boolean): number {
  return collapsed ? SIDEBAR_CLOSED_WIDTH : SIDEBAR_OPEN_WIDTH;
}

interface SidebarStore {
  collapsed: boolean;
  /** Whether the user opened or closed it in this window: only then does its content fade in. */
  toggled: boolean;
  setCollapsed: (collapsed: boolean) => void;
  toggle: () => void;
}

export const useSidebarStore = create<SidebarStore>()(
  persist(
    (set) => ({
      collapsed: false,
      toggled: false,
      setCollapsed: (collapsed) => set({ collapsed }),
      toggle: () => set((s) => ({ collapsed: !s.collapsed, toggled: true })),
    }),
    {
      name: 'code-automata-sidebar',
      partialize: (s) => ({ collapsed: s.collapsed }),
      merge: (persisted, current) => ({
        ...current,
        collapsed: (persisted as { collapsed?: unknown } | undefined)?.collapsed === true,
      }),
    }
  )
);

/** The current sidebar width in pixels. */
export function useSidebarWidth(): number {
  return sidebarWidth(useSidebarStore((s) => s.collapsed));
}
