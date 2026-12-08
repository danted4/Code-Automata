/**
 * Discussion Modal: the planning discussion for one task, grill-style, in a dialog like the plan
 * review. The conversation on the left (the planner's turns as markdown, the user's replies),
 * the decision tree on the right. The current question, its quick replies (they pre-fill the
 * reply box) and the reply box stay at the bottom; the conversation starts just above them and
 * grows upwards, scrolling once it fills the dialog, so a new message always lands just above
 * the reply box. One question per turn; a reply can be a discussion, not only an answer.
 */

import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { Loader2, Send, SkipForward } from 'lucide-react';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { SCROLL_CLEAR } from '@/lib/utils';
import { Button } from '@/components/ui/button';
import { Textarea } from '@/components/ui/textarea';
import { api } from '@/lib/api';
import type { DecisionNode } from '@/lib/api/types/DecisionNode';
import type { DiscussionEntry } from '@/lib/api/types/DiscussionEntry';
import {
  NODE_STATUS_LABELS,
  STEP_GAP_MS,
  discussionEnded,
  discussionState,
  draftKey,
  haltText,
  inStepGap,
  movedOnText,
  whileSettling,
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
import { isCommand, runTaskAction } from '@/store/task-actions';
import { startLogin, useLoginState, useProviderStore } from '@/store/provider-store';
import { useTaskViewStore } from '@/store/task-view-store';
import type { TaskModalProps } from './modal-props';
import { PlanMarkdown } from './plan-markdown';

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

export function DiscussionModal({ taskId, open, onOpenChange }: TaskModalProps) {
  const task = useTask(taskId);
  const projectPath = useProjectStore((s) => s.projectPath);
  const show = useTaskViewStore((s) => s.show);
  const key = draftKey(projectPath, taskId);
  const [draft, setDraft] = useState(() => loadDraft(storage(), key));
  const [entries, setEntries] = useState<DiscussionEntry[]>([]);
  const [sending, setSending] = useState(false);
  const [acting, setActing] = useState(false);
  const login = useLoginState();
  const log = useRef<HTMLDivElement>(null);
  const box = useRef<HTMLTextAreaElement>(null);
  // Whether the log is scrolled to its end (then it stays there as its content grows).
  const atEnd = useRef(true);
  // Only the newest transcript request may set it: an older, slower answer would drop newer lines.
  const latest = useRef(0);

  // The transcript follows the task: reload it on every change (the engine writes an entry
  // before the update that announces it; reading the local file is cheap).
  const updatedAt = task?.updatedAt ?? 0;
  const reload = useCallback(() => {
    const request = ++latest.current;
    api.tasks
      .discussion(taskId)
      .then((list) => {
        if (request === latest.current) setEntries(list);
      })
      .catch(() => undefined);
  }, [taskId]);
  useEffect(() => {
    reload();
  }, [reload, updatedAt]);

  const raw = task ? discussionState(task) : null;
  // A halt that may only be the moment between two steps shows as still working until it holds.
  const gapKey = task && raw && inStepGap(task, raw) ? `${task.id}:${task.updatedAt}` : null;
  const [heldGap, setHeldGap] = useState<string | null>(null);
  useEffect(() => {
    if (!gapKey) return;
    const timer = setTimeout(() => setHeldGap(gapKey), STEP_GAP_MS);
    return () => clearTimeout(timer);
  }, [gapKey]);
  const state = raw && gapKey && heldGap !== gapKey ? whileSettling(raw) : raw;
  const thinking = state?.kind === 'thinking';
  // The newest message sits just above the reply box: a new one scrolls the log to its end.
  useLayoutEffect(() => {
    const el = log.current;
    if (!el) return;
    el.scrollTop = el.scrollHeight;
    atEnd.current = true;
  }, [entries.length, thinking]);
  // A message can grow after it is drawn (a Mermaid diagram loads on first use): stay at the end
  // if the user was there, so the newest line is not left below the fold. A callback ref, since
  // the dialog's content mounts after the first render (in a portal).
  const observer = useRef<ResizeObserver | null>(null);
  const watchContent = useCallback((node: HTMLDivElement | null) => {
    observer.current?.disconnect();
    observer.current = null;
    if (!node || typeof ResizeObserver === 'undefined') return;
    observer.current = new ResizeObserver(() => {
      const el = log.current;
      if (el && atEnd.current) el.scrollTop = el.scrollHeight;
    });
    observer.current.observe(node);
  }, []);

  if (!task || !state) return null;

  const setAndKeep = (text: string) => {
    setDraft(text);
    saveDraft(storage(), key, text);
  };

  const status = taskStatus(task);
  const question = state.kind === 'your_turn' ? state.question : null;
  const options = replyOptions(question);
  const lastAgent = entries.map((e) => e.by).lastIndexOf('agent');
  const groups = treeGroups(task);
  const cost = costText(task.usage?.planning);
  const action = primaryAction(status, login);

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
    if (done) onOpenChange(false);
  };

  const fill = (text: string) => {
    setAndKeep(text);
    box.current?.focus();
  };

  return (
    <Dialog open={open} onOpenChange={sending ? undefined : onOpenChange}>
      <DialogContent
        className="h-[90vh] sm:max-w-[1100px]"
        data-testid="discussion-modal"
        onOpenAutoFocus={(e) => {
          // Focus the reply box, never "Skip to plan" (the first button), which has no undo.
          if (!box.current) return;
          e.preventDefault();
          box.current.focus();
        }}
      >
        <DialogHeader className="pr-8">
          <div className="flex items-start gap-3">
            <div className="min-w-0 flex-1 space-y-1.5">
              <DialogTitle className="truncate" data-testid="discussion-title">
                {task.title}
              </DialogTitle>
              <DialogDescription className="text-xs" style={muted}>
                Planning discussion · {agentLines(task)[0]?.text}
                {cost ? ` · ${cost} so far` : ''}
              </DialogDescription>
            </div>
            {!discussionEnded(state) && (
              <Button
                variant="outline"
                size="sm"
                data-testid="discussion-skip"
                disabled={sending || thinking}
                onClick={skip}
              >
                <SkipForward className="h-4 w-4" /> Skip to plan
              </Button>
            )}
          </div>
        </DialogHeader>

        <div className="flex min-h-0 flex-1 gap-4">
          <section className="flex min-w-0 flex-1 flex-col">
            {/* A column whose first child takes the free space: short logs sit at the bottom. */}
            <div
              ref={log}
              className="flex min-h-0 flex-1 flex-col overflow-y-auto pr-3"
              data-testid="discussion-log"
              onScroll={(e) => {
                const el = e.currentTarget;
                atEnd.current = el.scrollHeight - el.scrollTop - el.clientHeight < 24;
              }}
            >
              <div ref={watchContent} className="mt-auto space-y-4 pb-3">
                {entries.length === 0 && (
                  <p className="text-sm" style={muted}>
                    The planner reads the code and asks its first question.
                  </p>
                )}
                {entries.map((e, i) => (
                  <EntryView
                    key={i}
                    entry={e}
                    // The open question is in the footer; answered ones stay in the log.
                    showQuestion={!(question && i === lastAgent)}
                  />
                ))}
                {thinking && (
                  <p
                    className="flex items-center gap-2 text-sm"
                    style={secondary}
                    data-testid="discussion-thinking"
                  >
                    <Loader2 className="h-4 w-4 animate-spin" /> Thinking…
                  </p>
                )}
                {state?.kind === 'writing_plan' && (
                  <p className="flex items-center gap-2 text-sm" style={secondary}>
                    <Loader2 className="h-4 w-4 animate-spin" /> Writing the plan…
                  </p>
                )}
              </div>
            </div>

            <div
              className="shrink-0 space-y-2 border-t pt-3"
              style={{ borderColor: 'var(--color-border)' }}
              data-testid="discussion-footer"
            >
              {state.kind === 'writing_plan' && (
                <p
                  className="flex items-center gap-2 text-sm"
                  style={secondary}
                  data-testid="discussion-writing-plan"
                >
                  <Loader2 className="h-4 w-4 animate-spin" /> The discussion is over. Writing the
                  plan…
                </p>
              )}
              {state.kind === 'plan_ready' && (
                <div className="flex items-center justify-between gap-3">
                  <p className="text-sm" style={secondary} data-testid="discussion-over">
                    The discussion is over and the plan is written.
                  </p>
                  <Button
                    data-testid="discussion-review-plan"
                    onClick={() => show(task.id, 'plan')}
                    style={{
                      background: 'var(--color-primary)',
                      color: 'var(--color-primary-text)',
                    }}
                  >
                    Review the plan
                  </Button>
                </div>
              )}
              {state.kind === 'moved_on' && (
                <div className="flex items-center justify-between gap-3">
                  <p className="text-sm" style={secondary} data-testid="discussion-moved-on">
                    {movedOnText(task)}
                  </p>
                  <Button
                    variant="outline"
                    onClick={() => onOpenChange(false)}
                    data-testid="discussion-close"
                  >
                    Close
                  </Button>
                </div>
              )}
              {state.kind === 'over' && (
                <p className="text-sm" style={secondary} data-testid="discussion-over">
                  The discussion is over.
                </p>
              )}
              {(state.kind === 'stopped' || state.kind === 'plan_stopped') && action && (
                <div className="flex items-center justify-between gap-3">
                  <p
                    className="text-sm line-clamp-3"
                    style={secondary}
                    data-testid="discussion-stopped"
                  >
                    {haltText(
                      state.kind === 'plan_stopped' ? 'Writing the plan' : 'The planner',
                      status
                    )}
                  </p>
                  {action === 'log_in' && status.kind === 'logged_out' && (
                    <Button
                      data-testid="discussion-stopped-action"
                      disabled={acting}
                      onClick={async () => {
                        setActing(true);
                        const opened = await startLogin(status.provider, projectPath);
                        setActing(false);
                        if (!opened) useTaskViewStore.getState().show(task.id, 'details');
                      }}
                      style={{
                        background: 'var(--color-primary)',
                        color: 'var(--color-primary-text)',
                      }}
                    >
                      {ACTION_LABELS.log_in}
                    </Button>
                  )}
                  {isCommand(action) && (
                    <Button
                      data-testid="discussion-stopped-action"
                      disabled={acting}
                      onClick={async () => {
                        setActing(true);
                        const done = await runTaskAction(task.id, action);
                        if (!done && status.kind === 'logged_out') {
                          void useProviderStore.getState().recheck(status.provider);
                        }
                        setActing(false);
                      }}
                      style={{
                        background: 'var(--color-primary)',
                        color: 'var(--color-primary-text)',
                      }}
                    >
                      {acting ? (
                        <Loader2 className="h-4 w-4 animate-spin" />
                      ) : (
                        ACTION_LABELS[action]
                      )}
                    </Button>
                  )}
                </div>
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
              {!discussionEnded(state) && (
                <div className="flex items-center gap-2">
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
                    style={{
                      background: 'var(--color-primary)',
                      color: 'var(--color-primary-text)',
                    }}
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
            className={`hidden w-[19rem] shrink-0 space-y-4 overflow-y-auto border-l pl-4 sm:block ${SCROLL_CLEAR}`}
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
      </DialogContent>
    </Dialog>
  );
}

function EntryView({ entry, showQuestion }: { entry: DiscussionEntry; showQuestion: boolean }) {
  const mine = entry.by === 'user';
  const asked = showQuestion ? entry.question : null;
  const who = { agent: 'Planner', user: 'You', engine: 'Code-Automata' }[entry.by];
  return (
    <div className={mine ? 'flex justify-end' : ''} data-testid={`discussion-entry-${entry.by}`}>
      <div
        className="max-w-[85%] rounded-lg border px-3 py-2 text-sm"
        style={{
          borderColor: 'var(--color-border)',
          background: mine ? 'var(--color-surface-hover)' : 'var(--color-background)',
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
        {asked && (
          <div
            className="mt-2 border-t pt-2"
            style={{ borderColor: 'var(--color-border)' }}
            data-testid="discussion-entry-question"
          >
            <p className="font-medium" style={primary}>
              {asked.text}
            </p>
            {asked.recommendation && (
              <p className="text-xs" style={secondary}>
                Recommended: <strong>{asked.recommendation}</strong>
                {asked.why ? ` — ${asked.why}` : ''}
              </p>
            )}
          </div>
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
      <div className="flex items-start gap-1.5">
        <span className="shrink-0 whitespace-nowrap font-mono" style={muted}>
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
