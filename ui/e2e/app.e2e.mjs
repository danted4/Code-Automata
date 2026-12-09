/**
 * The whole app in a browser: the built UI, a real ca-server and the mock agent. Run with
 * `yarn e2e` after `cargo build` and `yarn build`. See harness.mjs.
 */

import assert from 'node:assert/strict';
import { appendFileSync, existsSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { after, afterEach, before, test } from 'node:test';
import {
  BASE,
  PLAN,
  ab,
  card,
  cardAction,
  click,
  closeBrowser,
  closeDialog,
  createTask,
  exists,
  fill,
  js,
  makeRepo,
  makeWorkspace,
  once,
  openDetails,
  openProject,
  removeTempDirs,
  rules,
  screenshot,
  select,
  structured,
  startPreview,
  startServer,
  until,
  untilCard,
} from './harness.mjs';

let preview;
let server;

before(async () => {
  preview = await startPreview();
});

after(async () => {
  await server?.stop();
  await preview?.stop();
  closeBrowser();
  removeTempDirs();
});

afterEach(async (t) => {
  if (t.passed === false || process.env.E2E_SCREENSHOTS) screenshot(t.name);
  await server?.stop();
  server = null;
});

const inReview = (c) => c.phase === 'human_review' && c.status === 'in_review';

test('1. open a project, create a task, run it to review, mark it done', async () => {
  const repo = makeRepo();
  server = await startServer(rules(2));
  ab('open', `${BASE}/`);
  js('localStorage.clear() || true');
  ab('open', `${BASE}/`);
  await until(
    'the open-project dialog',
    () =>
      exists('open-project-modal') ||
      js(`!!document.querySelector('input[placeholder*="projects"]')`)
  );
  ab('fill', 'input[placeholder*="projects"]', repo.path);
  js(
    `Array.from(document.querySelectorAll('button')).find((b) => b.innerText.trim() === 'Open').click() || true`
  );
  await until(
    'the board',
    () => exists('kanban-column-planning') && !js(`!!document.querySelector('[role=dialog]')`)
  );

  await createTask('Greeting files', { description: 'Write two files' });
  const done = await untilCard('Greeting files', 'in review', inReview);
  assert.equal(done.badge, 'Review');

  cardAction('Greeting files', 'human_review');
  await until('the review dialog', () => exists('human-review-modal'));
  assert.match(js(`document.querySelector('[data-testid="review-checks"]').innerText`), /Passed/);
  click('review-mark-done');
  await untilCard('Greeting files', 'done', (c) => c.phase === 'done');
});

test('2. plan approval: a planning discussion with a reopen, then revise and approve', async () => {
  const repo = makeRepo();
  // The plan takes a moment, so the dialog's "Writing the plan…" can be seen.
  const slowPlan = {
    whenPrompt: '# Planning: implementation plan',
    steps: [{ sleepMs: 3000 }, structured({ plan: PLAN })],
  };
  server = await startServer(rules(1, [slowPlan]));
  await openProject(repo.path);
  await createTask('Planned', { approval: true });

  await untilCard('Planned', 'its first question', (c) => c.status === 'needs_reply');
  assert.equal(card('Planned').badge, 'Your turn');
  cardAction('Planned', 'discuss');
  await until('the discussion dialog', () => exists('discussion-question'));
  assert.ok(exists('discussion-modal') && exists('discussion-node-D-1'));
  // The reply box stays where it is while messages pile up above it.
  const replyTop = () =>
    js(
      `Math.round(document.querySelector('[data-testid="discussion-reply"]').getBoundingClientRect().top)`
    );
  // Read once the dialog's opening animation (a zoom) is over: two readings in a row agree.
  let previousTop = null;
  const topBefore = await until(
    'the dialog to settle',
    () => {
      const top = replyTop();
      const settled = top === previousTop;
      previousTop = top;
      return settled ? top : null;
    },
    (t) => t !== null
  );
  // A quick reply only fills the box; Send sends it.
  click('discussion-option-0');
  const filled = js(`document.querySelector('[data-testid="discussion-reply"]').value`);
  assert.match(filled, /recommendation: hello/);
  click('discussion-send');
  await until(
    'the reopen',
    () => js(`document.querySelector('[data-testid="discussion-node-D-1"]')?.dataset.status`),
    (s) => s === 'reopened'
  );
  assert.equal(replyTop(), topBefore, 'the reply box moved as the conversation grew');
  // A free-text reply, as a discussion.
  fill('discussion-reply', 'hello, but say why the file names matter');
  click('discussion-send');
  // After the last answer the dialog says the plan is being written, then offers it.
  await until('the plan being written', () => exists('discussion-writing-plan'));
  assert.ok(!exists('discussion-reply'), 'no reply box once the discussion is over');
  const log = js(`document.querySelector('[data-testid="discussion-log"]').innerText`);
  assert.ok(log.includes('say why the file names matter') && log.includes('Decided'), log);
  await until('the plan ready', () => exists('discussion-review-plan'));
  assert.equal(card('Planned').status, 'needs_plan_review');
  click('discussion-review-plan');
  await until('the plan', () => exists('plan-content'));
  assert.ok(!exists('discussion-modal'), 'the plan review took the dialog over');
  // The plan's diagram is drawn (Mermaid loads on first use).
  await until('the diagram', () =>
    js(`!!document.querySelector('[data-testid="mermaid-diagram"] svg')`)
  );
  click('plan-request-changes');
  fill('plan-feedback', 'Add a step');
  click('plan-send-feedback');
  await until('the revised plan', () =>
    js(
      `document.querySelector('[data-testid="plan-content"]')?.innerText.includes('REVISED') && !document.querySelector('[data-testid="plan-approve"]').disabled`
    )
  );
  click('plan-approve');
  await untilCard('Planned', 'in review', inReview);
});

test('3. pause during a dev subtask, then resume on the same one', async () => {
  const repo = makeRepo();
  const extra = [once('(dev-1)', [{ text: 'working slowly' }, { sleepMs: 60_000 }])];
  server = await startServer(rules(2, extra));
  await openProject(repo.path);
  await createTask('Pausable');
  await untilCard(
    'Pausable',
    'dev-1 running',
    (c) => c.phase === 'in_progress' && c.status === 'working'
  );
  cardAction('Pausable', 'pause');
  const paused = await untilCard('Pausable', 'paused', (c) => c.status === 'paused');
  assert.equal(paused.phase, 'in_progress');
  assert.equal(paused.action, 'resume');

  cardAction('Pausable', 'resume');
  await untilCard('Pausable', 'in review', inReview);

  openDetails('Pausable');
  click('task-detail-tab-runs');
  const states = await until(
    'the run list',
    () =>
      js(
        `Array.from(document.querySelectorAll('[data-testid^="run-state-"]')).map((e) => e.dataset.state)`
      ),
    (s) => Array.isArray(s) && s.includes('stopped')
  );
  assert.ok(states.includes('completed'), JSON.stringify(states));
  closeDialog();
});

test('4. a failing subtask shows why, and Retry reruns it', async () => {
  const repo = makeRepo();
  const extra = [once('(dev-1)', [{ result: { isError: true, text: 'compile error in file 1' } }])];
  server = await startServer(rules(1, extra));
  await openProject(repo.path);
  await createTask('Flaky');
  const failed = await untilCard('Flaky', 'failed', (c) => c.status === 'failed');
  assert.match(failed.error, /compile error in file 1/);
  assert.equal(failed.action, 'retry');
  cardAction('Flaky', 'retry');
  await untilCard('Flaky', 'in review', inReview);
});

test('5. skip a paused subtask', async () => {
  const repo = makeRepo();
  const extra = [once('(dev-1)', [{ text: 'stuck' }, { hang: true }])];
  server = await startServer(rules(2, extra));
  await openProject(repo.path);
  await createTask('Skippy');
  await untilCard(
    'Skippy',
    'dev-1 running',
    (c) => c.phase === 'in_progress' && c.status === 'working'
  );
  cardAction('Skippy', 'pause');
  await untilCard('Skippy', 'paused', (c) => c.status === 'paused');

  openDetails('Skippy');
  click('task-detail-tab-subtasks');
  await until('the skip button', () => exists('subtask-skip-dev-1'));
  click('subtask-skip-dev-1');
  click('subtask-skip-confirm');
  await until(
    'dev-1 skipped',
    () => js(`document.querySelector('[data-testid="subtask-row-dev-1"]')?.dataset.status`),
    (s) => s === 'skipped'
  );
  closeDialog();
  // With the paused subtask skipped, the task continues from the next step.
  const next = await untilCard(
    'Skippy',
    'ready to go on',
    (c) => c.action === 'resume' || c.action === 'start'
  );
  cardAction('Skippy', next.action);
  await untilCard('Skippy', 'in review', inReview);
});

test('6. failing checks start a rework round, then pass', async () => {
  // The check passes once the rework subtask has written fix.txt.
  const repo = makeRepo({ checks: [{ name: 'fixed', command: 'test -f fix.txt' }] });
  // A slow rework step, so the card can be seen in its rework round.
  const slowRework = {
    whenPrompt: '(rework-',
    steps: [
      { text: 'fixing' },
      { sleepMs: 3000 },
      { write: { path: 'fix.txt', content: 'fix' } },
      { result: { text: 'done', structured: { summary: 'fixed', handoff: 'fixed' } } },
    ],
  };
  server = await startServer(rules(1, [slowRework]));
  await openProject(repo.path);
  await createTask('Needs a fix');
  await untilCard('Needs a fix', 'reworking', (c) => c.rework === 'Reworking (1/5)');
  await untilCard('Needs a fix', 'in review', inReview);
  openDetails('Needs a fix');
  click('task-detail-tab-review');
  await until(
    'passing checks',
    () =>
      js(`document.querySelector('[data-testid="task-detail-checks-result"]')?.innerText ?? ''`),
    (s) => /pass/i.test(s)
  );
  closeDialog();
});

test('7. worktrees: orphans deleted, a task worktree only once the task is done', async () => {
  const repo = makeRepo();
  repo.git(
    'worktree',
    'add',
    '-q',
    '-b',
    'code-automata/orphan-1',
    path.join(repo.path, '.code-automata', 'worktrees', 'orphan-1')
  );
  server = await startServer(rules(1));
  await openProject(repo.path);
  await createTask('Has a worktree');
  await untilCard('Has a worktree', 'in review', inReview);
  const id = card('Has a worktree').id;

  ab('open', `${BASE}/worktrees`);
  await until(
    'both worktrees',
    () => exists(`worktree-card-${id}`) && exists('worktree-card-orphan-1')
  );
  assert.equal(exists(`worktree-delete-${id}`), false, 'a task worktree is not deletable here');
  click('worktree-delete-orphan-1');
  click('worktree-delete-confirm');
  await until('the orphan gone', () => !exists('worktree-card-orphan-1'));
  assert.equal(existsSync(path.join(repo.path, '.code-automata', 'worktrees', 'orphan-1')), false);

  // Once the task is done, its worktree can be removed; the task stays.
  ab('open', `${BASE}/`);
  await until('the start-up skeleton gone', () => !exists('boot'));
  await untilCard('Has a worktree', 'in review', inReview);
  cardAction('Has a worktree', 'human_review');
  await until('the review dialog', () => exists('human-review-modal'));
  click('review-mark-done');
  await untilCard('Has a worktree', 'done', (c) => c.phase === 'done');
  ab('open', `${BASE}/worktrees`);
  await until('the remove button', () => exists(`worktree-delete-${id}`));
  click(`worktree-delete-${id}`);
  click('worktree-delete-confirm');
  await until('the worktree gone', () => !exists(`worktree-card-${id}`));
  assert.equal(existsSync(path.join(repo.path, '.code-automata', 'worktrees', id)), false);
  ab('open', `${BASE}/`);
  await until('the start-up skeleton gone', () => !exists('boot'));
  await untilCard('Has a worktree', 'still done', (c) => c.phase === 'done');
});

test('8. settings: custom checks, a prompt template and the discussion method are saved', async () => {
  const repo = makeRepo();
  server = await startServer(rules(1));
  await openProject(repo.path);
  ab('open', `${BASE}/settings`);
  await until('the settings', () => exists('settings-checks-mode-custom'));
  click('settings-checks-mode-custom');
  await until('a check row', () => exists('settings-check-name-0'));
  fill('settings-check-name-0', 'lint');
  fill('settings-check-command-0', 'echo ok');
  fill('settings-prompt-plan', 'Write a short plan for {{title}}.');
  // The discussion's method is bundled (the grill) and can be replaced like a template.
  assert.match(
    js(`document.querySelector('[data-testid="settings-prompt-discussion"]').value`),
    /Interview the user relentlessly/
  );
  fill('settings-prompt-discussion', 'Ask about the budget first.');
  click('settings-save');
  const file = path.join(repo.path, '.code-automata', 'settings.json');
  const saved = await until(
    'settings.json',
    () => JSON.parse(readFileSync(file, 'utf8')),
    (s) => s.checks?.[0]?.name === 'lint'
  );
  assert.equal(saved.checks[0].command, 'echo ok');
  assert.equal(saved.prompts?.plan, 'Write a short plan for {{title}}.');
  assert.equal(saved.prompts?.discussion, 'Ask about the budget first.');
  assert.equal(saved.prompts?.review, undefined, 'an unchanged method is not saved');
  ab('reload');
  await until(
    'the saved values',
    () => js(`document.querySelector('[data-testid="settings-check-command-0"]')?.value`),
    (v) => v === 'echo ok'
  );
});

test('9. a task keeps running while another project is open', async () => {
  const a = makeRepo();
  const b = makeRepo();
  // Everything for the task titled "Long A" hangs, so it is still running when we come back.
  server = await startServer(
    rules(1, [{ whenPrompt: 'Long A', steps: [{ text: 'thinking' }, { hang: true }] }])
  );
  await openProject(a.path);
  await createTask('Long A');
  await untilCard('Long A', 'running', (c) => c.status === 'working');

  await openProject(b.path);
  assert.equal(card('Long A'), null, 'project B shows only its own tasks');
  await createTask('Quick B');
  await untilCard('Quick B', 'in review', inReview);

  await openProject(a.path);
  await untilCard('Long A', 'still running', (c) => c.status === 'working');
  cardAction('Long A', 'pause');
  await untilCard('Long A', 'paused', (c) => c.status === 'paused');
});

test('10. the theme can be switched and is remembered', async () => {
  const repo = makeRepo();
  server = await startServer(rules(1));
  await openProject(repo.path);
  const before = js(
    `getComputedStyle(document.documentElement).getPropertyValue('--color-background').trim()`
  );
  // The switcher is a Radix select; drive it through the store the switcher writes to.
  ab('find', 'role', 'combobox', 'click');
  await until(
    'the theme options',
    () => js(`document.querySelectorAll('[role=option]').length`),
    (n) => n >= 2
  );
  js(
    `Array.from(document.querySelectorAll('[role=option]')).find((o) => /light/i.test(o.innerText)).click() || true`
  );
  const after = await until(
    'a new background',
    () =>
      js(
        `getComputedStyle(document.documentElement).getPropertyValue('--color-background').trim()`
      ),
    (v) => v && v !== before
  );
  ab('reload');
  await until(
    'the theme kept after reload',
    () =>
      js(
        `getComputedStyle(document.documentElement).getPropertyValue('--color-background').trim()`
      ),
    (v) => v === after
  );
});

test('11. a workspace task changes two repositories and pushes each', async () => {
  const ws = makeWorkspace(['api', 'web']);
  const both = {
    whenPrompt: '(dev-1)',
    steps: [
      { write: { path: 'api/a.txt', content: 'a' } },
      { write: { path: 'web/w.txt', content: 'w' } },
      { result: { text: 'done', structured: { summary: 'wrote both', handoff: '' } } },
    ],
  };
  server = await startServer(rules(1, [both]));
  await openProject(ws.path);
  await createTask('Across repos');
  const done = await untilCard('Across repos', 'in review', inReview);
  assert.equal(
    js(
      `document.querySelector('[data-testid="task-card-${done.id}"] [data-testid="task-repos"]')?.innerText.replace(/\\s+/g, ' ').trim()`
    ),
    'api web'
  );

  cardAction('Across repos', 'human_review');
  await until('the review dialog', () => exists('human-review-modal'));
  const states = () =>
    js(
      `Array.from(document.querySelectorAll('[data-testid^="review-pr-row-"]')).map((r) => r.dataset.testid.replace('review-pr-row-', '') + ':' + r.dataset.state).join(' ')`
    );
  assert.equal(states(), 'api:create web:create');
  click('review-create-prs');
  await until('both pushed', states, (s) => s === 'api:current web:current');
  const branch = `refs/heads/code-automata/${done.id}`;
  assert.match(ws.remoteGit('api', 'ls-tree', '-r', '--name-only', branch), /a\.txt/);
  assert.match(ws.remoteGit('web', 'ls-tree', '-r', '--name-only', branch), /w\.txt/);
  assert.ok(!exists('review-create-prs'), 'nothing left to push');
});

test('12. each phase can have its own agent and model', async () => {
  const repo = makeRepo();
  server = await startServer(rules(1));
  await openProject(repo.path);
  click('new-task-button');
  await until('the agent choice', () => exists('agent-same'));
  // One agent per phase.
  js(
    `(() => { const c = document.querySelector('[data-testid="agent-same"]'); if (c.getAttribute('data-state') === 'checked') c.click(); return true; })()`
  );
  // Folded rows keep their test ids: wait for the rows to unfold.
  await until('the phase rows', () =>
    js(
      `document.querySelector('[data-testid="agent-phase-qa"]')?.closest('[data-folded]')?.getAttribute('data-folded') === 'false'`
    )
  );
  for (const phase of ['planning', 'dev', 'qa']) select(`agent-provider-${phase}`, 'mock');
  await until('the model lists', () =>
    js(`!!document.querySelector('[data-testid="agent-model-qa"] option[value="mock"]')`)
  );
  select('agent-model-dev', 'mock');
  select('agent-model-qa', '__other__');
  await until('the typed model', () => exists('agent-model-qa-other'));
  fill('agent-model-qa-other', 'mock-review');
  fill('new-task-title', 'Per phase');
  click('new-task-submit');
  await untilCard('Per phase', 'in review', inReview);
  openDetails('Per phase');
  await until('the details', () => exists('task-detail-agent'));
  assert.equal(
    js(`document.querySelector('[data-testid="task-detail-agent"]').innerText`),
    'Planning: Mock · Development: Mock · mock · QA: Mock · mock-review'
  );
});

test('13. a usage limit shows on the card, and the task resumes on its own', async () => {
  const repo = makeRepo();
  const limit = once('(dev-1)', [{ text: 'working' }, { rateLimit: { inSecs: 3 } }]);
  server = await startServer(rules(1, [limit]));
  await openProject(repo.path);
  await createTask('Limited');
  const limited = await untilCard('Limited', 'rate-limited', (c) => c.status === 'rate_limited');
  assert.equal(limited.badge, 'Rate-limited');
  assert.equal(limited.action, 'resume_now');
  assert.match(
    js(
      `document.querySelector('[data-testid="task-card-${limited.id}"] [data-testid="task-rate-limited"]').innerText`
    ),
    /^Resumes at /
  );
  await untilCard('Limited', 'in review', inReview, 30_000);
});

test('14. what an agent learns is kept on Done, and the project memory can be edited', async () => {
  const repo = makeRepo();
  const learn = {
    whenPrompt: '(dev-1)',
    steps: [
      { write: { path: 'file-1.txt', content: '1' } },
      structured({
        summary: 'wrote it',
        handoff: '',
        learnings: ['Tests need DATABASE_URL', 'This machine runs Node 24'],
      }),
    ],
  };
  server = await startServer(rules(1, [learn]));
  await openProject(repo.path);
  await createTask('Learns');
  await untilCard('Learns', 'in review', inReview);
  const file = path.join(repo.path, '.code-automata', 'memory.md');
  assert.ok(!existsSync(file), 'nothing is written before the task is done');
  // Untick the machine-specific one in Human Review, then mark the task done.
  cardAction('Learns', 'human_review');
  await until('the learnings', () => exists('review-learning-1'));
  click('review-learning-1');
  await until(
    'the untick to save',
    () => js(`document.querySelector('[data-testid="review-learnings"]')?.innerText ?? ''`),
    (t) => t.includes('1 of 2 kept')
  );
  click('review-mark-done');
  await untilCard('Learns', 'done', (c) => c.phase === 'done');
  ab('open', `${BASE}/settings`);
  await until(
    'the memory',
    () => js(`document.querySelector('[data-testid="settings-memory-text"]')?.value ?? ''`),
    (v) => v.includes('Tests need DATABASE_URL')
  );
  assert.ok(!readFileSync(file, 'utf8').includes('Node 24'));
  fill('settings-memory-text', '- by hand: Use pnpm');
  click('settings-memory-save');
  await until(
    'memory.md',
    () => readFileSync(file, 'utf8'),
    (t) => t === '- by hand: Use pnpm'
  );

  // Another task adds to the file while the user edits it: the save is refused, the text kept.
  const agentLine = (text) => {
    const now = readFileSync(file, 'utf8');
    appendFileSync(file, `${now.endsWith('\n') ? '' : '\n'}- 2026-11-28 · task-x: ${text}\n`);
  };
  const editor = () =>
    js(`document.querySelector('[data-testid="settings-memory-text"]')?.value ?? ''`);
  const added = () =>
    js(`document.querySelector('[data-testid="settings-memory-added"]')?.innerText ?? ''`);
  fill('settings-memory-text', '- mine: keep me');
  agentLine('Agent line');
  const changed = readFileSync(file, 'utf8');
  click('settings-memory-save');
  await until('the conflict notice', () => exists('settings-memory-conflict'));
  assert.equal(editor(), '- mine: keep me');
  assert.match(added(), /Agent line/);
  assert.equal(readFileSync(file, 'utf8'), changed);

  // It changes again before "Save mine over it": refused again, and the notice lists both.
  agentLine('Second line');
  click('settings-memory-overwrite');
  await until('the refreshed notice', added, (t) => t.includes('Second line'));
  assert.match(added(), /Agent line/);
  assert.ok(exists('settings-memory-conflict'));
  assert.equal(editor(), '- mine: keep me');

  click('settings-memory-overwrite');
  await until(
    'memory.md',
    () => readFileSync(file, 'utf8'),
    (t) => t.trimEnd() === '- mine: keep me'
  );
  await until('the notice to go', () => !exists('settings-memory-conflict'));
  assert.equal(editor(), '- mine: keep me');
});

test('15. MCP settings no longer allowed are reported', async () => {
  const repo = makeRepo({
    mcpServers: {
      git: {
        type: 'stdio',
        command: 'git-mcp',
        env: { SSH_AUTH_SOCK: '/secret-sock', TOKEN: 't' },
      },
      'bad.name': { type: 'stdio', command: 'x' },
    },
  });
  server = await startServer(rules(1));
  // The toast goes on its own after a few seconds: look for it before anything else.
  await openProject(repo.path, { skeleton: false });
  await until(
    'the MCP toast',
    () =>
      js(
        `Array.from(document.querySelectorAll('[data-sonner-toast]')).map((t) => t.innerText).join('\\n')`
      ),
    (t) => /MCP settings are no longer allowed/.test(t)
  );

  ab('open', `${BASE}/settings`);
  await until('the dropped notice', () => exists('settings-mcp-dropped'));
  const notice = js(`document.querySelector('[data-testid="settings-mcp-dropped"]').innerText`);
  for (const name of ['git', 'SSH_AUTH_SOCK', 'bad.name']) assert.ok(notice.includes(name), notice);
  assert.ok(!notice.includes('/secret-sock'), notice);
  assert.ok(!js(`document.body.innerText.includes('/secret-sock')`));

  // Saving, even with nothing edited, removes them from the file and clears the notice.
  click('settings-save');
  await until('the notice to go', () => !exists('settings-mcp-dropped'));
  const file = path.join(repo.path, '.code-automata', 'settings.json');
  const saved = await until(
    'settings.json',
    () => readFileSync(file, 'utf8'),
    (t) => !t.includes('SSH_AUTH_SOCK') && !t.includes('bad.name')
  );
  assert.equal(JSON.parse(saved).mcpServers?.git?.env?.TOKEN, 't');

  ab('open', `${BASE}/settings`);
  await until('the settings', () => exists('settings-save'));
  await until('the MCP section', () => js(`document.body.innerText.includes('MCP servers')`));
  assert.ok(!exists('settings-mcp-dropped'));
});

test('16. review that keeps finding the same problem waits for a decision', async () => {
  const repo = makeRepo({ reworkLimit: 1 });
  // QA reports one problem to fix and one note, then keeps ruling it still open.
  const finding = {
    kind: 'fix',
    title: 'The greeting is misspelt',
    file: 'file-1.txt',
    line: 1,
    scenario: 'file-1.txt says "helo"; it should say "hello".',
  };
  const raise = once('(qa-1)', [
    structured({
      summary: 'one problem',
      rulings: [],
      findings: [finding, { kind: 'note', title: 'Could use a newline', scenario: '' }],
    }),
  ]);
  const stillOpen = {
    whenPrompt: '(qa-1)',
    steps: [
      structured({
        summary: 'still there',
        findings: [],
        rulings: [{ id: 'F-1', status: 'open', why: 'still helo' }],
      }),
    ],
  };
  const advice = {
    whenPrompt: '(qa-review)',
    steps: [
      structured({
        summary: 'reviewed',
        findings: [],
        // It rules on every open finding (in the first round there are none yet).
        rulings: [{ id: 'F-1', status: 'open', why: 'still helo' }],
        recommendation: 'Accept it: a typo in a fixture.',
      }),
    ],
  };
  server = await startServer(rules(1, [raise, stillOpen, advice]));
  await openProject(repo.path);
  await createTask('Keeps failing');
  await untilCard('Keeps failing', 'a decision', (c) => c.status === 'needs_decision', 90_000);
  const c = card('Keeps failing');
  assert.equal(c.phase, 'ai_review');
  assert.equal(c.action, 'decide');
  assert.ok(exists('task-needs-you'));

  cardAction('Keeps failing', 'decide');
  await until('the decision dialog', () => exists('decision-modal'));
  const text = js(`document.querySelector('[data-testid="decision-modal"]').innerText`);
  assert.ok(/fixed none/.test(text), text);
  assert.ok(text.includes('The greeting is misspelt'), text);
  assert.ok(text.includes('Accept it: a typo in a fixture.'), text);

  click('decision-accept-F-1');
  fill('decision-accept-note-F-1', 'fixture only');
  click('decision-round');
  await untilCard('Keeps failing', 'in review', (c) => c.phase === 'human_review');
  cardAction('Keeps failing', 'human_review');
  await until('the findings left', () => exists('review-findings-list'));
  const review = js(`document.querySelector('[data-testid="review-findings"]').innerText`);
  assert.ok(review.includes('Accepted') && review.includes('fixture only'), review);
  closeDialog();
});

test('17. a plan diagram that does not draw is fixed in place', async () => {
  const repo = makeRepo();
  const broken =
    '# Plan\n\n## Overview\nWrite it.\n\n```mermaid\nflowchart LR\n  A(one (old)) --> B\n```\n\n## Implementation Steps\n1. one.txt';
  const planned = {
    whenPrompt: '# Planning: implementation plan',
    steps: [structured({ plan: broken })],
  };
  const fix = {
    whenPrompt: '# Planning: fix diagrams',
    steps: [
      { sleepMs: 800 },
      structured({ diagrams: [{ index: 0, code: 'flowchart LR\n  A["one (old)"] --> B' }] }),
    ],
  };
  server = await startServer(rules(1, [planned, fix]));
  await openProject(repo.path);
  await createTask('Drawn', { approval: true });
  await untilCard('Drawn', 'its first question', (c) => c.status === 'needs_reply');
  cardAction('Drawn', 'discuss');
  await until('the discussion dialog', () => exists('discussion-skip'));
  click('discussion-skip');
  await until('the dialog to close', () => !exists('discussion-modal'));
  await untilCard('Drawn', 'plan ready', (c) => c.status === 'needs_plan_review');
  cardAction('Drawn', 'review_plan');
  await until('the plan', () => exists('plan-content'));
  // Shown as code while the fix runs, then drawn.
  await until('the fallback', () => exists('mermaid-fallback'));
  await until('the fixed diagram', () =>
    js(`!!document.querySelector('[data-testid="mermaid-diagram"] svg')`)
  );
  assert.ok(!js(`document.querySelector('[data-testid="plan-approve"]').disabled`));
  closeDialog();
});

test('18. a run that loses its login waits for the user, then goes on after Resume', async () => {
  const repo = makeRepo();
  const out = once('(dev-1)', [{ text: 'working' }, { loggedOut: {} }]);
  server = await startServer(rules(1, [out]));
  await openProject(repo.path);
  await createTask('Signed out');
  const halted = await untilCard('Signed out', 'logged out', (c) => c.status === 'logged_out');
  assert.equal(halted.badge, 'Logged out');
  // The mock CLI checks logged in, so the card offers Resume once the board has checked it.
  await untilCard('Signed out', 'Resume offered', (c) => c.action === 'resume');
  assert.match(
    js(
      `document.querySelector('[data-testid="task-card-${halted.id}"] [data-testid="task-logged-out"]').innerText`
    ),
    /checks logged in now/
  );
  cardAction('Signed out', 'resume');
  await untilCard('Signed out', 'in review', inReview, 30_000);
});
