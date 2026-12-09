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
  const read = (rel: string) => readFileSync(new URL(rel, import.meta.url), 'utf8');
  const html = read('../../index.html');
  const css = read('../../public/boot.css');
  const boot = read('../../public/boot.js');

  it('has the board columns, in order', () => {
    const heads = [...html.matchAll(/<div class="boot-head">([^<]+)<i><\/i><\/div>/g)].map(
      (m) => m[1]
    );
    expect(heads).toEqual(PHASES.map((p) => PHASE_LABELS[p]));
  });

  it("lays out like the board: its column width, gaps and the sidebar's widths", () => {
    // The skeleton's sizes, and the board's own classes they copy, so a change on either side
    // fails here.
    expect(css).toMatch(/\.boot-col \{[^}]*width: 320px;/);
    // Full height: the board's flex row stretches its columns, so neither side may opt out,
    // in the columns or in the rows that hold them.
    expect(css).not.toMatch(/\.boot-col \{[^}]*align-self/);
    expect(css).not.toMatch(/\.boot-board \{[^}]*align-items/);
    const column = read('../components/kanban/column.tsx').match(
      /data-testid=\{`kanban-column-\$\{phase\}`\}\s+className="([^"]*)"/
    );
    expect(column?.[1]).toContain('w-80');
    expect(column?.[1]).not.toMatch(/self-(start|center|end|baseline)|h-fit|h-min|h-auto|max-h-/);
    const row = read('../components/kanban/board.tsx').match(
      /data-testid="board-columns"\s+className="([^"]*)"/
    );
    expect(row?.[1]).toContain('flex');
    expect(row?.[1]).not.toMatch(/items-(start|center|end|baseline)/);
    expect(read('../components/kanban/column.tsx')).toContain('w-80 rounded-lg border border-t-4');
    expect(css).toMatch(/\.boot-board \{[^}]*gap: 16px;[^}]*padding: 48px 16px 16px;/);
    expect(read('../components/kanban/board.tsx')).toContain('flex gap-4 p-4 overflow-x-auto');
    expect(read('../routes/board.tsx')).toContain('pt-8');
    expect(css).toMatch(new RegExp(`width: var\\(--boot-sidebar, ${SIDEBAR_OPEN_WIDTH}px\\)`));
    expect(SIDEBAR_CLOSED_WIDTH).toBeLessThan(SIDEBAR_OPEN_WIDTH);
  });

  it('has no inline style at all: a <style> would make Tauri add a CSP nonce, which blocks them', () => {
    expect(html).not.toMatch(/<style[\s>]/);
    expect(html).not.toMatch(/\sstyle="/);
    expect(html).toContain('<link rel="stylesheet" href="/boot.css" />');
  });

  it('loads its data, styles and script before the body, and is no dialog', () => {
    expect(html.indexOf('<!-- boot-data -->')).toBeLessThan(
      html.indexOf('<script src="/boot.js">')
    );
    expect(html.indexOf('<script src="/boot.js">')).toBeLessThan(html.indexOf('<body'));
    expect(html).not.toMatch(/id="boot"[^>]*role=/);
    expect(html).toMatch(/id="boot"[^>]*aria-hidden="true"/);
  });

  /** Run boot.js against a fake page: what it sets on the root, and its fallback timer. */
  function runBoot(stored: Record<string, string>, pathname = '/') {
    const props = new Map<string, string>();
    const attrs = new Set<string>();
    const timers: number[] = [];
    const root = {
      style: { setProperty: (k: string, v: string) => props.set(k, v), colorScheme: '' },
      setAttribute: (k: string) => attrs.add(k),
    };
    const data = {
      themes: {
        dark: { vars: { '--color-background': '#0f172a' }, scheme: 'dark' },
        light: { vars: { '--color-background': '#ffffff' }, scheme: 'light' },
      },
      sidebar: { open: SIDEBAR_OPEN_WIDTH, closed: SIDEBAR_CLOSED_WIDTH },
    };
    const document = {
      documentElement: root,
      getElementById: (id: string) =>
        id === 'boot-data' ? { textContent: JSON.stringify(data) } : null,
    };
    const localStorage = { getItem: (k: string) => stored[k] ?? null };
    const setTimeout = (_fn: () => void, ms: number) => timers.push(ms);
    new Function('document', 'localStorage', 'location', 'setTimeout', boot)(
      document,
      localStorage,
      { pathname },
      setTimeout
    );
    return { props, attrs, timers, scheme: root.style.colorScheme };
  }

  it('boot.js themes the skeleton from the saved theme and sidebar, before any bundle', () => {
    const light = runBoot({
      'code-automata-theme': JSON.stringify({ state: { currentTheme: 'light' } }),
      'code-automata-sidebar': JSON.stringify({ state: { collapsed: true } }),
    });
    expect(light.props.get('--color-background')).toBe('#ffffff');
    expect(light.scheme).toBe('light');
    expect(light.props.get('--boot-sidebar')).toBe(`${SIDEBAR_CLOSED_WIDTH}px`);
    expect(light.attrs.has('data-boot-rail')).toBe(true);
    expect(light.timers).toEqual([10000]);
    // Nothing saved, an unknown theme, or another page.
    const plain = runBoot(
      { 'code-automata-theme': '{"state":{"currentTheme":"__proto__"}}' },
      '/settings'
    );
    expect(plain.props.get('--color-background')).toBe('#0f172a');
    expect(plain.props.get('--boot-sidebar')).toBe(`${SIDEBAR_OPEN_WIDTH}px`);
    expect(plain.attrs.has('data-boot-plain')).toBe(true);
    expect(runBoot({ 'code-automata-theme': 'not json' }).props.get('--color-background')).toBe(
      '#0f172a'
    );
  });
});
