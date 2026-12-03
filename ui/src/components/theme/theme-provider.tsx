/**
 * Theme Provider
 *
 * Applies the theme's CSS variables and color scheme to the document, and in the desktop app the
 * same light or dark to the window's title bar.
 */

import { useEffect } from 'react';
import { useThemeStore } from '@/store/theme-store';
import { getTheme } from '@/lib/themes/theme-config';
import { colorScheme, themeVars } from '@/lib/themes/css-vars';
import { native } from '@/lib/native';

export function ThemeProvider({ children }: { children: React.ReactNode }) {
  const { theme } = useThemeStore();
  const colors = theme?.colors ?? getTheme('dark').colors;

  useEffect(() => {
    const root = document.documentElement;
    for (const [name, value] of Object.entries(themeVars(colors))) {
      root.style.setProperty(name, value);
    }
    const scheme = colorScheme(colors);
    root.style.colorScheme = scheme;
    native?.setWindowTheme(scheme).catch(() => {});
  }, [colors]);

  return <>{children}</>;
}
