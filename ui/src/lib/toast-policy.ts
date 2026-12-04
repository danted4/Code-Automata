/**
 * How long a toast stays, in milliseconds. A toast goes on its own unless what it says is fatal
 * (the page cannot work until it is fixed) or hides something until fixed (task files that cannot
 * be read); those stay until their problem is gone, and like every toast have a close button.
 */
export const TOAST_MS = {
  /** Everything not named below: done, failed, a warning (sonner's default 4 s is short to read). */
  default: 6000,
  /** Connecting to the server: it also goes as soon as the connection opens. */
  connecting: 8000,
  /**
   * Until fixed: the board cannot work (the server refused the project, the tasks cannot be
   * loaded), or tasks are missing from it (their files cannot be read; the toast has their Delete).
   */
  untilFixed: Infinity,
} as const;
