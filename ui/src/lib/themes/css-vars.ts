/**
 * The CSS variables a theme sets on the document, and whether it is light or dark.
 *
 * Two sets of variables: the app's own (`--color-*`, one per theme color) and the shadcn ones the
 * Tailwind classes read (`bg-primary`, `hover:bg-accent`, `ring-offset-background`, `border`), as
 * `h s% l%` so Tailwind's opacity modifiers work. Both come from the theme, so a class never keeps
 * shadcn's light defaults under a dark theme.
 *
 * `colorScheme` tells the webview how to draw what the page does not: a native select's option
 * list, checkboxes, scrollbars and their corner, a textarea's resize grip, autofill. Without it
 * Windows draws them light under a dark theme.
 */

import type { Theme } from './theme-config';
import { hexToRgb, luminance } from './wcag-contrast';

export type ColorScheme = 'light' | 'dark';

type Colors = Theme['colors'];

/** `#0f172a` as `222.2 47.4% 11.2%`, the form the shadcn variables take. */
export function hexToHsl(hex: string): string {
  const { r, g, b } = hexToRgb(hex);
  const [rs, gs, bs] = [r / 255, g / 255, b / 255];
  const max = Math.max(rs, gs, bs);
  const min = Math.min(rs, gs, bs);
  const l = (max + min) / 2;
  const d = max - min;
  let h = 0;
  let s = 0;
  if (d !== 0) {
    s = d / (1 - Math.abs(2 * l - 1));
    if (max === rs) h = ((gs - bs) / d) % 6;
    else if (max === gs) h = (bs - rs) / d + 2;
    else h = (rs - gs) / d + 4;
    h *= 60;
    if (h < 0) h += 360;
  }
  const one = (n: number) => Math.round(n * 10) / 10;
  return `${one(h)} ${one(s * 100)}% ${one(l * 100)}%`;
}

/** Dark when the theme's text is lighter than its background. */
export function colorScheme(colors: Colors): ColorScheme {
  return luminance(colors.textPrimary) > luminance(colors.background) ? 'dark' : 'light';
}

/** The shadcn variable each theme color fills. */
export const SHADCN: Record<string, keyof Colors> = {
  '--background': 'background',
  '--foreground': 'foreground',
  '--card': 'surface',
  '--card-foreground': 'textPrimary',
  '--primary': 'primary',
  '--primary-foreground': 'primaryText',
  '--secondary': 'secondary',
  '--secondary-foreground': 'secondaryText',
  '--muted': 'surfaceHover',
  '--muted-foreground': 'textMuted',
  '--accent': 'surfaceHover',
  '--accent-foreground': 'textPrimary',
  '--destructive': 'destructive',
  '--destructive-foreground': 'destructiveText',
  '--border': 'border',
  '--input': 'border',
  '--ring': 'primary',
};

const kebab = (key: string) => key.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`);

/** Every variable the theme sets on `:root`, by name. */
export function themeVars(colors: Colors): Record<string, string> {
  const vars: Record<string, string> = {};
  for (const [name, key] of Object.entries(SHADCN)) vars[name] = hexToHsl(colors[key]);
  for (const [key, value] of Object.entries(colors)) vars[`--color-${kebab(key)}`] = value;
  return vars;
}
