// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, render, waitFor } from '@testing-library/react';

const renderMermaid = vi.fn();
vi.mock('@/lib/mermaid', async (original) => ({
  ...(await original<typeof import('@/lib/mermaid')>()),
  renderMermaid: (code: string, vars: Record<string, string>) => renderMermaid(code, vars),
}));

import { act } from '@testing-library/react';
import { getTheme } from '@/lib/themes/theme-config';
import { useThemeStore } from '@/store/theme-store';
import { PlanMarkdown } from './plan-markdown';

afterEach(() => {
  cleanup();
  renderMermaid.mockReset();
});

const PLAN =
  '# Plan\n\n```mermaid\nflowchart LR\n  A --> B\n```\n\n```mermaid\nnot a diagram\n```\n';

describe('diagrams in a plan', () => {
  it('draws one that parses and reports one that does not, by its index', async () => {
    renderMermaid.mockImplementation(async (code: string) => {
      if (code.startsWith('not')) throw new Error('Parse error on line 1');
      return '<svg data-ok="1"></svg>';
    });
    const errors: [number, string][] = [];
    const { container } = render(
      <PlanMarkdown markdown={PLAN} onDiagramError={(i, e) => errors.push([i, e])} />
    );
    await waitFor(() =>
      expect(container.querySelector('[data-testid="mermaid-diagram"] svg')).not.toBeNull()
    );
    await waitFor(() => expect(errors).toEqual([[1, 'Parse error on line 1']]));
    const fallback = container.querySelector('[data-testid="mermaid-fallback"]');
    expect(fallback?.textContent).toContain('not a diagram');
    expect(fallback?.textContent).toContain('could not be drawn');
  });

  it('keeps a drawn diagram when the plan view renders again', async () => {
    renderMermaid.mockResolvedValue('<svg data-ok="1"></svg>');
    const one = '# Plan\n\n```mermaid\nflowchart LR\n  A --> B\n```\n';
    // A parent that passes new callbacks and arrays each render, as the plan view does.
    const view = (n: number) => (
      <div data-n={n}>
        <PlanMarkdown markdown={one} onDiagramError={() => undefined} fixing={[]} />
      </div>
    );
    const { container, rerender } = render(view(1));
    await waitFor(() =>
      expect(container.querySelector('[data-testid="mermaid-diagram"] svg')).not.toBeNull()
    );
    const drawn = container.querySelector('[data-testid="mermaid-diagram"]');
    for (let n = 2; n < 6; n++) rerender(view(n));
    expect(container.querySelector('[data-testid="mermaid-diagram"]')).toBe(drawn);
    expect(renderMermaid).toHaveBeenCalledTimes(1);
  });

  it('draws again in the new theme colours when the theme changes', async () => {
    renderMermaid.mockResolvedValue('<svg></svg>');
    act(() => useThemeStore.getState().setTheme('dark'));
    const one = '```mermaid\nflowchart LR\n  A --> B\n```\n';
    render(<PlanMarkdown markdown={one} />);
    await waitFor(() => expect(renderMermaid).toHaveBeenCalledTimes(1));
    act(() => useThemeStore.getState().setTheme('light'));
    await waitFor(() => expect(renderMermaid).toHaveBeenCalledTimes(2));
    const vars = renderMermaid.mock.calls[1][1] as Record<string, string>;
    expect(vars.primaryTextColor).toBe(getTheme('light').colors.textPrimary);
    expect(vars.primaryTextColor).not.toBe(getTheme('dark').colors.textPrimary);
  });

  it('says a fix is under way', async () => {
    renderMermaid.mockRejectedValue(new Error('bad'));
    const { container } = render(<PlanMarkdown markdown={PLAN} fixing={[0, 1]} />);
    await waitFor(() => expect(container.textContent).toContain('Fixing the diagram'));
  });
});
