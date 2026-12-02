import * as React from 'react';

import { cn } from '@/lib/utils';

/**
 * The system's own select, in the theme's colors. The option list is drawn by the system: it
 * takes the options' colors (`option` in globals.css) and the document's color scheme, never a
 * transparent background's, which on Windows left white text on a white list.
 */
const NativeSelect = React.forwardRef<HTMLSelectElement, React.ComponentProps<'select'>>(
  ({ className, style, ...props }, ref) => (
    <select
      ref={ref}
      className={cn(
        'h-9 rounded-md border px-2 text-sm disabled:cursor-not-allowed disabled:opacity-60',
        className
      )}
      style={{
        background: 'var(--color-surface)',
        borderColor: 'var(--color-border)',
        color: 'var(--color-text-primary)',
        ...style,
      }}
      {...props}
    />
  )
);
NativeSelect.displayName = 'NativeSelect';

export { NativeSelect };
