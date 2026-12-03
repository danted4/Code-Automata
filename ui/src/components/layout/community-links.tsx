/**
 * GitHub (to report an issue) and Discord (to talk about it), pinned to the window's top right on
 * every page. Each page leaves that corner clear: the board and Worktrees start lower, the
 * Settings header keeps its right side free.
 *
 * Plain links in a new window: the desktop app opens every http(s) link in the default browser
 * (`open_outside` in crates/app/src/main.rs), a browser opens a tab.
 */

export const GITHUB_ISSUES_URL = 'https://github.com/danted4/Code-Automata/issues';
/** The permanent invite to the danted4 server (no expiry, unlimited uses; lands in #welcome). */
export const DISCORD_INVITE_URL = 'https://discord.gg/m2DGuDDx3b';

// Brand marks from Simple Icons (CC0, simpleicons.org), 24×24, one path each.
const GITHUB_PATH =
  'M12 .297c-6.63 0-12 5.373-12 12 0 5.303 3.438 9.8 8.205 11.385.6.113.82-.258.82-.577 0-.285-.01-1.04-.015-2.04-3.338.724-4.042-1.61-4.042-1.61C4.422 18.07 3.633 17.7 3.633 17.7c-1.087-.744.084-.729.084-.729 1.205.084 1.838 1.236 1.838 1.236 1.07 1.835 2.809 1.305 3.495.998.108-.776.417-1.305.76-1.605-2.665-.3-5.466-1.332-5.466-5.93 0-1.31.465-2.38 1.235-3.22-.135-.303-.54-1.523.105-3.176 0 0 1.005-.322 3.3 1.23.96-.267 1.98-.399 3-.405 1.02.006 2.04.138 3 .405 2.28-1.552 3.285-1.23 3.285-1.23.645 1.653.24 2.873.12 3.176.765.84 1.23 1.91 1.23 3.22 0 4.61-2.805 5.625-5.475 5.92.42.36.81 1.096.81 2.22 0 1.606-.015 2.896-.015 3.286 0 .315.21.69.825.57C20.565 22.092 24 17.592 24 12.297c0-6.627-5.373-12-12-12';
const DISCORD_PATH =
  'M20.317 4.3698a19.7913 19.7913 0 00-4.8851-1.5152.0741.0741 0 00-.0785.0371c-.211.3753-.4447.8648-.6083 1.2495-1.8447-.2762-3.68-.2762-5.4868 0-.1636-.3933-.4058-.8742-.6177-1.2495a.077.077 0 00-.0785-.037 19.7363 19.7363 0 00-4.8852 1.515.0699.0699 0 00-.0321.0277C.5334 9.0458-.319 13.5799.0992 18.0578a.0824.0824 0 00.0312.0561c2.0528 1.5076 4.0413 2.4228 5.9929 3.0294a.0777.0777 0 00.0842-.0276c.4616-.6304.8731-1.2952 1.226-1.9942a.076.076 0 00-.0416-.1057c-.6528-.2476-1.2743-.5495-1.8722-.8923a.077.077 0 01-.0076-.1277c.1258-.0943.2517-.1923.3718-.2914a.0743.0743 0 01.0776-.0105c3.9278 1.7933 8.18 1.7933 12.0614 0a.0739.0739 0 01.0785.0095c.1202.099.246.1981.3728.2924a.077.077 0 01-.0066.1276 12.2986 12.2986 0 01-1.873.8914.0766.0766 0 00-.0407.1067c.3604.698.7719 1.3628 1.225 1.9932a.076.076 0 00.0842.0286c1.961-.6067 3.9495-1.5219 6.0023-3.0294a.077.077 0 00.0313-.0552c.5004-5.177-.8382-9.6739-3.5485-13.6604a.061.061 0 00-.0312-.0286zM8.02 15.3312c-1.1825 0-2.1569-1.0857-2.1569-2.419 0-1.3332.9555-2.4189 2.157-2.4189 1.2108 0 2.1757 1.0952 2.1568 2.419 0 1.3332-.9555 2.4189-2.1569 2.4189zm7.9748 0c-1.1825 0-2.1569-1.0857-2.1569-2.419 0-1.3332.9554-2.4189 2.1569-2.4189 1.2108 0 2.1757 1.0952 2.1568 2.419 0 1.3332-.946 2.4189-2.1568 2.4189Z';

const LINKS = [
  {
    id: 'github',
    label: 'GitHub',
    href: GITHUB_ISSUES_URL,
    path: GITHUB_PATH,
    title: `Facing an issue? Report it on GitHub\n${GITHUB_ISSUES_URL}`,
  },
  {
    id: 'discord',
    label: 'Discord',
    href: DISCORD_INVITE_URL,
    path: DISCORD_PATH,
    title: `Or talk about it on Discord\n${DISCORD_INVITE_URL}`,
  },
];

/**
 * Dim at rest; on hover or keyboard focus the accent color with a small box (1px accent border,
 * 4px radius, a faint card fill).
 */
const linkClass =
  'flex items-center gap-[5px] rounded-[4px] border border-transparent px-1.5 py-[3px] text-[11px] leading-none ' +
  'text-[color:var(--color-text-muted)] transition-colors focus-visible:outline-none ' +
  'hover:border-[color:var(--color-primary)] hover:bg-[color:var(--color-surface)] hover:text-[color:var(--color-primary)] ' +
  'focus-visible:border-[color:var(--color-primary)] focus-visible:bg-[color:var(--color-surface)] focus-visible:text-[color:var(--color-primary)]';

export function CommunityLinks() {
  return (
    <nav
      aria-label="Community"
      data-testid="community-links"
      className="fixed right-4 top-2 z-30 flex items-center gap-1"
    >
      {LINKS.map((l) => (
        <a
          key={l.id}
          href={l.href}
          target="_blank"
          rel="noopener noreferrer"
          title={l.title}
          data-testid={`community-${l.id}`}
          className={linkClass}
        >
          <svg
            viewBox="0 0 24 24"
            fill="currentColor"
            aria-hidden="true"
            className="h-[13px] w-[13px]"
          >
            <path d={l.path} />
          </svg>
          {l.label}
        </a>
      ))}
    </nav>
  );
}
