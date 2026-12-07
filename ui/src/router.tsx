import { useEffect } from 'react';
import { createBrowserRouter, Link, Outlet, useLocation } from 'react-router';
import { bootReady } from '@/lib/boot';
import { useProjectStore } from '@/store/project-store';
import { ErrorBoundary } from '@/components/error-boundary';
import { BrandBar } from '@/components/layout/brand';
import { CommunityLinks } from '@/components/layout/community-links';
import { Sidebar } from '@/components/layout/sidebar';
import { OpenProjectGate } from '@/components/project/open-project-gate';
import { ThemeProvider } from '@/components/theme/theme-provider';
import { useProjectSync } from '@/store/project-sync';
import { useSidebarStore, useSidebarWidth } from '@/store/sidebar-store';
import { Toaster } from '@/components/ui/sonner';
import { UpdateProgress } from '@/components/update-progress';
import BoardPage from '@/routes/board';
import SettingsPage from '@/routes/settings';
import WorktreesPage from '@/routes/worktrees';

function Layout() {
  useProjectSync();
  const projectPath = useProjectStore((s) => s.projectPath);
  const { pathname } = useLocation();
  // The start-up skeleton is the board's: another page, or the project picker, shows at once.
  useEffect(() => {
    if (pathname !== '/' || projectPath === null) bootReady();
  }, [pathname, projectPath]);
  const collapsed = useSidebarStore((s) => s.collapsed);
  const toggled = useSidebarStore((s) => s.toggled);
  const sidebarWidth = useSidebarWidth();
  return (
    <ErrorBoundary>
      <ThemeProvider>
        <OpenProjectGate>
          <Sidebar />
          {/* Before main, so tab and reading order reach them where they are drawn: at the top. */}
          {collapsed && <BrandBar left={sidebarWidth} appear={toggled} />}
          <CommunityLinks />
          <main
            className="flex-1 min-w-0 overflow-hidden transition-[padding] duration-200 motion-reduce:transition-none"
            style={{ paddingLeft: sidebarWidth }}
          >
            <Outlet />
          </main>
          <Toaster />
        </OpenProjectGate>
        <UpdateProgress />
      </ThemeProvider>
    </ErrorBoundary>
  );
}

function NotFound() {
  return (
    <div className="p-8 space-y-2">
      <h1 className="text-lg font-semibold" style={{ color: 'var(--color-text-primary)' }}>
        Page not found
      </h1>
      <Link to="/" className="text-sm underline" style={{ color: 'var(--color-primary)' }}>
        Back to the board
      </Link>
    </div>
  );
}

export const router = createBrowserRouter([
  {
    element: <Layout />,
    children: [
      { index: true, element: <BoardPage /> },
      { path: 'settings', element: <SettingsPage /> },
      { path: 'worktrees', element: <WorktreesPage /> },
      { path: '*', element: <NotFound /> },
    ],
  },
]);
