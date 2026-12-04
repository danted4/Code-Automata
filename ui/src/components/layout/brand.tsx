/**
 * The app's name, version and author, as ytd and torrenter show theirs: "Code-Automata", then
 * "v3.3.7 · by danted4" small and dim, and the tagline. The name goes to the board; the version
 * opens its release on GitHub, the author their GitHub profile (in the browser: the app opens
 * http(s) links outside).
 *
 * Two shapes: `BrandLockup` heads the open sidebar (the logo beside three short lines, which fit
 * its width); `BrandBar` is one line at the top left of the page while the sidebar is closed to a
 * rail, in the strip each page keeps clear for the community links on the right.
 */

import { Link } from 'react-router';

export const OWNER = 'danted4';
export const OWNER_URL = `https://github.com/${OWNER}`;
export const TAGLINE = 'Autonomous AI agents';

/** The GitHub release of a version. */
export function releaseUrl(version: string): string {
  return `https://github.com/${OWNER}/Code-Automata/releases/tag/v${version}`;
}

const muted = { color: 'var(--color-text-muted)' };

/** Dim at rest, the accent color on hover or keyboard focus. */
const linkClass =
  'rounded-sm underline-offset-2 transition-colors hover:underline focus-visible:outline-none ' +
  'focus-visible:underline hover:text-[color:var(--color-primary)] ' +
  'focus-visible:text-[color:var(--color-primary)]';

/** "v3.3.7 · by danted4": the version and the author, each a link. */
function Byline({ version }: { version: string }) {
  return (
    <>
      <a
        href={releaseUrl(version)}
        target="_blank"
        rel="noopener noreferrer"
        title={`What's new in v${version}\n${releaseUrl(version)}`}
        data-testid="brand-version"
        className={linkClass}
      >
        v{version}
      </a>
      <span aria-hidden="true"> · </span>
      by{' '}
      <a
        href={OWNER_URL}
        target="_blank"
        rel="noopener noreferrer"
        title={`${OWNER} on GitHub\n${OWNER_URL}`}
        data-testid="brand-owner"
        className={linkClass}
      >
        {OWNER}
      </a>
    </>
  );
}

/** The app's mark: the icon the window and the Dock show. */
export function BrandLogo({ className }: { className?: string }) {
  return <img src="/icon.png" alt="" aria-hidden="true" draggable={false} className={className} />;
}

/** The open sidebar's header. */
export function BrandLockup({ version = __APP_VERSION__ }: { version?: string }) {
  return (
    <div data-testid="brand-lockup" className="flex items-center gap-3">
      <BrandLogo className="h-10 w-10 shrink-0" />
      <div className="min-w-0">
        <h1 className="text-lg font-bold leading-tight">
          <Link
            to="/"
            data-testid="brand-name"
            className="rounded-sm focus-visible:outline-none focus-visible:underline"
            style={{ color: 'var(--color-text-primary)' }}
            title="Kanban Board"
          >
            Code-Automata
          </Link>
        </h1>
        <p data-testid="brand-byline" className="text-[11px] leading-snug" style={muted}>
          <Byline version={version} />
        </p>
        <p className="text-xs leading-snug" style={muted}>
          {TAGLINE}
        </p>
      </div>
    </div>
  );
}

/**
 * The closed sidebar's brand: one line at the page's top left, beside the rail, at the height of
 * the community links on the right.
 */
export function BrandBar({
  left,
  appear = false,
  version = __APP_VERSION__,
}: {
  left: number;
  /** Fade in after the sidebar has closed (globals.css), rather than show at once. */
  appear?: boolean;
  version?: string;
}) {
  return (
    <div
      data-testid="brand-bar"
      className={`fixed top-2 z-30 flex items-baseline gap-2 whitespace-nowrap leading-none ${appear ? 'sidebar-appear-late' : ''}`}
      style={{ left: left + 16 }}
    >
      <Link
        to="/"
        data-testid="brand-name"
        className="text-sm font-bold rounded-sm focus-visible:outline-none focus-visible:underline"
        style={{ color: 'var(--color-text-primary)' }}
        title="Kanban Board"
      >
        Code-Automata
      </Link>
      <span data-testid="brand-byline" className="text-[11px]" style={muted}>
        <Byline version={version} />
        <span aria-hidden="true"> · </span>
        {TAGLINE}
      </span>
    </div>
  );
}
