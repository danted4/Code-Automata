# Changelog

All notable changes to Code-Automata are documented here.

---

## 3.4.1

Tidier dialogs and Settings, a start-up placeholder the shape of the board, and on macOS 26 the clean-up after a run stops everything it should. If you have an earlier 3.x installed, it offers this update when it starts, unless you turned off checking for updates at launch; then use Settings → Check for updates.

### Changed

- **"Agents on this machine" starts folded** in the task dialogs, a box whose header shows a tick or a warning for each CLI (its name and state in the tooltip) and how many are ready; a click opens the tiles, and the header then keeps only the count. It opens on its own when no CLI is ready, since the tiles say what to do, and when you start a login from a phase row, since its tile shows the command and the progress; it never folds on its own. With no CLI installed at all, the new-task dialog shows only the tiles and a line saying so: no phase rows with nothing to choose. The edit dialog keeps the task's rows, greyed out, so you still see which agents it uses. Settings' Agent CLIs section still shows the tiles.
- **The MCP server fields line up.** Every field has its label above it, the name, kind and remove button share one row at one height, the command (often a long path) has a row of its own, and the arguments and variables sit side by side below it.

### Fixed

- **On macOS 26, part of what a run left running kept running.** When a run ends, the app stops what the agent started and left behind (a dev server it detached), recognising it by the run's marker in its environment. macOS 26 hides the environment of Apple's own programs (`sh`, `sleep` and the like), so those were never found, even when the dev server that started them was. They are now stopped with the process that started them. The run's log also no longer calls a process stopped when it could not be checked again.
- **The start-up placeholder's columns were short boxes**, unlike the board's, which run the full height of the window. They now do too, so the board fades in over the same shape.

---

## 3.4.0

One place to choose a task's agents, logging a CLI in from the app, a task that waits for you when a CLI's login runs out, and agents you can change while a task is stopped. If you have an earlier 3.x installed, it offers this update when it starts.

### Added

- **One agent picker.** The task dialogs show "Agents on this machine" first: a compact tile per CLI with whether it is ready and the file the app runs; its version and login, or what to fix, are in the tooltip of "Ready" or "Not installed", with the buttons to fix it below. Below it, one row per phase (Planning, Development, QA review) picks a CLI, a model and an effort. "Use the same agent for planning, development and QA" folds the three rows into one; unticking brings your per-phase choices back. A row's list shows the ready CLIs first, then installed ones that are not ready and why; a CLI that is not installed is chosen from its tile. Settings' Agent CLIs section shows the same tiles.
- **Log in from the app.** A CLI that is not logged in has a Log in button, on its tile and on any row that uses it. It opens your terminal (the one chosen in Settings) running that CLI's own login (`claude auth login`, `codex login`, `agent login`, `amp login`, or `gemini`), from the same file the agents run; the window stays open when it ends. Coming back to the app checks that CLI again, and there is a Check again button. In a plain browser the command is shown to copy.
- **A task waits when its CLI's login runs out.** A run that ends because the CLI is not logged in (or its login expired) no longer fails: the card says "Logged out" with the CLI's own words, you get a notification, and its button is Log in while the CLI says it is not logged in, else Resume; the task's details always offer both. Resume checks first and says so if the CLI is still logged out; a development step then continues its session where it stopped, any other step runs again. A task that runs on its own API key still fails when the key is refused, with the CLI's words, since logging in would not fix it.

### Changed

- **Change a task's agents while it is stopped, or while another phase works.** Only the agent of the step that is working right now is locked (its row shows a lock). You can change QA's agent while development runs, and a paused, interrupted, failed, rate-limited or logged-out step takes the new agent when it resumes: on another CLI it starts fresh, with development's work so far handed over; a new model on the same CLI keeps the session, except on Amp, whose thread keeps the model it began with, so it starts a fresh one. A logged-out or rate-limited step moved to another CLI goes on at once.

### Fixed

- **"Open in terminal" closed at once on Windows without Windows Terminal** (or with PowerShell chosen in Settings): the PowerShell window it opened had no input and exited. It now stays open.
- **The Edit and Pause buttons in a task's details jumped** whenever the activity beside them changed ("Sharing limits", "Adding the run state", …). The activity now has a row of its own, and a long one is cut short with the whole text in its tooltip.
- **"Change the task's agents" could not be followed.** A step that failed because its model was not available suggested changing the agents, but the task refused any change until the step was retried.

---

## 3.3.8

Effort control for every agent that has one, a start without the white flash, and fixes for what the first real outside task turned up: cost counted again, findings raised twice, QA files left in /tmp, refused tool calls nobody saw, and dev servers left running. If you have an earlier 3.x installed, it offers this update when it starts.

### Added

- **Effort, per phase.** Claude Code now takes an effort (low, medium, high, xhigh, max), and Codex's reasoning effort and Amp's mode are a choice instead of a text box, each with "Default" and "Other…". New tasks start at high in every phase; xhigh and max are there, never the default. Cursor's effort is part of its model (a note says so), and Gemini takes none. Each run's log shows the model and effort it ran with. A Claude Code too old for the effort option says so and what to do, instead of only stopping.
- **A start without the white flash.** The window opens in your theme's colors, and until the board is ready it shows a skeleton of it in your theme, the sidebar as you left it, with a lightning bolt where the logo sits. The board fades in over it as soon as its tasks are there; nothing waits longer than it has to.
- **The discussion after your last answer.** The dialog now says "Writing the plan…" while the plan is written, then offers "Review the plan" as a button, which opens it in the same place. If the plan step stops (paused, failed, at a usage limit), the dialog says why and offers the card's button right there.
- **The progress bars show what is running.** On a card, the subtask being worked on is a pulsing slice of the Development or QA bar, and the count beside it pulses too, so a review that has just started no longer looks idle. A run that stopped part-way shows its slice still.

### Fixed

- **A resumed planning session counted its cost again on every turn.** One task showed $58 for about $11. Each run now adds only what it cost itself, and its log shows that beside the session's total.
- **Review raised again what it had already settled.** The final review now sees the findings already closed or accepted and does not raise them again; it reopens a closed one if the problem is back, and closes another reviewer's repeat with the finding it repeats. Development gets what a repeat saw along with the finding it joined.
- **Review agents left large files in /tmp** (a 635 MB browser install, throwaway scripts). They now keep them in their run's own folder, which goes when the run ends, and install browsers in the test tool's own cache.
- **Tool calls the permission check refused went unseen.** Each Claude Code run's log lists them, and those refused to a review show beside the findings in the details (every round) and in Human Review (the last round), so a review that could not try something says why.
- **A dev server started by an agent kept running after the task** (on macOS and Linux). Agents are now told to stop the servers and watchers they start, and whatever a run still leaves running in the task's worktree is stopped when it ends, even when the run was paused or cut off (after a crash, when the project next opens), and the log names it. Shared helpers such as build caches, Gradle daemons, ssh connections and your browser are left alone.

---

## 3.3.7

A sidebar that closes to a rail of icons, the author beside the name, and messages that no longer push the board down. If you have an earlier 3.x installed, it offers this update when it starts.

### Added

- **Close the sidebar.** A small tab halfway down its right edge closes it to a thin rail of icons (each named when you hover it) and opens it again; the app remembers which. Closed, it gives the board about 200px more, so Done needs less scrolling sideways. The tab takes New Task's color, dimmed.
- **"by danted4" beside the version.** The sidebar now opens with the app's icon, **Code-Automata**, then "v3.3.7 · by danted4" and the tagline. The version opens its release on GitHub, "danted4" the author's GitHub profile. While the sidebar is closed, the same line sits at the top left of every page, across from GitHub and Discord; it fades in once the sidebar has closed.

### Changed

- **Messages are toasts at the bottom right**, instead of a strip above the board or the worktree list that pushed everything down: connecting to the server, the server refusing the project, tasks that cannot be loaded, task files that cannot be read (with their Delete buttons), and a failed reload of the worktrees. Connecting shows only if it takes more than a moment.
- **Toasts go on their own unless something stays broken.** Most stay 6 seconds (they stayed 4) and connecting 8; a refused project, tasks that cannot be loaded and task files that cannot be read stay until fixed. Every toast has a close button.

---

## 3.3.6

Clicking a link opens it in your browser. If you have an earlier 3.x installed, it offers this update when it starts.

### Fixed

- **Clicking a link did nothing in the app.** The GitHub and Discord links at the top right, a pull request's link in Human Review and links in a plan opened only through the right-click menu's "Open Link"; a plain click was swallowed. A click now opens them in your default browser.

---

## 3.3.5

Where to report a problem or talk about the app. If you have an earlier 3.x installed, it offers this update when it starts.

### Added

- **GitHub and Discord links** at the top right of every page. GitHub opens the issues page, to report a problem; Discord opens an invite to the danted4 server, to talk about it. Both open in your browser.

---

## 3.3.4

Dropdowns and other system-drawn controls follow the theme. If you have an earlier 3.x installed, it offers this update when it starts.

### Fixed

- **Dropdowns were unreadable on Windows.** The model, agent, MCP server kind and terminal dropdowns opened as a white list with white text, so only the selected option showed. They now draw in the theme's colors, and so does their list.
- **Controls the system draws now know the theme is dark**: checkboxes, scrollbars and the corner where two meet, a text box's resize grip, and autofill. The page now tells the webview whether each theme is light or dark.
- **The window's title bar follows the theme** instead of the system's light or dark setting (Windows showed a light title bar over a dark theme).
- **Buttons and focus rings that kept a light-theme look**: a few buttons ("Use this file", "Replan") were dark navy on the dark theme and nearly invisible; a focused text box showed a blue ring around a white gap; hovering a plain icon button turned it near-white. They take the theme's colors now.

---

## 3.3.3

Planning that really grills you, and checks that stop instead of looping. If you have an earlier 3.x installed, it offers this update when it starts.

### Changed

- **The planning discussion follows the real grill.** Every planning agent, whatever its CLI, now gets the full grill method built into the app (adapted from Matt Pocock's MIT-licensed grill-me skill, with the detour checkpoint and the "after the grill" check). It asks relentlessly, challenges assumptions, summarizes which branches are settled, and does not stop while a branch is open. Every turn gets the method, not only the first. Nothing is installed into your own skill folders.
- **One planner from the first question to the subtasks.** The plan, its revisions and the subtasks now continue the discussion's own session, so the agent that asked the questions writes the plan with everything it found in the code. When that session cannot be continued (another CLI, or it expired), the plan gets the conversation itself. Before writing the plan, the planner explores the code again for branches the discussion never reached.
- **The engine's code review follows a review method**: it lists candidate problems, then confirms each before raising it.
- **Both methods can be replaced** in Settings → Prompt templates ("Discussion method" and "Review method"), like the plan and subtask templates.
- **Checks use the Node version your project asks for.** An `.nvmrc`, `.node-version` or `volta.node` naming an installed nvm or fnm version puts it first on the checks' and the agents' PATH, and each check's output says which Node ran. A version that is not installed is reported, and the checks run anyway.
- **Yarn 2 and later install with `--immutable`**, not Yarn 1's `--frozen-lockfile`.

### Fixed

- **Checks that cannot pass no longer use up every rework round.** A check that could not run at all (a program or Node version missing) stops for you at once, and "Run the checks again" retries it without a rework. Checks that fail exactly the same way after a round to fix them stop for you too, instead of looping to the limit. A rework for failing checks now tells development how the engine ran them, so a pass on its own machine points to the environment, not the code.

### Upgrading

- Task files gain two decision reasons and three optional fields. A task stopped with one of the new reasons, or holding one of the fields, cannot be read by 3.3.2.
- A settings file with a custom discussion or review method cannot be read by 3.3.2.

---

## 3.3.2

Small fixes for finding agent CLIs, and workspace instructions and skills reach every agent. If you have an earlier 3.x installed, it offers this update when it starts.

### Changed

- **A CLI found only under another Node version is no longer run without asking.** An install left behind under an older nvm or fnm version used to be picked up and run to check it, which a security tool on one machine flagged. Now Settings and the task dialogs show "Found under Node v22.19.0, not on your PATH" with its path and a **Use it** button. Nothing runs it until you choose it. **If your agents worked through such a copy before, they stop after this update until you click Use it once** (Settings → Agent CLIs, or in the new-task dialog).
- **Workspace instructions and skills reach every agent.** In a workspace, the prompts say to read the workspace's own `CLAUDE.md`, `AGENTS.md` or `GEMINI.md` first, then each repository's. They also list the skills kept at the workspace's root and at each repository's root (`.claude/skills`, `.agents/skills`, `.cursor/skills`, `.codex/skills`, `.gemini/skills`), each with its description, whichever agent they were written for. No CLI finds these from a workspace task's folder on its own.

### Fixed

- **A missing CLI's note no longer starts with "invalid task:"**, in Settings or as a run's error.
- **"Could not read the login state" says why it may have happened**: when the CLI does not even answer `--version`, it may be damaged, or a security tool may have blocked or removed part of it.
- **A dialog's scrollbar no longer covers its content.** It sits in the dialog's margin (New Task, Edit Task, task details, plan review, Human Review, the review decision, the discussion's decisions). A body that fits keeps the header's edge.

---

## 3.3.1

The planning discussion opens in a dialog, like the plan review. If you have an earlier 3.x installed, it offers this update when it starts.

### Changed

- **The discussion is a dialog, not a page.** "Continue discussion" (or a click on the card) opens it over the board, like "Review plan". The question, its quick replies, the reply box and Send (centred beside the box) stay at the bottom. The conversation starts just above them and grows upwards, so each new message lands just above the reply box. Once it fills the dialog, only the conversation scrolls. The decisions stay on the right (below the conversation's width on a narrow window, they are left out). Opening it puts the cursor in the reply box. An answered question stays in the conversation under the planner's message; the open one shows only above the reply box. "Skip to plan" closes the dialog, and "Review the plan" at the end of the discussion opens the plan review.
- **No toast for what is already on screen**: while a task's discussion, plan review, review decision or Human Review is open, that task's "waiting for you" toast for the same thing is not shown.

### Fixed

- **A switch that is on keeps the same gap on the right as it has on the left when off.** The knob used to touch the right edge.
- **A decision's id no longer wraps** onto two lines in the decision list.
- **The demo script answers the engine's own review step**, so a recording runs to the end.

---

## 3.3.0

Planning as a discussion, review rounds that stop for you, and diagrams in plans. If you have an earlier 3.x installed, it offers this update when it starts.

### New

- **Planning is a discussion.** With "Require plan approval", the planner no longer asks a batch of questions. It asks one at a time in the task's discussion, each with its recommendation and why, after reading the code. You answer in your own words: the options only fill in the reply box, so you can add to them or ask something back. A side question gets a full answer, then the planner checks whether you are done with it. When an answer conflicts with an earlier decision, the planner reopens that decision. The decisions build up as a tree beside the conversation, and a decided one can be revisited. "Skip to plan" writes the plan from what is decided so far. The card says "Your turn" while it waits for you.
- **Before writing the plan, the planner checks for decisions the discussion missed**, and if the plan needs them, takes them back to the discussion (once).
- **Plans can have diagrams.** Mermaid diagrams in a plan or a discussion turn are drawn in the app, in the theme's colours. A diagram that does not draw is fixed by the planner on its own (once per diagram) while you read the rest of the plan.
- **The engine reviews every task's whole change itself**, after the planner's QA checks: a cold read of the diff against the task description, which does not depend on what the plan thought to check.
- **Findings are tracked across rounds.** Each one has a kind (to fix, for you, or a note), the file and line, and the failure the reviewer confirmed. Development answers each finding (fixed, or disputed with a reason), the next round rules on it, and the task details show every finding's history.
- **Review stops for you instead of looping.** After 5 rework rounds (the setting's new default), or as soon as a round fixes none of the findings it was sent, the task waits in AI Review with "Needs you". You choose: one more round (accepting some findings as they are, with a note), replan, delete, or accept everything as it is. Accepted findings go into the pull request description.
- **What agents learn waits for you.** Learnings are kept with the task until it is done: Human Review lists them, ticked, and you untick anything wrong or only about your machine. Marking the task done writes the ticked ones to the project memory. At most three per run, and five per task (the newest are kept).
- **Notifications.** When a task starts waiting for you (a question, a plan, a decision, a review), the app says so, and the desktop app notifies you when its window is not in front.
- **What a task has cost so far** is shown in the discussion (planning) and in the review decision (development and review), where the CLI reports it (Claude Code).

### Changed

- **Development works by stricter rules**: it edits with the CLI's own tools, keeps scratch files in a folder of its own that is removed after the run, proves a bug fix's test fails on the old code, and lists what it could not try for QA to try first. A fix and its tests are one subtask, and there is no subtask that only runs the checks.
- **QA checks against the task description, not only the plan**, tries things another way before saying they cannot be tried, and may make throwaway edits to prove a point (they are discarded).
- **Checks are found in subfolders too**: a folder such as `ui/` with its own `package.json` gets its install, typecheck, build, lint and test scripts, and Rust projects run `cargo test`. A check that runs past its time limit stops for you instead of sending development to fix it.
- **Review costs more by default, to catch more**: one more QA run per round (the engine's review), and up to 5 automatic rework rounds where 3.2 had 2. Settings → Rework rounds sets the limit.
- **Checkpoint commits have short subjects** (`code-automata: <subtask>`, 72 characters at most) with the summary below.
- **Task files are version 4.** Older task files are read as before (3.2's questions become decisions, its QA findings become tracked findings) and rewritten on their next change; 3.2 cannot read a task once 3.3 has changed it. Project settings are version 2; a rework limit of 2 saved by 3.2 (its default) becomes the new default of 5. 3.2 cannot read a project's settings once 3.3 has saved them.

### Known limits

- **Only Claude Code has given 3.3's new answers live** (one run through the engine, with Sonnet): discussion turns that resumed their session, the plan, the subtasks, a development answer and two QA answers in the new formats. That run raised no finding to fix, so a second round (QA's rulings on earlier findings, development's answers to them) has had no live run. Codex, Gemini, Cursor and Amp have not given the new answers live; they are checked against the same schemas. The diagram fix has had no live run.
- **Diagrams and the theme switch were tried in a browser, not in the app's own window.**
- **Notifications are untried in the packaged app**, and macOS may not show them for an app that is not code-signed.
- The diagram fix runs on its own when the page cannot draw a diagram: it is the one agent run you do not start with a button.

---

## 3.2.1

Fixes for problems found after 3.2.0. If you have 3.2.0 installed, it offers this update when it starts.

### Fixed

- **The update progress panel no longer goes backwards.** If the app's page reloaded while an update was downloading or installing, the panel could briefly show an older step ("Downloading" after "Installing"). It now always shows the newest step.
- **Nothing behind the update progress panel can be reached.** A dialog or toast that was already open when the panel appeared could still be reached with Tab, and Escape closed it (losing what was typed). Everything behind the panel is now blocked, including anything that opens while it shows.
- **The project memory editor keeps your text.** If an agent added to the project memory while you were editing it, Save was refused and your unsaved text was replaced by the file. Your text is now kept, a notice says the file changed meanwhile and lists the lines that were added, and you choose "Reload the file" or "Save mine over it".
- **MCP servers are no longer left out silently.** When a saved MCP server, or one of its variables, is no longer allowed, Settings → MCP servers for agents shows which one was left out and why (never a variable's value), and a notice appears when the project opens. Saving the settings removes them from the file.
- **An MCP clash no longer drops an unrelated server.** When two saved servers gave one variable different values, the server that sorted last was left out, even if it was not one of the two, and saving the settings deleted it. Now the later of the two is left out. A variable key that is not a name (for example a value typed into the name) is no longer shown whole.

---

## 3.2.0

Rate limits, Codex, an agent per phase, and project memory. If you have an earlier 3.x installed, it offers this update when it starts.

### New

- **A usage limit no longer fails your tasks.** When Claude Code, Codex, Cursor, Amp or Gemini stops because your subscription's limit was reached, the task shows "Rate-limited" and "Resumes at 15:42", and starts again on its own once the limit resets (also after a restart, when its project is open). Other tasks on the same CLI wait instead of failing one after another; tasks on other CLIs go on. An Opus or Sonnet limit holds back only tasks on that model. When the CLI does not say when the limit resets, the task tries again after 30 minutes ("Retrying at …"). "Resume now" tries straight away; you can also move the task to another CLI or model.
- **Codex** (OpenAI's CLI) can run tasks: planning in its read-only sandbox, development and QA with full access, its reasoning effort as the mode, answers checked against the task's schema.
- **Gemini (experimental)**: Google's Gemini CLI can run tasks too. See the known limits.
- **An agent per phase.** The new-task dialog picks the agent for planning, development and QA separately, each a CLI and a model, or one for all three ("Use the same agent…"). Models come from each CLI's own list where it has one (Cursor, Gemini, Codex), else the app's, plus "Default" and "Other…". New tasks start from your last choice; with Claude Code the first time, **Fable 5.2 plans and reviews and Opus 5.5 develops**. To change that, untick or edit the models in the dialog (or the task's Edit, also while it is rate-limited). The task details show each phase's agent.
- **Project memory.** Agents report lasting facts about a project (a build quirk, a convention, a pitfall); they are kept in `.code-automata/memory.md` and given to every later task. Settings → Project memory shows it, lets you edit or prune it, and turns it off.
- **MCP servers for agents.** Settings → MCP servers for agents lists the only MCP servers agents may use, per project (none by default; your own servers stay out). Import copies one you already set up for Claude Code, Codex, Gemini or in the project's `.mcp.json`. Development and QA runs get them; planning runs do not.
- **Open in terminal** next to Open in editor (Human Review, task details, Worktrees). Choose the terminal app in Settings.
- **CLIs installed with npm under another node version** (nvm, fnm) are found, and run on the node they were installed with.

### Changed

- **The planner decides how many subtasks a task needs.** The suggested counts are a guide, and there is no upper limit (it was 25).
- **A failed run names the model it used** when the agent's own message does not, so a model your login cannot use is easy to spot and change.
- **Task files are version 3** (an agent per phase). Older task files are read as before and rewritten on their next change; 3.1 cannot read a task once 3.2 has changed it.
- Amp's error messages now reach the card (they were dropped).

### Known limits

- **Codex has not run live here** (no ChatGPT plan to test with): it is built from Codex's own source and tested on its event format. If a Codex run fails in a way the card does not explain, the run log has its output. The commands a Codex agent runs can see the variables you give a stdio MCP server (Codex has no other way to pass them).
- **Gemini CLI's "Sign in with Google" no longer works for individuals** (Google moved them to its Antigravity products). Gemini CLI now needs a Gemini API key, Vertex AI or a company Code Assist plan. Runs from the app remove `GEMINI_API_KEY` and `GOOGLE_API_KEY` (as they do every CLI's API key, so subscriptions are used), so from the app it works with Vertex AI or a company plan. It has had no live run, hence "experimental".
- **A real usage limit has not been hit while testing**: detection follows each CLI's documented and source messages and is tested on recorded shapes. A Claude limit worded unlike any known message is shown as a failed run (Resume works as usual). A reset more than eight days ahead (a monthly credit date) is treated as unknown and retried every 30 minutes.
- **Cursor and Amp keep their own MCP settings**; the per-project list applies to Claude Code, Codex and Gemini.
- **Open in terminal was tried on macOS only**; on Windows and Linux it is untested. Codex or Gemini installed only as npm `.cmd` shims on Windows are untested too.
- A repository opened on its own and inside a workspace keeps two separate project memories.

---

## 3.1.2

Faster, smoother updates and a new logo. If you have an earlier 3.x installed, it offers this update when it starts.

### New

- **A new logo**: the same idea, an "A" drawn as a state machine, redrawn as vector art, with the start and the finished step in amber.
- **Settings shows "Checking for updates…"** while the app looks for a new version, including the check a few seconds after launch.

### Fixed

- **An update check or download no longer stalls for over a minute on a network where one of GitHub's download servers does not answer.** Each address now gets a few seconds before the next is tried (it used to wait for the system's TCP timeout, about 75 s on macOS), a transfer that stops receiving gives up after 30 s, and a failed download is tried again up to twice.
- **On macOS the updated app keeps its Dock icon.** The restart after an update used to start the new version while the old one was still running, so the Dock showed it as a second icon. The new version now starts once the old one has quit, as if you clicked its icon. The fix is in 3.1.2, so the restart *into* 3.1.2 may still show the second icon once.
- **The update panel's bar** bounces from side to side while the download is starting (0%), then shows the progress once it moves.
- Releases are titled with the plain version ("3.1.2").

### Known limits

- **The new restart was tested with a separate test build** (its own name, a local update server, pinned in the Dock), not yet on a real install: the first real one is the update after 3.1.2. If the app does not come back after an update, start it again; `relaunch.log` in its log folder says what the restart did.
- **The retries were not tried against a real failing network.** The connect timeout was measured against GitHub's real download servers (one address dead: 75 s before, under 3 s with it); a dropped download and a server error were not reproduced.

---

## 3.1.1

Update progress. If you have 3.1.0 or 3.0.1 installed, it offers this update when it starts.

### New

- **Updates show their progress.** After "Install and restart" the app shows the download (a bar and "6.5 MB of 15 MB"), then that it is installing, until it restarts. Before, nothing showed while the update downloaded, which can take a minute. The bar comes with 3.1.1, so the update *to* 3.1.1 still downloads without it.

### Fixed

- Two tests that failed now and then on Linux (a fake CLI run while another test thread was starting a process, and the server's output pipe closed too early). No change to the app.

### Known limits

- **The progress panel has not been through a real update yet**: its parts are tested, but the first real download that shows it is the update after 3.1.1. If it ever stays up without the app restarting, quit the app (Cmd-Q / Alt-F4) and start it again; the update is offered again.

---

## 3.1.0

Workspaces: one task across several repositories. If you have 3.0.1 installed, it offers this update when it starts.

### New

- **Workspaces: one task across several repositories.** Open a folder that is not a git repository itself but whose every folder is one (hidden folders are ignored), for example `~/work` holding `api/`, `web/` and `infra/`. Each task gets a worktree of every repository; the planner decides which ones the work touches and the card shows them. Each repository that changes is checked in its own worktree and gets its own pull request: Human Review lists one row per repository, "Create pull requests" goes through them all, keeps the ones that worked if another fails, and "Retry failed" finishes the rest. On GitHub each pull request lists the others.
- **Agents in a workspace are told the layout**: which repositories there are, the `CLAUDE.md`, `AGENTS.md` and `.cursor/rules` of each and of the workspace folder, and that only files inside a repository are kept. Files an agent leaves directly in the task folder are removed after the run, and the run log says so.
- **Changes tab** in the task details: the files the task changed in each repository, with lines added and removed.
- **Settings per repository** in a workspace: check commands (else the repository's own saved commands from opening it alone, else detected; the page shows which) and how its pull requests are opened.
- **Updates**: Settings → App updates can turn off the check at launch, and "Check for updates" looks now (it also offers a version that failed to install before).

### Changed

- **A folder inside a repository is no longer opened as that repository.** Open the repository's root (or the workspace folder). A folder is checked every time it is opened: if a workspace gains a folder that is not a repository, it is refused until the folder is moved out or made a repository; its tasks stay safe on disk.
- **Task files move to a new format** (schema 2). 3.1 reads 3.0 task files and rewrites each the next time the task changes; after that, 3.0 can no longer show that task. The in-app updater never goes back to 3.0, so this only matters if you reinstall 3.0 by hand.
- A repository without an `origin` remote is reported as such in Human Review ("No remote: the changes are on code-automata/…"), not as an error.
- After a replan, resuming or skipping a halted subtask only undoes that run's own work, never the earlier plan's commits.

### Known limits

- **"Check for updates" has not been tried against a real release yet**; it will be from 3.1.0 onward. The check at launch works as in 3.0.1.
- **GitLab** is still untested against a real GitLab, and SSH host aliases have not been resolved end to end (as in 3.0.1).

---

## 3.0.1

Fixes from the first feedback on 3.0.0. If you have 3.0.0 installed, it offers this update when it starts.

### Fixed

- **Agent CLIs installed outside your shell's PATH are found.** Each agent is looked for in its own install folder (for Claude Code, `~/.local/bin` from `claude install`) before the PATH, so an old npm copy left behind under nvm no longer hides the native install; the older `~/.claude/local` install, reached through a shell alias, is found after the PATH. When nothing is found, or the login state of the copy found cannot be read, you can choose the file yourself, right in the agent picker or under Settings → Agent CLIs on this computer. The choice is kept for the computer and applies to every project.
- **Pull requests on GitLab and other hosts.** GitLab (gitlab.com and self-hosted, 11.10 or later) merge requests are opened by git itself with push options; no CLI is needed. Any other host gets the branch pushed, and the link the host prints for opening a pull request is kept on the task. The host is detected from `origin`, or set under Settings → Pull requests. GitHub still uses the GitHub CLI, which is now needed only for GitHub.
- The agent picker says how each CLI was found (install folder, PATH or chosen by you), and a copy too old to report its login is named with its path and version.
- A GitHub remote behind an SSH host alias (`git@github-work:org/repo.git`, for a second account) is recognised as GitHub.

### Known limits

- **GitLab has not been tried against a real GitLab.** That covers opening a merge request, updating it after rework, reopening after it was closed, and older versions that ignore push options. It is tested only against a local remote that answers like GitLab. If no merge request appears, the branch is still pushed: choose Settings → Pull requests → Other and open it on GitLab.
- **Resolving an SSH host alias** (with `ssh -G`) is unit-tested but has not run end to end.
- **This is the first release delivered by the in-app updater** (3.0.0 → 3.0.1). If the update fails, download the installer from this page.

---

## 3.0.0

A rewrite. The Electron + Next.js app is replaced by a Rust core and a Tauri desktop app, and runs that stop halfway now continue where they left off.

### What changes for you

- **Small, native installers.** One macOS DMG for Apple Silicon and Intel (about 14 MB, was 210 MB per architecture), a Windows installer of about 5 MB that needs no admin rights, and an AppImage and a deb for Linux. Node.js is no longer needed. Idle memory is about 230 MB, was about 560 MB.
- **Runs survive closing the app, a crash or Pause.** Every task's position is on disk. Resume continues the same subtask with the agent's own session and its partial work; finished subtasks never run again.
- **A deterministic workflow.** Planning (questions, plan, approval), one agent run per subtask with a checkpoint commit and a handoff note for the next, automated checks, then read-only QA reviewers. A failing check or QA verdict starts a rework round, shown as "Reworking (n/2)", up to two rounds.
- **Pull requests.** Checkpoints are squashed into one commit and pushed. After a rework, Human Review offers "Update pull request" and says when the PR is up to date.
- **Worktrees.** One git worktree per task, as before. A done task's worktree can be removed to free space; reopening the task brings it back.
- **Updates.** The app checks for a new stable release once at launch and asks before installing it.
- **Agents.** Claude Code, Cursor's agent CLI and Amp. Your own hooks and connectors in Claude Code do not reach task agents.
- **License:** MIT (was AGPL-3.0-or-later).

### Things to know

- 3.0 does not read task data from 2.x.
- The installers are not code-signed: macOS asks you to allow the app once in System Settings → Privacy & Security, Windows SmartScreen asks once ("More info" → "Run anyway").
- Git hooks in your repository run as git normally runs them, including on the agents' checkpoint commits and the pull request push, with your login shell's PATH.

---

## 2.2.4

### Improvements

- **Curved icon everywhere (squircle)** — The app now uses the same curved-radius icon on all platforms. `build-dock-icon.js` generates `code-automata-dock.png` and `code-automata-dock-light.png` from the main icon (~22% rounded corners and zoom). This icon is used for the macOS app bundle (Finder, dock), dock/menu bar at runtime, Windows `.ico`, Linux PNGs, and fallback; the square icon is only an intermediate build step.
- **Next.js standalone build** — `prepare-build.js` flattens nested `.next/standalone` when Next.js outputs a duplicated structure, so the packaged app always finds `server.js` in the expected location.
- **Node.js 18+ for packaged app** — Main process prefers Node 18+ (required for Next.js 15), with nvm-aware ordering (newest first) and fallback to any installed version. Resolves correct binary when multiple Node versions exist.
- **Server startup** — Startup timeout increased to 45 seconds. On failure (node not found, wrong version, or timeout), the loading screen shows clear instructions to install Node 18+, add it to PATH, and restart the app.
- **Release workflow** — Manual "Run workflow" can accept a tag (e.g. `v2.2.4`) to build and publish that release when tag push does not trigger. Note added that runs may appear 5–15 minutes after tag push.

### Build & Release

- **Icon pipeline** — Single source `public/code-automata.png`; `build-mac-icons.js` produces `code-automata-dark.png` (1024×1024); `build-dock-icon.js` produces the curved `code-automata-dock.png` used for the app icon, Windows/Linux, and dock. All builds run the dock-icon step so the curved asset exists before `build-icons.js`. `public/**/*` included in packaged app.

---

## 2.2.3

### New logo

- **App and branding** — New minimalist logo (flowchart-style icon: triangle, nodes, and arrow) used for the app icon, dock/taskbar, loading screen, and README. Single design used for both light and dark variants. Replaces previous logo assets.

### Documentation

- Documentation and doc references updated across the repo for consistency.

### New Features

- **Multi-platform builds** — Native builds for macOS (Intel & Apple Silicon), Linux (AppImage, deb, Flatpak), and Windows (NSIS, portable exe). Each platform builds on its own CI runner (no cross-compilation).
- **Git worktrees** — Complete worktree feature with sidebar integration. Per-task isolated worktrees in `.code-automata/worktrees/{taskId}` with branch `code-automata/{taskId}`.
- **3 new themes** — Additional theme options for the UI.
- **App version display** — Version number shown in the app UI.
- **Custom prompts** — Support for custom prompts with bug fixes.

### Improvements

- **Project path** — Removed home-directory restriction. Any absolute path is now accepted (e.g. `D:\repos\project` on Windows, `/mnt/projects` on Linux).
- **Open in editor** — "Open in Cursor/VS Code" now works when the project is outside the user's home directory. `projectPath` is passed so worktrees under the project root are allowed.
- **CLI adapter order** — Cursor CLI is first in the selection dropdown, followed by Amp, then Mock (dev mode only).
- **Sidebar path display** — Folder name displays correctly on Windows when paths use backslashes.
- **README restructure** — Three clear sections: Introduction, For Users (installation, platforms, assets), For Developers (build, scripts, docs). Table of contents with sub-headings.
- **DMG/ZIP optimizations** — Build output improvements for macOS disk images and archives.
- **Platform-specific icons** — Windows `.ico` and Linux PNGs generated via `build-icons.js`.
- **Broken symlinks** — `after-pack` hook removes broken symlinks in packaged `node_modules` (macOS, Linux, Windows).
- **Node resolution** — Main process resolves Node binary from platform-specific paths (nvm, Volta, fnm, Homebrew, etc.).
- **PATH augmentation** — Packaged app merges common CLI paths into `process.env.PATH` so `amp`, `agent`, `gh`, etc. are discoverable.

### Build & Release

- **GitHub Actions** — Platform-specific runners: `macos-15-intel` (x64), `macos-15` (arm64), `ubuntu-latest`, `windows-latest`.
- **Code signing** — Unset empty signing vars before build so electron-builder skips signing when secrets are not configured. See `docs/CODE_SIGNING.md` for setup.
- **Checksums** — SHA256 checksums generated and uploaded with release assets.
- **Manual trigger** — `workflow_dispatch` for dry-run builds without creating a release.
- **Changelog extraction** — Release notes pulled from this file when present.

### Bug Fixes

- **Mock adapter** — Clarified as available in dev mode only; packaged app exposes only Amp and Cursor.
- **Git worktrees sidebar** — E2E functionality fixes.
- **Modal UI** — Various fixes.
- **Documentation** — Updates to CODE_SIGNING, RELEASE, PACKAGED_APP, KANBAN_WORKFLOW, OVERVIEW.

### Documentation

- `docs/CODE_SIGNING.md` — macOS and Windows code signing setup
- `docs/RELEASE.md` — Release process and GitHub Actions
- `docs/PACKAGED_APP.md` — Packaged app considerations (PATH, Node resolution, platforms)
