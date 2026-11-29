/**
 * Plan Markdown: a read-only rendering of a task's plan (GitHub-flavoured markdown), styled with
 * the theme's colour variables.
 */

import { createContext, useContext, useMemo, type ComponentProps } from 'react';
import ReactMarkdown, { type Components, type ExtraProps } from 'react-markdown';
import remarkGfm from 'remark-gfm';
import { cn } from '@/lib/utils';
import { mermaidBlockLines } from '@/lib/mermaid';
import { MermaidDiagram } from './mermaid-diagram';

const primary = { color: 'var(--color-text-primary)' };
const secondary = { color: 'var(--color-text-secondary)' };
const border = { borderColor: 'var(--color-border)' };

// Code inside a block takes the block's look; the inline style is cleared there.
function CodeBlock(props: ComponentProps<'pre'>) {
  return (
    <pre
      className="mb-3 overflow-x-auto rounded-md p-3 font-mono text-xs [&>code]:bg-transparent [&>code]:p-0 [&>code]:text-inherit"
      style={{ background: 'var(--color-background)', color: 'var(--color-text-secondary)' }}
      {...props}
    />
  );
}

const components: Components = {
  h1: ({ node: _node, ...props }) => (
    <h1 className="mt-5 mb-2 text-xl font-bold first:mt-0" style={primary} {...props} />
  ),
  h2: ({ node: _node, ...props }) => (
    <h2
      className="mt-5 mb-2 border-b pb-1 text-lg font-semibold first:mt-0"
      style={{ ...primary, ...border }}
      {...props}
    />
  ),
  h3: ({ node: _node, ...props }) => (
    <h3 className="mt-4 mb-2 text-base font-semibold first:mt-0" style={primary} {...props} />
  ),
  h4: ({ node: _node, ...props }) => (
    <h4 className="mt-3 mb-1 text-sm font-semibold first:mt-0" style={primary} {...props} />
  ),
  p: ({ node: _node, ...props }) => (
    <p className="mb-3 leading-relaxed" style={secondary} {...props} />
  ),
  ul: ({ node: _node, ...props }) => (
    <ul className="mb-3 ml-6 list-disc space-y-1" style={secondary} {...props} />
  ),
  ol: ({ node: _node, ...props }) => (
    <ol className="mb-3 ml-6 list-decimal space-y-1" style={secondary} {...props} />
  ),
  li: ({ node: _node, ...props }) => <li className="leading-relaxed" {...props} />,
  a: ({ node: _node, ...props }) => (
    <a
      className="underline underline-offset-2"
      style={{ color: 'var(--color-info)' }}
      target="_blank"
      rel="noreferrer"
      {...props}
    />
  ),
  strong: ({ node: _node, ...props }) => (
    <strong className="font-semibold" style={primary} {...props} />
  ),
  blockquote: ({ node: _node, ...props }) => (
    <blockquote
      className="mb-3 border-l-4 pl-4 italic"
      style={{ borderColor: 'var(--color-info)', color: 'var(--color-text-muted)' }}
      {...props}
    />
  ),
  hr: ({ node: _node, ...props }) => <hr className="my-4" style={border} {...props} />,
  pre: ({ node: _node, ...props }) => <CodeBlock {...props} />,
  code: ({ node: _node, className, ...props }) => (
    <code
      className={cn(
        'rounded bg-[var(--color-background)] px-1.5 py-0.5 font-mono text-[0.9em] text-[color:var(--color-info)]',
        className
      )}
      {...props}
    />
  ),
  table: ({ node: _node, ...props }) => (
    <div className="mb-3 overflow-x-auto">
      <table className="w-full border-collapse text-sm" style={secondary} {...props} />
    </div>
  ),
  th: ({ node: _node, ...props }) => (
    <th
      className="border px-2 py-1 text-left font-semibold"
      style={{ ...primary, ...border }}
      {...props}
    />
  ),
  td: ({ node: _node, ...props }) => <td className="border px-2 py-1" style={border} {...props} />,
};

/** The text of a hast node and its children. */
function textOf(node: unknown): string {
  const n = node as { type?: string; value?: string; children?: unknown[] };
  if (n?.type === 'text') return n.value ?? '';
  return (n?.children ?? []).map(textOf).join('');
}

/** What the diagrams of one markdown need: where the Mermaid blocks start, and the plan view's
 * fix state. Read through a context so the renderers stay the same functions across renders (a
 * new one would be a new component type, and React would draw every diagram again). */
type DiagramState = {
  lines: number[];
  fixing: number[];
  onDiagramError?: (index: number, error: string) => void;
};

const NO_DIAGRAMS: DiagramState = { lines: [], fixing: [] };
const DiagramContext = createContext<DiagramState>(NO_DIAGRAMS);
const NOT_FIXING: number[] = [];

function Pre({ node, ...props }: ComponentProps<'pre'> & ExtraProps) {
  const { lines, fixing, onDiagramError } = useContext(DiagramContext);
  const code = node?.children?.[0] as
    | { tagName?: string; properties?: { className?: unknown } }
    | undefined;
  const classes = code?.properties?.className;
  const isMermaid =
    code?.tagName === 'code' && Array.isArray(classes) && classes.includes('language-mermaid');
  if (!isMermaid) return <CodeBlock {...props} />;
  const index = lines.indexOf(node?.position?.start.line ?? -1);
  return (
    <MermaidDiagram
      code={textOf(code)}
      fixing={index >= 0 && fixing.includes(index)}
      onError={index >= 0 && onDiagramError ? (e) => onDiagramError(index, e) : undefined}
    />
  );
}

const withDiagrams: Components = { ...components, pre: Pre };

/**
 * Markdown as the plan views show it. Fenced `mermaid` blocks are drawn as diagrams; one that
 * cannot be drawn shows its code and is reported to `onDiagramError` with its index among the
 * Mermaid blocks (the engine's numbering), and `fixing` names the ones a fix is under way for.
 */
export function PlanMarkdown({
  markdown,
  className,
  onDiagramError,
  fixing = NOT_FIXING,
}: {
  markdown: string;
  className?: string;
  onDiagramError?: (index: number, error: string) => void;
  fixing?: number[];
}) {
  const lines = useMemo(() => mermaidBlockLines(markdown), [markdown]);
  const state = useMemo(() => ({ lines, fixing, onDiagramError }), [lines, fixing, onDiagramError]);
  return (
    <div className={cn('text-sm break-words', className)}>
      <DiagramContext.Provider value={state}>
        <ReactMarkdown remarkPlugins={[remarkGfm]} components={withDiagrams}>
          {markdown}
        </ReactMarkdown>
      </DiagramContext.Provider>
    </div>
  );
}
