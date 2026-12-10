/**
 * The MCP servers this project's agents may use (development and QA runs; planning gets none).
 * Rows are part of the settings form and saved with it; Import copies a server already set up for
 * a CLI or in the project's `.mcp.json` into a new row.
 */

import { type ReactNode, useId, useState } from 'react';
import { AlertTriangle, Download, Loader2, Plus, X } from 'lucide-react';
import { toast } from 'sonner';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { NativeSelect } from '@/components/ui/native-select';
import { Textarea } from '@/components/ui/textarea';
import { api, errorMessage } from '@/lib/api';
import type { McpCandidate } from '@/lib/api/types/McpCandidate';
import type { McpDropped } from '@/lib/api/types/McpDropped';
import { EMPTY_MCP_ROW, type McpRow, mcpDroppedLines, mcpRow } from '@/lib/settings-form';

const muted = { color: 'var(--color-text-muted)' };
const errorStyle = { color: 'var(--color-destructive)' };
/** Inputs at the select's height, so a row's controls line up. */
const FIELD = 'h-9';

/** A labelled field: every control in a row has its label above it, so they align. */
function Field({
  label,
  className,
  children,
}: {
  label: string;
  className?: string;
  children: (id: string) => ReactNode;
}) {
  const id = useId();
  return (
    <div className={`space-y-1.5 ${className ?? ''}`}>
      <Label htmlFor={id} className="text-xs">
        {label}
      </Label>
      {children(id)}
    </div>
  );
}

export function McpServers({
  rows,
  errors,
  dropped,
  onChange,
}: {
  rows: McpRow[];
  errors?: Record<number, string>;
  /** What was left out when the settings were read (names and reasons only, never a value). */
  dropped: McpDropped[];
  onChange: (rows: McpRow[]) => void;
}) {
  const [candidates, setCandidates] = useState<McpCandidate[] | null>(null);
  const [loading, setLoading] = useState(false);
  const set = (i: number, patch: Partial<McpRow>) =>
    onChange(rows.map((r, j) => (j === i ? { ...r, ...patch } : r)));

  const loadCandidates = async () => {
    setLoading(true);
    try {
      setCandidates(await api.mcpImport());
    } catch (e) {
      toast.error(errorMessage(e));
    } finally {
      setLoading(false);
    }
  };

  const names = new Set(rows.map((r) => r.name.trim()));

  return (
    <div className="space-y-3" data-testid="settings-mcp">
      {dropped.length > 0 && (
        <div
          className="space-y-1 rounded-md border p-3 text-sm"
          style={{ borderColor: 'var(--color-warning)', color: 'var(--color-warning)' }}
          data-testid="settings-mcp-dropped"
        >
          {mcpDroppedLines(dropped).map((line, i) => (
            <p key={i} className="flex items-start gap-2">
              <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
              <span className="break-words">{line}</span>
            </p>
          ))}
          <p>They are still in the settings file; saving the settings removes them.</p>
        </div>
      )}
      {rows.length === 0 && (
        <p className="text-sm" style={muted}>
          None: agents get no MCP servers, not even your own.
        </p>
      )}
      {rows.map((row, i) => (
        <div
          key={i}
          className="space-y-3 rounded-md border p-3"
          style={{ borderColor: 'var(--color-border)' }}
          data-testid={`settings-mcp-row-${i}`}
        >
          <div className="flex items-end gap-3">
            <Field label="Name" className="w-56 min-w-0">
              {(id) => (
                <Input
                  id={id}
                  placeholder="name"
                  value={row.name}
                  onChange={(e) => set(i, { name: e.target.value })}
                  className={FIELD}
                  data-testid={`settings-mcp-name-${i}`}
                />
              )}
            </Field>
            <Field label="Kind" className="w-48 shrink-0">
              {(id) => (
                <NativeSelect
                  id={id}
                  value={row.type}
                  onChange={(e) => set(i, { type: e.target.value === 'http' ? 'http' : 'stdio' })}
                  className="w-full"
                  data-testid={`settings-mcp-type-${i}`}
                >
                  <option value="stdio">Program (stdio)</option>
                  <option value="http">Address (HTTP)</option>
                </NativeSelect>
              )}
            </Field>
            <Button
              variant="ghost"
              size="sm"
              className="ml-auto h-9 w-9 shrink-0 p-0"
              aria-label="Remove"
              onClick={() => onChange(rows.filter((_, j) => j !== i))}
              data-testid={`settings-mcp-remove-${i}`}
            >
              <X className="h-4 w-4" />
            </Button>
          </div>
          {row.type === 'stdio' ? (
            <>
              <Field label="Command">
                {(id) => (
                  <Input
                    id={id}
                    placeholder="npx"
                    value={row.command}
                    onChange={(e) => set(i, { command: e.target.value })}
                    title={row.command || undefined}
                    className={`${FIELD} font-mono`}
                    data-testid={`settings-mcp-command-${i}`}
                  />
                )}
              </Field>
              <div className="grid gap-3 sm:grid-cols-2">
                <Field label="Arguments, one per line">
                  {(id) => (
                    <Textarea
                      id={id}
                      rows={3}
                      value={row.args}
                      onChange={(e) => set(i, { args: e.target.value })}
                      className="font-mono"
                    />
                  )}
                </Field>
                <Field label="Variables, NAME=value per line">
                  {(id) => (
                    <Textarea
                      id={id}
                      rows={3}
                      value={row.env}
                      onChange={(e) => set(i, { env: e.target.value })}
                      className="font-mono"
                    />
                  )}
                </Field>
              </div>
            </>
          ) : (
            <>
              <Field label="Address">
                {(id) => (
                  <Input
                    id={id}
                    placeholder="https://example.com/mcp"
                    value={row.url}
                    onChange={(e) => set(i, { url: e.target.value })}
                    className={`${FIELD} font-mono`}
                  />
                )}
              </Field>
              <Field label={'Headers, "Name: value" per line'}>
                {(id) => (
                  <Textarea
                    id={id}
                    rows={3}
                    value={row.headers}
                    onChange={(e) => set(i, { headers: e.target.value })}
                    className="font-mono"
                  />
                )}
              </Field>
            </>
          )}
          {errors?.[i] && (
            <p className="text-xs" style={errorStyle} data-testid={`settings-mcp-error-${i}`}>
              {errors[i]}
            </p>
          )}
        </div>
      ))}
      <div className="flex flex-wrap gap-2">
        <Button
          variant="outline"
          size="sm"
          onClick={() => onChange([...rows, { ...EMPTY_MCP_ROW }])}
          data-testid="settings-mcp-add"
        >
          <Plus className="h-4 w-4" /> Add a server
        </Button>
        <Button
          variant="outline"
          size="sm"
          onClick={loadCandidates}
          disabled={loading}
          data-testid="settings-mcp-import"
        >
          {loading ? (
            <Loader2 className="h-4 w-4 animate-spin" />
          ) : (
            <Download className="h-4 w-4" />
          )}
          Import…
        </Button>
      </div>
      {candidates && (
        <div
          className="space-y-1 rounded-md border p-3"
          style={{ borderColor: 'var(--color-border)' }}
          data-testid="settings-mcp-candidates"
        >
          {candidates.length === 0 ? (
            <p className="text-sm" style={muted}>
              No MCP servers found in Claude Code, Codex or Gemini CLI settings, or in the project's
              .mcp.json.
            </p>
          ) : (
            candidates.map((c) => (
              <div key={`${c.source}/${c.name}`} className="flex items-center gap-2 text-sm">
                <span className="font-mono">{c.name}</span>
                <span className="text-xs" style={muted}>
                  from {c.source}
                </span>
                <Button
                  variant="ghost"
                  size="sm"
                  className="ml-auto h-7"
                  disabled={names.has(c.name)}
                  onClick={() => onChange([...rows, mcpRow(c.name, c.server)])}
                  data-testid={`settings-mcp-take-${c.name}`}
                >
                  {names.has(c.name) ? 'Added' : 'Add'}
                </Button>
              </div>
            ))
          )}
        </div>
      )}
    </div>
  );
}
