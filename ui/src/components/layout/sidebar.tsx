/**
 * Sidebar Navigation
 *
 * The left sidebar: the brand, the project, the pages, the theme and New Task. The chevron tab on
 * its right edge closes it to a rail of icons (each named in its tooltip) and opens it again; the
 * choice is kept (store/sidebar-store.ts). While it is closed the brand moves to the page's top
 * left (`BrandBar`, mounted in router.tsx).
 */

import { useState, useEffect } from 'react';
import { Link, useLocation } from 'react-router';
import {
  ChevronLeft,
  ChevronRight,
  FolderOpen,
  GitBranch,
  LayoutDashboard,
  Plus,
  Settings,
  type LucideIcon,
} from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Badge } from '@/components/ui/badge';
import { NewTaskModal } from '@/components/tasks/new-task-modal';
import { OpenProjectModal } from '@/components/project/open-project-modal';
import { ThemeSwitcher } from '@/components/theme/theme-switcher';
import { useProjectStore } from '@/store/project-store';
import { api } from '@/lib/api';
import { useTaskStore } from '@/store/task-store';
import { hasWorktrees } from '@/lib/review-summary';
import { BrandLockup, BrandLogo, OWNER, TAGLINE } from '@/components/layout/brand';
import { SIDEBAR_OPEN_WIDTH, useSidebarStore, useSidebarWidth } from '@/store/sidebar-store';

/** Fetches worktree count for the current project. Refetches when projectPath or worktreeRefreshKey changes. */
function useWorktreeCount(): number {
  const projectPath = useProjectStore((s) => s.projectPath);
  const worktreeRefreshKey = useProjectStore((s) => s.worktreeRefreshKey);
  // A task gets its worktree when planning starts and loses it when deleted; a done task's can be
  // removed, and reopening the task (leaving Done) brings it back.
  const tasksWithWorktrees = useTaskStore((s) => s.tasks.filter(hasWorktrees).length);
  const doneTasks = useTaskStore((s) => s.tasks.filter((t) => t.phase === 'done').length);
  const [count, setCount] = useState(0);

  useEffect(() => {
    if (!projectPath) {
      setCount(0);
      return;
    }

    let cancelled = false;

    api.worktrees
      .list()
      .then((list) => {
        if (!cancelled) setCount(list.length);
      })
      .catch(() => {
        if (!cancelled) setCount(0);
      });

    return () => {
      cancelled = true;
    };
  }, [projectPath, worktreeRefreshKey, tasksWithWorktrees, doneTasks]);

  return count;
}

const projectLinks = [
  { href: '/', label: 'Kanban Board', icon: LayoutDashboard },
  { href: '/settings', label: 'Settings', icon: Settings },
];

const toolLinks = [{ href: '/worktrees', label: 'Git Worktrees', icon: GitBranch }];

function navTestId(label: string): string {
  return `nav-${label.toLowerCase().replace(/\s+/g, '-')}`;
}

const sectionTitle = 'text-xs font-semibold uppercase';
const muted = { color: 'var(--color-text-muted)' };

/** One page link: icon and label, or only the icon (named in its tooltip) in the rail. */
function NavItem({
  href,
  label,
  icon: Icon,
  active,
  collapsed,
  count = 0,
}: {
  href: string;
  label: string;
  icon: LucideIcon;
  active: boolean;
  collapsed: boolean;
  count?: number;
}) {
  return (
    <Link
      to={href}
      data-testid={navTestId(label)}
      aria-label={collapsed ? (count > 0 ? `${label} (${count})` : label) : undefined}
      title={collapsed ? label : undefined}
      // The inactive colors are classes, not inline styles, so the hover classes can win.
      className={
        'relative flex items-center rounded-lg text-sm transition-colors ' +
        (active
          ? ''
          : 'text-[color:var(--color-text-secondary)] hover:bg-[color:var(--color-background)] ' +
            'hover:text-[color:var(--color-text-primary)] ') +
        (collapsed ? 'h-9 w-9 justify-center' : 'gap-3 px-3 py-2')
      }
      style={
        active
          ? { background: 'var(--color-background)', color: 'var(--color-text-primary)' }
          : undefined
      }
    >
      <Icon className="w-4 h-4 shrink-0" />
      {!collapsed && <span className="min-w-0 flex-1">{label}</span>}
      {count > 0 && (
        <Badge
          data-testid="sidebar-worktree-count"
          variant="secondary"
          className={
            collapsed
              ? 'absolute -right-1 -top-1 h-4 min-w-[1rem] justify-center px-1 py-0 text-[10px] leading-none'
              : 'shrink-0 min-w-[1.25rem] justify-center px-1.5 py-0 text-xs'
          }
          style={{
            background: 'var(--color-primary)',
            color: 'var(--color-primary-text)',
            border: 'none',
          }}
          aria-label={collapsed ? undefined : `${count} worktrees`}
        >
          {count}
        </Badge>
      )}
    </Link>
  );
}

export function Sidebar() {
  const { pathname } = useLocation();
  const [isNewTaskModalOpen, setIsNewTaskModalOpen] = useState(false);
  const [isOpenProjectModalOpen, setIsOpenProjectModalOpen] = useState(false);
  const projectPath = useProjectStore((s) => s.projectPath);
  const worktreeCount = useWorktreeCount();
  const collapsed = useSidebarStore((s) => s.collapsed);
  const toggled = useSidebarStore((s) => s.toggled);
  const toggle = useSidebarStore((s) => s.toggle);
  // After an open or close the new content fades in once the sidebar has moved (globals.css); the
  // old content goes at once. The open content keeps its full width meanwhile, so it never wraps.
  const appear = toggled ? 'sidebar-appear-soon' : '';
  const width = useSidebarWidth();
  const projectName = projectPath ? projectPath.split(/[/\\]/).pop() || projectPath : null;

  const newTask = () => {
    if (!projectPath) {
      setIsOpenProjectModalOpen(true);
    } else {
      setIsNewTaskModalOpen(true);
    }
  };
  const primary = {
    background: 'var(--color-primary)',
    color: 'var(--color-primary-text)',
  };
  const primaryHover = {
    onMouseEnter: (e: React.MouseEvent<HTMLButtonElement>) => {
      e.currentTarget.style.background = 'var(--color-primary-hover)';
    },
    onMouseLeave: (e: React.MouseEvent<HTMLButtonElement>) => {
      e.currentTarget.style.background = 'var(--color-primary)';
    },
  };
  const links = (list: typeof projectLinks) =>
    list.map((link) => (
      <NavItem
        key={link.href}
        {...link}
        active={pathname === link.href}
        collapsed={collapsed}
        count={link.href === '/worktrees' ? worktreeCount : 0}
      />
    ));

  return (
    <>
      <aside
        data-testid="sidebar"
        data-collapsed={collapsed}
        className="fixed left-0 top-0 bottom-0 flex flex-col h-screen z-20 transition-[width] duration-200 motion-reduce:transition-none"
        style={{
          width,
          background: 'var(--color-surface)',
          color: 'var(--color-foreground)',
        }}
      >
        {collapsed ? (
          <div key="rail" className={`flex flex-1 min-h-0 flex-col ${appear}`}>
            {/* The rail: every control as an icon, named in its tooltip. */}
            <div
              data-testid="sidebar-header"
              className="flex justify-center py-3 border-b"
              style={{ borderColor: 'var(--color-border)' }}
            >
              <Link
                to="/"
                aria-label="Code-Automata: Kanban Board"
                title={`Code-Automata v${__APP_VERSION__} · by ${OWNER}\n${TAGLINE}`}
                className="rounded-lg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
              >
                <BrandLogo className="h-9 w-9" />
              </Link>
            </div>
            <nav className="flex-1 overflow-y-auto flex flex-col items-center gap-1 py-3">
              <button
                type="button"
                onClick={() => setIsOpenProjectModalOpen(true)}
                data-testid="sidebar-open-project"
                aria-label="Open Project"
                title={projectPath ? `Open Project\nOpen now: ${projectPath}` : 'Open Project'}
                className="flex h-9 w-9 items-center justify-center rounded-lg transition-colors hover:bg-[color:var(--color-background)]"
                style={muted}
              >
                <FolderOpen className="w-4 h-4" />
              </button>
              <div className="my-1 h-px w-6" style={{ background: 'var(--color-border)' }} />
              {links(projectLinks)}
              <div className="my-1 h-px w-6" style={{ background: 'var(--color-border)' }} />
              {links(toolLinks)}
            </nav>
            <div
              className="flex flex-col items-center gap-2 border-t py-3"
              style={{ borderColor: 'var(--color-border)' }}
            >
              <ThemeSwitcher compact />
              <Button
                data-testid="new-task-button"
                onClick={newTask}
                aria-label="New Task"
                title="New Task"
                className="h-9 w-9 p-0"
                style={primary}
                {...primaryHover}
              >
                <Plus className="w-4 h-4" />
              </Button>
            </div>
          </div>
        ) : (
          <div
            key="open"
            className={`flex flex-1 min-h-0 flex-col shrink-0 ${appear}`}
            style={{ width: SIDEBAR_OPEN_WIDTH }}
          >
            {/* Header */}
            <div
              data-testid="sidebar-header"
              className="p-4 border-b"
              style={{ borderColor: 'var(--color-border)' }}
            >
              <BrandLockup />
            </div>

            {/* Navigation */}
            <nav className="flex-1 overflow-y-auto">
              {/* Project Section */}
              <div data-testid="project-section" className="p-3">
                <div className="flex items-center justify-between mb-2 px-2">
                  <h2 className={sectionTitle} style={muted}>
                    Project
                  </h2>
                  <button
                    type="button"
                    onClick={() => setIsOpenProjectModalOpen(true)}
                    data-testid="sidebar-open-project"
                    className="p-1 rounded hover:opacity-80"
                    title="Open Project"
                  >
                    <FolderOpen className="w-3.5 h-3.5" style={muted} />
                  </button>
                </div>
                {projectName && (
                  <p className="text-xs px-2 mb-2 truncate" style={muted} title={projectPath ?? ''}>
                    {projectName}
                  </p>
                )}
                <div className="space-y-1">{links(projectLinks)}</div>
              </div>

              {/* Tools Section */}
              <div data-testid="tools-section" className="p-3">
                <h2 className={`${sectionTitle} mb-2 px-2`} style={muted}>
                  Tools
                </h2>
                <div className="space-y-1">{links(toolLinks)}</div>
              </div>
            </nav>

            {/* Footer */}
            <div className="border-t" style={{ borderColor: 'var(--color-border)' }}>
              {/* Theme Switcher */}
              <div className="p-4 border-b" style={{ borderColor: 'var(--color-border)' }}>
                <h3 className={`${sectionTitle} mb-3`} style={muted}>
                  Theme
                </h3>
                <ThemeSwitcher />
              </div>

              {/* New Task Button */}
              <div className="p-4">
                <Button
                  data-testid="new-task-button"
                  onClick={newTask}
                  className="w-full font-medium"
                  style={primary}
                  {...primaryHover}
                >
                  <Plus className="w-4 h-4 mr-2" />
                  New Task
                </Button>
              </div>
            </div>
          </div>
        )}

        {/* Close or open: a small tab inside the right edge, halfway down, never over the page. */}
        <button
          type="button"
          onClick={toggle}
          data-testid="sidebar-toggle"
          aria-label={collapsed ? 'Open the sidebar' : 'Close the sidebar'}
          aria-expanded={!collapsed}
          title={collapsed ? 'Open the sidebar' : 'Close the sidebar'}
          className={
            'group absolute right-0 top-1/2 -translate-y-1/2 z-10 flex h-12 w-4 items-center ' +
            'justify-center overflow-hidden rounded-l-md focus-visible:outline-none ' +
            'focus-visible:ring-1 focus-visible:ring-[color:var(--color-primary)]'
          }
          style={{ color: 'var(--color-primary)' }}
        >
          {/* New Task's color, dimmed so it does not compete with it; brighter on hover. */}
          <span
            aria-hidden="true"
            className="absolute inset-0 opacity-25 transition-opacity group-hover:opacity-45 group-focus-visible:opacity-45"
            style={{ background: 'var(--color-primary)' }}
          />
          {collapsed ? (
            <ChevronRight className="relative w-3.5 h-3.5" />
          ) : (
            <ChevronLeft className="relative w-3.5 h-3.5" />
          )}
        </button>

        {/* Soft shadow - gradient overlays content area only, no hard edge on sidebar */}
        <div
          className="absolute top-0 bottom-0 pointer-events-none"
          style={{
            left: '100%',
            width: 24,
            background:
              'linear-gradient(to right, rgba(0,0,0,0.18) 0%, rgba(0,0,0,0.06) 50%, transparent 100%)',
          }}
          aria-hidden
        />
      </aside>

      {/* New Task Modal */}
      <NewTaskModal open={isNewTaskModalOpen} onOpenChange={setIsNewTaskModalOpen} />

      {/* Open Project Modal */}
      <OpenProjectModal open={isOpenProjectModalOpen} onOpenChange={setIsOpenProjectModalOpen} />
    </>
  );
}
