/**
 * Theme Switcher Component
 *
 * Allows users to switch between available themes. `compact` is the closed sidebar's: only the
 * palette, its list opening to the right of the rail.
 */

import * as SelectPrimitive from '@radix-ui/react-select';
import { useThemeStore } from '@/store/theme-store';
import { getAllThemes, ThemeName } from '@/lib/themes/theme-config';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { Palette } from 'lucide-react';

export function ThemeSwitcher({ compact = false }: { compact?: boolean }) {
  const { currentTheme, theme, setTheme } = useThemeStore();
  const themes = getAllThemes();

  const items = themes.map((theme) => (
    <SelectItem key={theme.name} value={theme.name}>
      <div className="flex flex-col">
        <span className="font-medium">{theme.displayName}</span>
        <span className="text-xs opacity-70">{theme.description}</span>
      </div>
    </SelectItem>
  ));

  if (compact) {
    return (
      <Select value={currentTheme} onValueChange={(value) => setTheme(value as ThemeName)}>
        <SelectPrimitive.Trigger
          data-testid="theme-switcher-compact"
          aria-label={`Theme: ${theme.displayName}`}
          title={`Theme: ${theme.displayName}`}
          className="flex h-9 w-9 items-center justify-center rounded-lg transition-colors hover:bg-[color:var(--color-background)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          style={{ color: 'var(--color-text-secondary)' }}
        >
          <Palette className="w-4 h-4" />
        </SelectPrimitive.Trigger>
        <SelectContent side="right" align="end" sideOffset={12}>
          {items}
        </SelectContent>
      </Select>
    );
  }

  return (
    <div className="flex items-center gap-3">
      <Palette className="w-4 h-4" style={{ color: 'var(--color-text-muted)' }} />
      <Select value={currentTheme} onValueChange={(value) => setTheme(value as ThemeName)}>
        <SelectTrigger className="w-[180px]">
          <SelectValue>{theme.displayName}</SelectValue>
        </SelectTrigger>
        <SelectContent>{items}</SelectContent>
      </Select>
    </div>
  );
}
