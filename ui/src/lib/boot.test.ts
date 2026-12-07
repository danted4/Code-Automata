import { readFileSync } from 'node:fs';
import { afterEach, describe, expect, it } from 'vitest';
import { SIDEBAR_CLOSED_WIDTH, SIDEBAR_OPEN_WIDTH } from '@/store/sidebar-store';
import { PHASES, PHASE_LABELS } from '@/lib/task-view';
import { bootReady, resetBoot } from './boot';

function fakeBoot() {
  const classes = new Set<string>();
  let removed = false;
  const el = {
    classList: { add: (c: string) => classes.add(c) },
    remove: () => {
      removed = true;
    },
  };
  return {
    doc: { getElementById: (id: string) => (id === 'boot' ? el : null) } as unknown as Pick<
      Document,
      'getElementById'
    >,
    classes,
    removed: () => removed,
  };
}

afterEach(() => resetBoot());

describe('bootReady', () => {
  it('fades the skeleton out, removes it after the fade, and does it once', () => {
    const boot = fakeBoot();
    const timers: (() => void)[] = [];
    bootReady(boot.doc, (fn) => timers.push(fn));
    expect(boot.classes.has('boot-out')).toBe(true);
    expect(boot.removed()).toBe(false);
    timers.forEach((fn) => fn());
    expect(boot.removed()).toBe(true);
    bootReady(boot.doc, (fn) => timers.push(fn));
    expect(timers).toHaveLength(1);
  });

  it('does nothing without a skeleton (a test page, or already gone)', () => {
    expect(() => bootReady(null)).not.toThrow();
    resetBoot();
    expect(() =>
      bootReady({ getElementById: () => null } as unknown as Pick<Document, 'getElementById'>)
    ).not.toThrow();
  });
});

describe('the start-up skeleton in index.html', () => {
  const html = readFileSync(new URL('../../index.html', import.meta.url), 'utf8');
  const boot = readFileSync(new URL('../../public/boot.js', import.meta.url), 'utf8');

  it('has the board columns, in order', () => {
    const heads = [...html.matchAll(/<div class="boot-head">([^<]+)<i><\/i><\/div>/g)].map(
      (m) => m[1]
    );
    expect(heads).toEqual(PHASES.map((p) => PHASE_LABELS[p]));
  });

  it("lays out like the board: its column width, gaps and the sidebar's widths", () => {
    // kanban/column.tsx w-80, board.tsx gap-4 p-4 under the page's pt-8.
    expect(html).toMatch(/\.boot-col \{[^}]*width: 320px;/);
    expect(html).toMatch(/\.boot-board \{[^}]*gap: 16px;[^}]*padding: 48px 16px 16px;/);
    expect(html).toMatch(new RegExp(`width: var\\(--boot-sidebar, ${SIDEBAR_OPEN_WIDTH}px\\)`));
    // The widths boot.js uses come from the sidebar store at build time (vite.config.ts).
    expect(boot).toContain('data.sidebar.closed');
    expect(SIDEBAR_CLOSED_WIDTH).toBeLessThan(SIDEBAR_OPEN_WIDTH);
  });

  it('loads its data and script before the body, and is no dialog', () => {
    expect(html.indexOf('<!-- boot-data -->')).toBeLessThan(
      html.indexOf('<script src="/boot.js">')
    );
    expect(html.indexOf('<script src="/boot.js">')).toBeLessThan(html.indexOf('<body'));
    expect(html).not.toMatch(/id="boot"[^>]*role=/);
    expect(html).toMatch(/id="boot"[^>]*aria-hidden="true"/);
  });
});
