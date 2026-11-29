/**
 * One Mermaid diagram, drawn when shown (Mermaid loads on first use) in the theme's colours, and
 * drawn again when the theme changes. A wide diagram scrolls sideways; a click shows it larger
 * (drawn again there, so the page never holds two copies with the same ids). One that does not
 * parse falls back to its code with a note, and is reported (`onError`) so the plan view can ask
 * for a fix; while that runs it says so.
 */

import { useEffect, useRef, useState } from 'react';
import { Loader2 } from 'lucide-react';
import { Dialog, DialogContent, DialogTitle } from '@/components/ui/dialog';
import { errorText, renderMermaid, themeVariables } from '@/lib/mermaid';
import { useThemeStore } from '@/store/theme-store';

const muted = { color: 'var(--color-text-muted)' };

export function MermaidDiagram({
  code,
  onError,
  fixing = false,
}: {
  code: string;
  onError?: (error: string) => void;
  fixing?: boolean;
}) {
  const colors = useThemeStore((s) => s.theme.colors);
  const [svg, setSvg] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [zoomed, setZoomed] = useState<string | null>(null);
  // The latest callback, without drawing again when only it changes.
  const report = useRef(onError);
  report.current = onError;

  useEffect(() => {
    let live = true;
    renderMermaid(code, themeVariables(colors))
      .then((out) => {
        if (!live) return;
        setSvg(out);
        setError(null);
      })
      .catch((e: unknown) => {
        if (!live) return;
        const text = errorText(e);
        setSvg(null);
        setError(text);
        report.current?.(text);
      });
    return () => {
      live = false;
    };
  }, [code, colors]);

  const enlarge = () => {
    renderMermaid(code, themeVariables(colors))
      .then(setZoomed)
      .catch(() => undefined);
  };

  if (error || !svg) {
    return (
      <div className="mb-3" data-testid="mermaid-fallback">
        <pre
          className="overflow-x-auto rounded-md p-3 font-mono text-xs"
          style={{ background: 'var(--color-background)', color: 'var(--color-text-secondary)' }}
        >
          <code>{code}</code>
        </pre>
        {error && (
          <p className="mt-1 flex items-center gap-1 text-xs" style={muted}>
            {fixing ? (
              <>
                <Loader2 className="h-3 w-3 animate-spin" /> Fixing the diagram…
              </>
            ) : (
              'This diagram could not be drawn.'
            )}
          </p>
        )}
      </div>
    );
  }
  return (
    <>
      <button
        type="button"
        className="mb-3 block w-full overflow-x-auto rounded-md border p-3 text-left"
        style={{ borderColor: 'var(--color-border)', background: 'var(--color-background)' }}
        title="Show larger"
        onClick={enlarge}
        data-testid="mermaid-diagram"
        // Mermaid's own output, drawn in strict mode and cleaned by its sanitizer.
        dangerouslySetInnerHTML={{ __html: svg }}
      />
      <Dialog open={zoomed !== null} onOpenChange={(open) => !open && setZoomed(null)}>
        <DialogContent className="sm:max-w-[95vw] max-h-[90vh] overflow-auto">
          <DialogTitle className="sr-only">Diagram</DialogTitle>
          <div className="min-w-fit" dangerouslySetInnerHTML={{ __html: zoomed ?? '' }} />
        </DialogContent>
      </Dialog>
    </>
  );
}
