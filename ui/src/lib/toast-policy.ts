/**
 * How long a toast stays, in milliseconds. A toast goes on its own unless what it says is fatal
 * (the page cannot work until it is fixed); a fatal one stays until its problem is gone, and like
 * every toast it has a close button.
 */
export const TOAST_MS = {
  /** Everything not named below: done, failed, a warning (sonner's default 4 s is short to read). */
  default: 6000,
  /** Connecting to the server: it also goes as soon as the connection opens. */
  connecting: 8000,
  /** Something to act on in the toast itself (Delete an unreadable task file). */
  actionable: 12000,
  /** The board cannot work: the server refused the project, the tasks cannot be loaded. */
  fatal: Infinity,
} as const;
