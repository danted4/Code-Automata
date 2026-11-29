// @vitest-environment jsdom
import { render } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { Switch, THUMB_OFF, THUMB_ON } from './switch';

const TRACK_INSIDE = 44 - 2 * 2; // w-11 less the 2px border on each side
const THUMB = 20; // h-5 w-5

function thumb(checked: boolean): HTMLElement {
  const { container } = render(<Switch checked={checked} aria-label="t" />);
  return container.querySelector('button > span') as HTMLElement;
}

describe('Switch', () => {
  it('keeps the thumb inside the track with the same gap on and off', () => {
    const gapRight = TRACK_INSIDE - THUMB - THUMB_ON;
    expect(gapRight).toBe(THUMB_OFF);
    expect(thumb(false).style.transform).toBe(`translateX(${THUMB_OFF}px)`);
    expect(thumb(true).style.transform).toBe(`translateX(${THUMB_ON}px)`);
  });

  it('draws the track and thumb at the sizes the offsets assume', () => {
    const t = thumb(true);
    expect(t.className).toContain('h-5 w-5');
    expect(t.parentElement?.className).toContain('w-11');
    expect(t.parentElement?.className).toContain('border-2');
  });
});
