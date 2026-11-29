/**
 * The project memory (`.code-automata/memory.md`): what earlier tasks learned, which every prompt
 * gets. Read and saved on its own (`/api/memory`), not with the settings form. A save refused
 * because the file changed meanwhile keeps the typed text and offers to reload or save over it.
 */

import { useEffect, useState } from 'react';
import { AlertTriangle, Loader2, Save } from 'lucide-react';
import { toast } from 'sonner';
import { Button } from '@/components/ui/button';
import { Textarea } from '@/components/ui/textarea';
import { ApiError, api, errorMessage } from '@/lib/api';
import type { MemoryView } from '@/lib/api/types/MemoryView';
import { memoryAddedLines, memoryNote } from '@/lib/settings-form';

const muted = { color: 'var(--color-text-muted)' };

export function ProjectMemory() {
  const [view, setView] = useState<MemoryView | null>(null);
  const [text, setText] = useState('');
  const [saving, setSaving] = useState(false);
  // The file as it is now, after a save was refused because it changed meanwhile.
  const [conflict, setConflict] = useState<MemoryView | null>(null);

  useEffect(() => {
    let live = true;
    api.memory
      .get()
      .then((v) => {
        if (!live) return;
        setView(v);
        setText(v.text);
      })
      .catch((e) => {
        if (live) toast.error(errorMessage(e));
      });
    return () => {
      live = false;
    };
  }, []);

  if (!view) {
    return <Loader2 className="h-4 w-4 animate-spin" />;
  }

  // Saves the text over `base`. A refusal (the file changed meanwhile: a task was marked done)
  // keeps the text and shows what is in the file now, to reload it or save over it.
  const submit = async (base: string) => {
    setSaving(true);
    try {
      const saved = await api.memory.save(text, base);
      setView(saved);
      setText(saved.text);
      setConflict(null);
      toast.success('Project memory saved');
    } catch (e) {
      if (!(e instanceof ApiError && e.status === 409)) {
        toast.error(errorMessage(e));
        return;
      }
      try {
        const now = await api.memory.get();
        if (now.text === text) {
          // The file already holds the text: nothing is lost, and nothing is left to save.
          setView(now);
          setConflict(null);
          toast.success('Project memory saved');
        } else {
          setConflict(now);
        }
      } catch (e2) {
        // The refusal must still be said: without the file there is no notice (or an old one).
        toast.error(`${errorMessage(e)} It could not be read again: ${errorMessage(e2)}`);
      }
    } finally {
      setSaving(false);
    }
  };

  const reload = () => {
    if (!conflict) return;
    setView(conflict);
    setText(conflict.text);
    setConflict(null);
  };

  const note = memoryNote(view);
  // Always from what the edit started from, so a second refusal lists all that would be replaced.
  const added = conflict ? memoryAddedLines(view.text, conflict.text) : [];
  return (
    <div className="space-y-2" data-testid="settings-memory">
      <Textarea
        rows={8}
        className="font-mono text-xs"
        placeholder="Nothing learned yet. Agents add a line here when they find something later tasks should know."
        value={text}
        onChange={(e) => setText(e.target.value)}
        data-testid="settings-memory-text"
      />
      {conflict && (
        <div
          className="space-y-2 rounded-md border p-3 text-xs"
          style={{ borderColor: 'var(--color-warning)' }}
          data-testid="settings-memory-conflict"
        >
          <p className="flex items-start gap-2" style={{ color: 'var(--color-warning)' }}>
            <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
            The memory file changed while you were editing (a task marked done added to it). Your
            text is kept and has not been saved.
          </p>
          {added.length > 0 ? (
            <ul className="space-y-0.5 font-mono" data-testid="settings-memory-added">
              {added.map((line, i) => (
                <li key={i} className="break-all">
                  {line}
                </li>
              ))}
            </ul>
          ) : (
            <p style={muted} data-testid="settings-memory-added">
              Lines were changed or removed.
            </p>
          )}
          <div className="flex gap-2">
            <Button
              size="sm"
              variant="outline"
              onClick={reload}
              disabled={saving}
              data-testid="settings-memory-reload"
            >
              Reload the file
            </Button>
            <Button
              size="sm"
              variant="outline"
              onClick={() => submit(conflict.text)}
              disabled={saving}
              data-testid="settings-memory-overwrite"
            >
              Save mine over it
            </Button>
          </div>
        </div>
      )}
      <div className="flex items-center gap-3">
        <Button
          size="sm"
          onClick={() => submit(view.text)}
          disabled={saving || conflict !== null || text === view.text}
          data-testid="settings-memory-save"
          style={{ background: 'var(--color-primary)', color: 'var(--color-primary-text)' }}
        >
          {saving ? <Loader2 className="h-4 w-4 animate-spin" /> : <Save className="h-4 w-4" />}
          Save memory
        </Button>
        <span
          className="text-xs"
          style={view.truncated ? { color: 'var(--color-warning)' } : muted}
          data-testid="settings-memory-note"
        >
          {note}
        </span>
      </div>
    </div>
  );
}
