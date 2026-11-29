// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, render, waitFor } from '@testing-library/react';

const renderMermaid = vi.fn();
vi.mock('@/lib/mermaid', async (original) => ({
  ...(await original<typeof import('@/lib/mermaid')>()),
  renderMermaid: (code: string) => renderMermaid(code),
}));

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

  it('says a fix is under way', async () => {
    renderMermaid.mockRejectedValue(new Error('bad'));
    const { container } = render(<PlanMarkdown markdown={PLAN} fixing={[0, 1]} />);
    await waitFor(() => expect(container.textContent).toContain('Fixing the diagram'));
  });
});
