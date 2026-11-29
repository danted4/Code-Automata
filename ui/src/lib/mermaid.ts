/**
 * Mermaid diagrams in markdown: where the blocks are (found as the engine finds them, so a block's
 * place is the same on both sides) and drawing one. Mermaid itself is loaded only when a diagram
 * is drawn (its own chunk, bundled with the app, never fetched from elsewhere), in strict mode: no
 * click handlers, no HTML labels, the output cleaned by its sanitizer.
 */

/** The fence a line opens or closes, or null (at most three spaces of indent). */
function fence(line: string): { char: string; length: number; info: string } | null {
  const m = /^( {0,3})(`{3,}|~{3,})(.*)$/.exec(line);
  if (!m) return null;
  return { char: m[2][0], length: m[2].length, info: m[3].trim() };
}

/**
 * The 1-based line of each Mermaid block's opening fence, in order; a block's place in this list
 * is its index for a fix.
 */
export function mermaidBlockLines(markdown: string): number[] {
  const lines = markdown.split('\n');
  const out: number[] = [];
  let open: { char: string; length: number; mermaid: boolean; line: number } | null = null;
  lines.forEach((raw, i) => {
    const line = raw.replace(/\r$/, '');
    const f = fence(line);
    if (!open) {
      if (f) {
        const lang = f.info.split(/\s+/)[0] ?? '';
        open = {
          char: f.char,
          length: f.length,
          mermaid: lang.toLowerCase() === 'mermaid',
          line: i + 1,
        };
      }
    } else if (f && f.char === open.char && f.length >= open.length && f.info === '') {
      if (open.mermaid) out.push(open.line);
      open = null;
    }
  });
  return out;
}

/** The colours a theme gives Mermaid (a subset of the theme's own). */
export type DiagramColors = {
  background: string;
  surface: string;
  surfaceHover: string;
  border: string;
  textPrimary: string;
  textSecondary: string;
  primary: string;
};

/**
 * The theme's colours as Mermaid's theme variables, taken from the theme itself (not the CSS
 * variables, which the theme provider sets only after the diagrams have drawn).
 */
export function themeVariables(c: DiagramColors): Record<string, string> {
  return {
    background: c.background,
    primaryColor: c.surface,
    primaryTextColor: c.textPrimary,
    primaryBorderColor: c.primary,
    secondaryColor: c.surfaceHover,
    tertiaryColor: c.surface,
    lineColor: c.textSecondary,
    textColor: c.textPrimary,
    mainBkg: c.surface,
    nodeBorder: c.border,
    clusterBkg: c.surface,
    clusterBorder: c.border,
    actorBkg: c.surface,
    actorBorder: c.border,
    actorTextColor: c.textPrimary,
    signalColor: c.textPrimary,
    signalTextColor: c.textPrimary,
    noteBkgColor: c.surfaceHover,
    noteTextColor: c.textPrimary,
    fontFamily: 'inherit',
  };
}

let counter = 0;

/** Draw `code` as SVG, or throw Mermaid's parse error. */
export async function renderMermaid(
  code: string,
  variables: Record<string, string>
): Promise<string> {
  const mermaid = (await import('mermaid')).default;
  mermaid.initialize({
    startOnLoad: false,
    securityLevel: 'strict',
    theme: 'base',
    themeVariables: variables,
  });
  await mermaid.parse(code);
  counter += 1;
  const { svg } = await mermaid.render(`ca-mermaid-${counter}`, code);
  return svg;
}

/** A parse error, short enough to send back and show. */
export function errorText(e: unknown): string {
  const text = e instanceof Error ? e.message : String(e);
  return text.trim().slice(0, 2000) || 'The diagram could not be drawn.';
}
