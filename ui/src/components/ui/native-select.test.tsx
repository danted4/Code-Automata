// @vitest-environment jsdom
import { render } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { NativeSelect } from './native-select';

describe('NativeSelect', () => {
  it("draws in the theme's colors, never a transparent background the system fills white", () => {
    const { container } = render(
      <NativeSelect className="w-full" aria-label="k">
        <option>a</option>
      </NativeSelect>
    );
    const select = container.querySelector('select') as HTMLSelectElement;
    expect(select.style.background).toBe('var(--color-surface)');
    expect(select.style.color).toBe('var(--color-text-primary)');
    expect(select.className).not.toContain('bg-transparent');
    expect(select.className).toContain('w-full');
  });
});
