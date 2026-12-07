// @vitest-environment jsdom
import { render, screen } from '@testing-library/react';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { describe, expect, it } from 'vitest';
import { ProgressRow } from './task-card';

function parts() {
  const row = screen.getByTestId('progress-development');
  const track = row.lastElementChild as HTMLElement;
  const [fill, slice] = Array.from(track.children) as HTMLElement[];
  const count = row.firstElementChild?.lastElementChild?.firstElementChild as HTMLElement;
  return { row, fill, slice, count };
}

describe('ProgressRow', () => {
  it('draws the finished part solid and the running subtask as a pulsing slice after it', () => {
    render(<ProgressRow label="Development" done={1} total={4} running="working" />);
    const { row, fill, slice, count } = parts();
    expect(row.dataset.running).toBe('working');
    expect(fill.style.width).toBe('25%');
    expect(slice.style.left).toBe('25%');
    expect(slice.style.width).toBe('25%');
    expect(slice.className).toContain('progress-slice-pulse');
    expect(count.className).toContain('progress-count-pulse');
    expect(count.textContent).toBe('1');
  });

  it('keeps a stopped run faded and still', () => {
    render(<ProgressRow label="Development" done={2} total={3} running="stopped" />);
    const { slice, count } = parts();
    expect(slice.className).not.toContain('progress-slice-pulse');
    expect(slice.style.opacity).toBe('0.4');
    expect(count.className).toBe('');
  });

  it('has no slice when nothing runs, and nothing at all without subtasks', () => {
    render(<ProgressRow label="Development" done={2} total={3} running={null} />);
    expect(parts().slice).toBeUndefined();
    const { container } = render(<ProgressRow label="QA" done={0} total={0} running={null} />);
    expect(container.innerHTML).toBe('');
  });

  it('stays faded under reduced motion, where the pulse stops (globals.css)', () => {
    // Vitest runs from the ui folder.
    const css = readFileSync(path.join(process.cwd(), 'src', 'globals.css'), 'utf8');
    const rule = css.match(/\.progress-slice-pulse \{([^}]*)\}/)?.[1] ?? '';
    expect(rule).toMatch(/opacity: 0\.\d+;/);
    expect(css).toMatch(
      /@media \(prefers-reduced-motion: reduce\) \{\s*\.progress-slice-pulse,\s*\.progress-count-pulse \{\s*animation: none;/
    );
  });
});
