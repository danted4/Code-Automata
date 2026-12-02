import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';
import { getAllThemes, getTheme } from '../theme-config';
import { SHADCN, colorScheme, hexToHsl, themeVars } from '../css-vars';

/** The `:root` block's variables in globals.css, by name. */
function rootDefaults(): Record<string, string> {
  const css = readFileSync(resolve(__dirname, '../../../globals.css'), 'utf8');
  const root = css.slice(css.indexOf(':root {'), css.indexOf('}', css.indexOf(':root {')));
  const vars: Record<string, string> = {};
  for (const m of root.matchAll(/(--[\w-]+|color-scheme):\s*([^;]+);/g)) vars[m[1]] = m[2].trim();
  return vars;
}

describe('hexToHsl', () => {
  it('gives the shadcn form of a color', () => {
    expect(hexToHsl('#0f172a')).toBe('222.2 47.4% 11.2%');
    expect(hexToHsl('#ffffff')).toBe('0 0% 100%');
    expect(hexToHsl('#000000')).toBe('0 0% 0%');
    expect(hexToHsl('#ef4444')).toBe('0 84.2% 60.2%');
    expect(hexToHsl('#00ff00')).toBe('120 100% 50%');
  });
});

describe('colorScheme', () => {
  it('is light only for the light theme', () => {
    const light = getAllThemes()
      .filter((t) => colorScheme(t.colors) === 'light')
      .map((t) => t.name);
    expect(light).toEqual(['light']);
  });
});

describe('themeVars', () => {
  it('fills the shadcn variables from the theme, not their light defaults', () => {
    const dark = getTheme('dark').colors;
    const vars = themeVars(dark);
    expect(vars['--background']).toBe(hexToHsl(dark.background));
    expect(vars['--primary']).toBe(hexToHsl(dark.primary));
    expect(vars['--accent']).toBe(hexToHsl(dark.surfaceHover));
    expect(vars['--border']).toBe(hexToHsl(dark.border));
  });

  it('sets one --color- variable per theme color', () => {
    const colors = getTheme('ocean').colors;
    const vars = themeVars(colors);
    expect(vars['--color-surface-hover']).toBe(colors.surfaceHover);
    expect(vars['--color-status-in-progress']).toBe(colors.statusInProgress);
    expect(Object.keys(vars).filter((k) => k.startsWith('--color-'))).toHaveLength(
      Object.keys(colors).length
    );
  });

  it('reads only hex colors, which hexToHsl and colorScheme need, from every theme', () => {
    const read = ['textPrimary', 'background', ...new Set(Object.values(SHADCN))] as const;
    for (const t of getAllThemes()) {
      for (const key of read) expect(t.colors[key], `${t.name}.${key}`).toMatch(/^#[0-9a-f]{6}$/i);
    }
  });

  it("every theme gives every variable, so switching never leaves one of the last theme's", () => {
    const names = (t: ReturnType<typeof getTheme>) => Object.keys(themeVars(t.colors)).sort();
    const first = names(getTheme('dark'));
    for (const t of getAllThemes()) expect(names(t)).toEqual(first);
  });
});

describe('globals.css', () => {
  it("first paints the dark theme: its :root defaults are the dark theme's variables", () => {
    const defaults = rootDefaults();
    const dark = getTheme('dark').colors;
    expect(defaults).toEqual({ 'color-scheme': colorScheme(dark), ...themeVars(dark) });
  });
});
