import { KanbanBoard } from '@/components/kanban/board';

export default function Home() {
  return (
    // pt-8: the top right is the community links' (components/layout/community-links.tsx): 8px
    // from the top, 21px tall.
    <div className="h-screen flex flex-col pt-8" style={{ background: 'var(--color-background)' }}>
      <KanbanBoard />
    </div>
  );
}
