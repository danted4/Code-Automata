import * as React from 'react';
import { cn } from '@/lib/utils';

interface SwitchProps extends Omit<React.ButtonHTMLAttributes<HTMLButtonElement>, 'onChange'> {
  checked?: boolean;
  onCheckedChange?: (checked: boolean) => void;
}

// The track is w-11 (44px) with a 2px border, so 40px inside; the thumb is h-5 w-5 (20px).
// Off it sits 2px from the left edge; on, 2px from the right: 40 - 20 - 2.
export const THUMB_OFF = 2;
export const THUMB_ON = 18;

const Switch = React.forwardRef<HTMLButtonElement, SwitchProps>(
  ({ className, checked, onCheckedChange, disabled, ...props }, ref) => (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      disabled={disabled}
      ref={ref}
      className={cn(
        'peer inline-flex h-6 w-11 shrink-0 cursor-pointer items-center rounded-full border-2 border-transparent transition-colors focus-visible:outline-none focus-visible:ring-2 disabled:cursor-not-allowed disabled:opacity-50',
        className
      )}
      style={{
        backgroundColor: checked ? 'var(--color-primary)' : 'var(--color-border)',
      }}
      onClick={() => onCheckedChange?.(!checked)}
      {...props}
    >
      <span
        className="pointer-events-none block h-5 w-5 rounded-full shadow-lg ring-0 transition-transform"
        style={{
          transform: `translateX(${checked ? THUMB_ON : THUMB_OFF}px)`,
          backgroundColor: checked ? 'var(--color-primary-text)' : 'var(--color-surface)',
        }}
      />
    </button>
  )
);
Switch.displayName = 'Switch';

export { Switch };
