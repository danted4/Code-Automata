import { describe, expect, it } from 'vitest';
import { errorText, mermaidBlockLines, themeVariables } from './mermaid';

describe('mermaidBlockLines', () => {
  it('numbers Mermaid blocks as the engine does, skipping other code and nested fences', () => {
    const md = [
      '# Plan', // 1
      '```mermaid', // 2
      'flowchart LR', // 3
      '```', // 4
      '```rust', // 5
      'fn main() {}', // 6
      '```', // 7
      '````md', // 8
      '```mermaid', // 9: inside a longer fence, so code
      '```', // 10
      '````', // 11
      '~~~~ Mermaid', // 12
      'sequenceDiagram', // 13
      '~~~~', // 14
    ].join('\n');
    expect(mermaidBlockLines(md)).toEqual([2, 12]);
    expect(mermaidBlockLines('```mermaid\nnever closed')).toEqual([]);
  });
});

describe('themeVariables', () => {
  it('takes the theme colours and falls back when one is missing', () => {
    const vars = themeVariables((name) => (name === '--color-text-primary' ? ' #fff ' : ''));
    expect(vars.primaryTextColor).toBe('#fff');
    expect(vars.background).toBe('#111827');
  });
});

describe('errorText', () => {
  it('keeps the message, short', () => {
    expect(errorText(new Error('Parse error on line 2'))).toBe('Parse error on line 2');
    expect(errorText('x'.repeat(3000))).toHaveLength(2000);
    expect(errorText('')).toMatch(/could not be drawn/);
  });
});
