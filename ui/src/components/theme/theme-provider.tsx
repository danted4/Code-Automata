/**
 * Theme Provider
 *
 * Applies the theme's CSS variables and color scheme to the document, and in the desktop app the
 * same light or dark to the window's title bar.
 */

import { useLayoutEffect } from 'react';
import { useThemeStore } from '@/store/theme-store';
import { getTheme } from '@/lib/themes/theme-config';
import { colorScheme, themeVars } from '@/lib/themes/css-vars';
import { native } from '@/lib/native';

export function ThemeProvider({ children }: { children: React.ReactNode }) {
  const { theme } = useThemeStore();
  const colors = theme?.colors ?? getTheme('dark').colors;

  // Before the browser paints, so a theme change (and the first render after the start-up
  // skeleton, which already set the same variables) never shows the old colors.
  useLayoutEffect(() => {
    const root = document.documentElement;
    for (const [name, value] of Object.entries(themeVars(colors))) {
      root.style.setProperty(name, value);
    }
    const scheme = colorScheme(colors);
    root.style.colorScheme = scheme;
    native?.setWindowTheme(scheme, colors.background).catch(() => {});
  }, [colors]);

  return <>{children}</>;
}
