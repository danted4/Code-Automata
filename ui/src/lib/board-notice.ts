/**
 * What the board says about its connection to the server, shown as a toast at the bottom right
 * (components/kanban/board.tsx), never above the columns.
 */

import type { StreamState } from '@/lib/api/events';

export type BoardNotice =
  /** The task list could not be loaded; the toast offers "Retry now". */
  | { kind: 'load'; text: string }
  /** The server refused the project's event stream. */
  | { kind: 'refused'; text: string }
  /** The event stream is not open (yet, or any more); it reconnects on its own. */
  | { kind: 'connecting'; text: string };

/**
 * How long the stream may be connecting before the toast shows: at launch and after a short drop
 * it opens within this, and a toast that flashes and goes says nothing.
 */
export const CONNECTING_GRACE_MS = 1500;

export function boardNotice(
  projectOpen: boolean,
  stream: StreamState,
  streamError: string | null,
  loadError: string | null
): BoardNotice | null {
  // Without a project there is no stream to wait for (it stays `closed`).
  if (!projectOpen) return null;
  if (loadError) return { kind: 'load', text: `Cannot load tasks: ${loadError}. Retrying…` };
  if (stream === 'refused') {
    return {
      kind: 'refused',
      text: `The server refused this project: ${streamError ?? 'unknown reason'}`,
    };
  }
  if (stream !== 'open') {
    return { kind: 'connecting', text: 'Connecting to the Code-Automata server…' };
  }
  return null;
}
