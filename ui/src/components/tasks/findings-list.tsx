/**
 * The review findings ledger: each finding's kind, status, place, the failure the reviewer
 * confirmed, and what dev and the reviewers said about it round by round.
 */

import type { ReactNode } from 'react';
import type { Finding } from '@/lib/api/types/Finding';
import type { Task } from '@/lib/api/types/Task';
import {
  KIND_LABELS,
  SAID_LABELS,
  byLabel,
  denialGroups,
  denialHeading,
  findingPlace,
  statusLabel,
} from '@/lib/findings';

const secondary = { color: 'var(--color-text-secondary)' };
const muted = { color: 'var(--color-text-muted)' };

function statusColor(f: Finding): string {
  switch (f.status) {
    case 'open':
      return f.kind === 'fix' ? 'var(--color-error)' : 'var(--color-warning)';
    case 'closed':
      return 'var(--color-success)';
    case 'accepted':
      return 'var(--color-warning)';
    case 'duplicate':
      return 'var(--color-text-muted)';
  }
}

export function FindingItem({
  finding: f,
  target,
  children,
}: {
  finding: Finding;
  /** The finding this one is a duplicate of, when known. */
  target?: Finding;
  children?: ReactNode;
}) {
  const place = findingPlace(f);
  return (
    <li
      data-testid={`finding-${f.id}`}
      data-status={f.status}
      data-kind={f.kind}
      className="space-y-1 rounded-md border p-2 text-xs"
      style={{ borderColor: 'var(--color-border)' }}
    >
      <div className="flex flex-wrap items-center gap-2">
        <span className="font-mono font-semibold" style={{ color: 'var(--color-text-primary)' }}>
          {f.id}
        </span>
        <span
          className="rounded px-1.5 py-0.5 text-[10px] font-medium uppercase"
          style={{ background: 'var(--color-surface-hover)', ...secondary }}
        >
          {KIND_LABELS[f.kind]}
        </span>
        <span className="font-medium" style={{ color: statusColor(f) }}>
          {statusLabel(f, target)}
        </span>
        <span style={{ color: 'var(--color-text-primary)' }}>{f.title}</span>
        {place && (
          <span className="ml-auto font-mono" style={muted}>
            {place}
          </span>
        )}
      </div>
      {f.scenario && (
        <p className="whitespace-pre-wrap" style={secondary}>
          {f.scenario}
        </p>
      )}
      <p style={muted}>
        Raised by {byLabel(f.raisedBy)} in round {f.round}
      </p>
      {(f.history ?? []).length > 0 && (
        <ul className="space-y-0.5 border-l pl-2" style={{ borderColor: 'var(--color-border)' }}>
          {(f.history ?? []).map((n, i) => (
            <li key={i} style={secondary}>
              <span style={muted}>Round {n.round}, </span>
              {byLabel(n.by)}: <span className="font-medium">{SAID_LABELS[n.said]}</span>
              {n.text ? ` — ${n.text}` : ''}
            </li>
          ))}
        </ul>
      )}
      {children}
    </li>
  );
}

/** Findings in the order raised; empty shows `empty`. */
export function FindingsList({
  findings,
  empty,
  testId = 'findings-list',
}: {
  findings: Finding[];
  empty?: string;
  testId?: string;
}) {
  if (findings.length === 0) {
    return empty ? (
      <p className="text-xs" style={muted} data-testid={`${testId}-empty`}>
        {empty}
      </p>
    ) : null;
  }
  return (
    <ul className="space-y-2" data-testid={testId}>
      {findings.map((f) => (
        <FindingItem
          key={f.id}
          finding={f}
          target={f.duplicateOf ? findings.find((t) => t.id === f.duplicateOf) : undefined}
        />
      ))}
    </ul>
  );
}

/**
 * What the permission check refused the review runs; nothing when it refused nothing. With
 * `round`, that round's only (Human Review shows the last round's; the details, every round's).
 */
export function DenialsNote({ task, round }: { task: Task; round?: number }) {
  const groups = denialGroups(task, round);
  if (groups.length === 0) return null;
  return (
    <div className="space-y-1.5 text-xs" data-testid="review-denials">
      {groups.map((g) => (
        <div key={`${g.round}-${g.subtask}`}>
          <p style={{ color: 'var(--color-warning)' }}>{denialHeading(g)}:</p>
          <ul className="list-disc pl-5 font-mono" style={secondary}>
            {g.calls.map((c, i) => (
              <li key={i} className="break-all">
                {c}
              </li>
            ))}
          </ul>
        </div>
      ))}
    </div>
  );
}
