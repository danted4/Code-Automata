/**
 * The start-up skeleton (index.html's #boot) goes once the page is really there: the board's first
 * task list loaded (or failed to, so its own message shows), the project picker open, or a page
 * other than the board. It fades out over the page (about 150 ms) and is removed. No minimum time:
 * when everything is ready at once, it is gone at once. `public/boot.js` removes it after 10
 * seconds if none of this happens.
 */

type BootDocument = Pick<Document, 'getElementById'>;

let done = false;

/** Fade the skeleton out and remove it; later calls do nothing. */
export function bootReady(
  doc: BootDocument | null = typeof document === 'undefined' ? null : document,
  later: (fn: () => void, ms: number) => unknown = setTimeout
): void {
  if (done) return;
  done = true;
  const boot = doc?.getElementById('boot');
  if (!boot) return;
  boot.classList.add('boot-out');
  later(() => boot.remove(), 200);
}

/** For tests: forget that the skeleton went. */
export function resetBoot(): void {
  done = false;
}
