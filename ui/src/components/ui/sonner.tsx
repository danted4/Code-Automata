import { useThemeStore } from '@/store/theme-store';
import { colorScheme } from '@/lib/themes/css-vars';
import { Toaster as Sonner } from 'sonner';
import { TOAST_MS } from '@/lib/toast-policy';

type ToasterProps = React.ComponentProps<typeof Sonner>;

const Toaster = ({ ...props }: ToasterProps) => {
  const theme = useThemeStore((s) => colorScheme(s.theme.colors));

  return (
    <Sonner
      theme={theme}
      className="toaster group"
      // Every toast can be closed; one that is not fatal goes on its own (lib/toast-policy.ts).
      closeButton
      toastOptions={{
        duration: TOAST_MS.default,
        classNames: {
          toast:
            'group toast group-[.toaster]:bg-background group-[.toaster]:text-foreground group-[.toaster]:border-border group-[.toaster]:shadow-lg',
          description: 'group-[.toast]:text-muted-foreground',
          actionButton: 'group-[.toast]:bg-primary group-[.toast]:text-primary-foreground',
          cancelButton: 'group-[.toast]:bg-muted group-[.toast]:text-muted-foreground',
          // The theme's, not sonner's own black circle.
          closeButton:
            '!bg-[color:var(--color-surface)] !text-[color:var(--color-text-secondary)] !border-[color:var(--color-border)] hover:!text-[color:var(--color-text-primary)]',
        },
        style: {
          background: 'var(--color-surface)',
          color: 'var(--color-text-primary)',
          border: '1px solid var(--color-border)',
        },
      }}
      {...props}
    />
  );
};

export { Toaster };
