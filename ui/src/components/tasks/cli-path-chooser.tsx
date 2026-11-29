/**
 * Choose an agent's CLI file by hand: a path field, a file picker in the desktop app, and "Use this
 * file". The server checks the file and answers with the agent checked again, which is handed to
 * `onChosen`. With a saved choice (`chosen`), "Find it automatically" goes back to finding the
 * file, which is the way out when a chosen file stops working. A copy found only under another
 * node version (`otherNode`) is offered with "Use it", which chooses it like any other file: until
 * then nothing runs it. Used where an agent is reported missing and in Settings.
 */

import { useState } from 'react';
import { FolderOpen, Loader2, RotateCcw } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { api, errorMessage } from '@/lib/api';
import type { OtherNode } from '@/lib/api/types/OtherNode';
import type { Provider } from '@/lib/api/types/Provider';
import type { ProviderInfo } from '@/lib/api/types/ProviderInfo';
import { cliPathError, otherNodeText } from '@/lib/cli-path';
import { native } from '@/lib/native';

type Props = {
  provider: Provider;
  label: string;
  /** The file chosen for this agent, if any, even when it no longer works. */
  chosen: string | null;
  /** A copy found only under another node version, offered with "Use it". */
  otherNode?: OtherNode | null;
  onChosen: (info: ProviderInfo) => void;
};

export function CliPathChooser({ provider, label, chosen, otherNode, onChosen }: Props) {
  const [path, setPath] = useState('');
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  const save = async (value: string) => {
    const problem = cliPathError(value);
    if (problem) {
      setError(problem);
      return;
    }
    setSaving(true);
    setError(null);
    try {
      onChosen(await api.cliPaths.choose(provider, value.trim()));
      setPath('');
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setSaving(false);
    }
  };

  const browse = async () => {
    let picked: string | null | undefined;
    try {
      picked = await native?.pickFile(`Choose the ${label} CLI file`);
    } catch (e) {
      setError(errorMessage(e));
      return;
    }
    if (picked) {
      setPath(picked);
      await save(picked);
    }
  };

  const findAgain = async () => {
    setSaving(true);
    setError(null);
    try {
      onChosen(await api.cliPaths.choose(provider, null));
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="space-y-1.5" data-testid={`cli-chooser-${provider}`}>
      {otherNode && (
        <OtherNodeOffer provider={provider} otherNode={otherNode} onChosen={onChosen} />
      )}
      <div className="flex gap-2">
        <Input
          value={path}
          placeholder={`Full path to the ${label} CLI`}
          className="font-mono text-xs"
          disabled={saving}
          onChange={(e) => {
            setPath(e.target.value);
            setError(null);
          }}
          onKeyDown={(e) => {
            if (e.key === 'Enter') {
              e.preventDefault();
              void save(path);
            }
          }}
          data-testid={`cli-path-input-${provider}`}
        />
        {native && (
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={saving}
            onClick={() => void browse()}
            data-testid={`cli-path-browse-${provider}`}
          >
            <FolderOpen className="h-4 w-4" />
            Choose…
          </Button>
        )}
        <Button
          type="button"
          size="sm"
          disabled={saving || !path.trim()}
          onClick={() => void save(path)}
          data-testid={`cli-path-save-${provider}`}
        >
          {saving && <Loader2 className="h-4 w-4 animate-spin" />}
          Use this file
        </Button>
      </div>
      {chosen && (
        <Button
          type="button"
          variant="outline"
          size="sm"
          disabled={saving}
          onClick={() => void findAgain()}
          data-testid={`cli-path-find-again-${provider}`}
        >
          <RotateCcw className="h-4 w-4" />
          Find it automatically
        </Button>
      )}
      {error && (
        <p
          className="text-xs"
          style={{ color: 'var(--color-error)' }}
          data-testid={`cli-path-error-${provider}`}
        >
          {error}
        </p>
      )}
    </div>
  );
}

/**
 * A CLI found only under another node version, with "Use it", which chooses that file (the server
 * checks it, then the agent is checked again). Nothing runs it before. Shown by the chooser, and by
 * the per-phase agent picker, which has no chooser.
 */
export function OtherNodeOffer({
  provider,
  otherNode,
  onChosen,
}: {
  provider: Provider;
  otherNode: OtherNode;
  onChosen: (info: ProviderInfo) => void;
}) {
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const use = async () => {
    setSaving(true);
    setError(null);
    try {
      onChosen(await api.cliPaths.choose(provider, otherNode.path));
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setSaving(false);
    }
  };
  return (
    <div className="space-y-1">
      <div
        className="flex items-center justify-between gap-2 rounded-md border px-2 py-1.5 text-xs"
        style={{ borderColor: 'var(--color-border)' }}
        data-testid={`cli-other-node-${provider}`}
      >
        <span className="min-w-0 truncate" title={otherNode.path}>
          {otherNodeText(otherNode)}:{' '}
          <span className="font-mono" style={{ color: 'var(--color-text-muted)' }}>
            {otherNode.path}
          </span>
        </span>
        <Button
          type="button"
          size="sm"
          variant="outline"
          className="shrink-0"
          disabled={saving}
          onClick={() => void use()}
          data-testid={`cli-other-node-use-${provider}`}
        >
          {saving && <Loader2 className="h-4 w-4 animate-spin" />}
          Use it
        </Button>
      </div>
      {error && (
        <p
          className="text-xs"
          style={{ color: 'var(--color-error)' }}
          data-testid={`cli-other-node-error-${provider}`}
        >
          {error}
        </p>
      )}
    </div>
  );
}
