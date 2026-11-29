/**
 * Discussion Page: the planning discussion for one task, grill-style. The conversation in the
 * middle (the planner's turns as markdown, the user's replies), the current question with its
 * recommendation and quick replies that pre-fill the reply box, and the decision tree on the
 * right. One question per turn; a reply can be a discussion, not only an answer.
 */

import { useCallback, useEffect, useRef, useState } from 'react';
import { Link, useNavigate, useParams } from 'react-router';
import { ArrowLeft, Loader2, Send, SkipForward } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Textarea } from '@/components/ui/textarea';
import { PlanMarkdown } from '@/components/tasks/plan-markdown';
import { api } from '@/lib/api';
import type { DecisionNode } from '@/lib/api/types/DecisionNode';
import type { DiscussionEntry } from '@/lib/api/types/DiscussionEntry';
import {
  NODE_STATUS_LABELS,
  discussionState,
  draftKey,
  loadDraft,
  quickReply,
  replyOptions,
  revisitText,
  saveDraft,
  treeGroups,
} from '@/lib/discussion';
import { costText } from '@/lib/findings';
import { ACTION_LABELS, agentLines, primaryAction, taskStatus } from '@/lib/task-view';
import { useProjectStore } from '@/store/project-store';
import { act, useTask } from '@/store/task-store';
import { useTaskViewStore } from '@/store/task-view-store';

const primary = { color: 'var(--color-text-primary)' };
const secondary = { color: 'var(--color-text-secondary)' };
const muted = { color: 'var(--color-text-muted)' };

function storage(): Storage | null {
  try {
    return window.localStorage;
  } catch {
    return null;
  }
}

export default function DiscussionPage() {
  const { id = '' } = useParams();
  const task = useTask(id);
  const projectPath = useProjectStore((s) => s.projectPath);
  const show = useTaskViewStore((s) => s.show);
  const navigate = useNavigate();
  const key = draftKey(projectPath, id);
  const [draft, setDraft] = useState(() => loadDraft(storage(), key));
  const [entries, setEntries] = useState<DiscussionEntry[]>([]);
  const [sending, setSending] = useState(false);
  const bottom = useRef<HTMLDivElement>(null);
  const box = useRef<HTMLTextAreaElement>(null);

  // The transcript follows the task: reload it on every change (the engine writes an entry
  // before the update that announces it; reading the local file is cheap).
  const updatedAt = task?.updatedAt ?? 0;
  // The draft belongs to this task: read it again when the page moves to another.
  useEffect(() => {
    setDraft(loadDraft(storage(), key));
  }, [key]);
  const reload = useCallback(() => {
    if (!id) return;
    api.tasks
      .discussion(id)
      .then(setEntries)
      .catch(() => undefined);
  }, [id]);
  useEffect(() => {
    reload();
  }, [reload, updatedAt]);
  useEffect(() => {
    bottom.current?.scrollIntoView({ block: 'end' });
  }, [entries.length]);

  const setAndKeep = (text: string) => {
    setDraft(text);
    saveDraft(storage(), key, text);
  };

  if (!task) {
    return (
      <div className="p-8 space-y-2" data-testid="discussion-missing">
        <p style={secondary}>This task is not in the open project.</p>
        <Link to="/" className="text-sm underline" style={{ color: 'var(--color-primary)' }}>
          Back to the board
        </Link>
      </div>
    );
  }

  const state = discussionState(task);
  const status = taskStatus(task);
  const question = state.kind === 'your_turn' ? state.question : null;
  const options = replyOptions(question);
  const groups = treeGroups(task);
  const cost = costText(task.usage?.planning);
  const action = primaryAction(status);

  const canSend = !sending && state.kind === 'your_turn' && !!draft.trim();
  const send = async () => {
    const text = draft.trim();
    if (!canSend) return;
    setSending(true);
    const done = await act(() => api.tasks.reply(task.id, text));
    setSending(false);
    if (done) {
      setAndKeep('');
      reload();
    }
  };

  const skip = async () => {
    setSending(true);
    const done = await act(() => api.tasks.skipDiscussion(task.id), 'Writing the plan');
    setSending(false);
    if (done) navigate('/');
  };

  const fill = (text: string) => {
    setAndKeep(text);
    box.current?.focus();
  };

  return (
    <div className="flex h-full flex-col" style={{ background: 'var(--color-background)' }}>
      <header
        className="flex flex-wrap items-center gap-3 border-b px-6 py-3"
        style={{ borderColor: 'var(--color-border)' }}
      >
        <Link to="/" aria-label="Back to the board" style={secondary}>
          <ArrowLeft className="h-4 w-4" />
        </Link>
        <div className="min-w-0 flex-1">
          <h1
            className="truncate text-base font-semibold"
            style={primary}
            data-testid="discussion-title"
          >
            {task.title}
          </h1>
          <p className="text-xs" style={muted}>
            Planning discussion · {agentLines(task)[0]?.text}
            {cost ? ` · ${cost} so far` : ''}
          </p>
        </div>
        {state.kind !== 'over' && (
          <Button
            variant="outline"
            size="sm"
            data-testid="discussion-skip"
            disabled={sending || state.kind === 'thinking'}
            onClick={skip}
          >
            <SkipForward className="h-4 w-4" /> Skip to plan
          </Button>
        )}
      </header>

      <div className="flex min-h-0 flex-1">
        <section className="flex min-w-0 flex-1 flex-col">
          <div className="flex-1 space-y-4 overflow-y-auto px-6 py-4" data-testid="discussion-log">
            {entries.length === 0 && (
              <p className="text-sm" style={muted}>
                The planner reads the code and asks its first question.
              </p>
            )}
            {entries.map((e, i) => (
              <EntryView key={i} entry={e} />
            ))}
            {state.kind === 'thinking' && (
              <p
                className="flex items-center gap-2 text-sm"
                style={secondary}
                data-testid="discussion-thinking"
              >
                <Loader2 className="h-4 w-4 animate-spin" /> Thinking…
              </p>
            )}
            <div ref={bottom} />
          </div>

          <div
            className="border-t px-6 py-3 space-y-2"
            style={{ borderColor: 'var(--color-border)' }}
          >
            {state.kind === 'over' && (
              <p className="text-sm" style={secondary} data-testid="discussion-over">
                The discussion is over.{' '}
                {task.planning.stage === 'plan_ready' && (
                  <button
                    type="button"
                    className="underline"
                    style={{ color: 'var(--color-primary)' }}
                    onClick={() => {
                      navigate('/');
                      show(task.id, 'plan');
                    }}
                  >
                    Review the plan
                  </button>
                )}
              </p>
            )}
            {state.kind === 'stopped' && action && (
              <p className="text-sm" style={secondary} data-testid="discussion-stopped">
                The planner is not running ({status.kind.replace('_', ' ')}). Use the card&rsquo;s
                &ldquo;{ACTION_LABELS[action]}&rdquo; to continue.
              </p>
            )}
            {question && (
              <div className="space-y-1" data-testid="discussion-question">
                <p className="text-sm font-medium" style={primary}>
                  {question.text}
                </p>
                {question.recommendation && (
                  <p className="text-xs" style={secondary}>
                    Recommended: <strong>{question.recommendation}</strong>
                    {question.why ? ` — ${question.why}` : ''}
                  </p>
                )}
                {options.length > 0 && (
                  <div className="flex flex-wrap gap-2 pt-1">
                    {options.map((o, i) => (
                      <Button
                        key={o}
                        variant="outline"
                        size="sm"
                        data-testid={`discussion-option-${i}`}
                        onClick={() => fill(quickReply(o, question))}
                      >
                        {o}
                        {o === question.recommendation ? ' (recommended)' : ''}
                      </Button>
                    ))}
                  </div>
                )}
              </div>
            )}
            {state.kind !== 'over' && (
              <div className="flex items-end gap-2">
                <Textarea
                  ref={box}
                  data-testid="discussion-reply"
                  rows={3}
                  value={draft}
                  placeholder="Answer, ask, or discuss: one reply per turn"
                  onChange={(e) => setAndKeep(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) void send();
                  }}
                />
                <Button
                  data-testid="discussion-send"
                  disabled={!canSend}
                  onClick={send}
                  style={{ background: 'var(--color-primary)', color: 'var(--color-primary-text)' }}
                >
                  {sending ? (
                    <Loader2 className="h-4 w-4 animate-spin" />
                  ) : (
                    <Send className="h-4 w-4" />
                  )}
                  Send
                </Button>
              </div>
            )}
          </div>
        </section>

        <aside
          className="w-80 shrink-0 space-y-4 overflow-y-auto border-l px-4 py-4"
          style={{ borderColor: 'var(--color-border)' }}
          data-testid="discussion-tree"
        >
          <h2 className="text-sm font-semibold" style={primary}>
            Decisions
          </h2>
          {groups.length === 0 && (
            <p className="text-xs" style={muted}>
              None yet.
            </p>
          )}
          {groups.map((g) => (
            <div key={g.title} className="space-y-1">
              <h3 className="text-xs font-medium uppercase" style={muted}>
                {g.title}
              </h3>
              <ul className="space-y-1">
                {g.nodes.map((n) => (
                  <NodeView
                    key={n.id}
                    node={n}
                    onRevisit={state.kind === 'your_turn' ? () => fill(revisitText(n)) : null}
                  />
                ))}
              </ul>
            </div>
          ))}
        </aside>
      </div>
    </div>
  );
}

function EntryView({ entry }: { entry: DiscussionEntry }) {
  const mine = entry.by === 'user';
  const who = { agent: 'Planner', user: 'You', engine: 'Code-Automata' }[entry.by];
  return (
    <div className={mine ? 'flex justify-end' : ''} data-testid={`discussion-entry-${entry.by}`}>
      <div
        className="max-w-[80%] rounded-lg border px-3 py-2 text-sm"
        style={{
          borderColor: 'var(--color-border)',
          background: mine ? 'var(--color-surface-hover)' : 'var(--color-surface)',
        }}
      >
        <p className="mb-1 text-xs font-medium" style={muted}>
          {who}
          {entry.kind && entry.kind !== 'question' ? ` · ${entry.kind}` : ''}
        </p>
        {mine ? (
          <p className="whitespace-pre-wrap" style={primary}>
            {entry.text}
          </p>
        ) : (
          <PlanMarkdown markdown={entry.text} />
        )}
      </div>
    </div>
  );
}

function NodeView({ node, onRevisit }: { node: DecisionNode; onRevisit: (() => void) | null }) {
  const struck = node.status === 'pruned';
  return (
    <li
      className="rounded border px-2 py-1 text-xs"
      style={{ borderColor: 'var(--color-border)' }}
      data-testid={`discussion-node-${node.id}`}
      data-status={node.status}
    >
      <div className="flex items-start gap-1">
        <span className="font-mono" style={muted}>
          {node.id}
        </span>
        <span style={{ ...primary, textDecoration: struck ? 'line-through' : undefined }}>
          {node.question}
        </span>
      </div>
      {node.decision && (
        <p style={secondary}>
          → <strong>{node.decision}</strong>
        </p>
      )}
      {node.prunedWhy && <p style={muted}>{node.prunedWhy}</p>}
      <div className="flex items-center justify-between">
        <span style={muted}>{NODE_STATUS_LABELS[node.status]}</span>
        {onRevisit && node.status === 'resolved' && (
          <button
            type="button"
            className="underline"
            style={{ color: 'var(--color-primary)' }}
            onClick={onRevisit}
          >
            Revisit
          </button>
        )}
      </div>
    </li>
  );
}
