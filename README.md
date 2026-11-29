<div align="center">
  <h2 style="display: inline-flex; align-items: center; gap: 10px; margin: 0;">
    <img src="./docs/images/rm.png" alt="code-automata™ logo" height="40" style="display: block;"/>
    <p>&nbsp;&nbsp;&nbsp;&nbsp;Code-Automata ™ </p>
    <p></p>
  </h2>
  <p>
    <a href="#windows"><img src="docs/images/os-windows.svg" alt="Windows" width="28" height="28"></a>&nbsp;&nbsp;
    <a href="#macos"><img src="docs/images/os-macos.svg" alt="macOS" width="28" height="28"></a>&nbsp;&nbsp;
    <a href="#linux"><img src="docs/images/os-linux.svg" alt="Linux" width="28" height="28"></a>
  </p>
</div>

<a href="#demo"><img src="./docs/images/discussion-teaser.gif" alt="The planning discussion: the planner asks one question at a time with its recommendation, the user answers, and the decisions build up beside the conversation" /></a>

<p align="center"><strong>A coding harness for AI agents, built for work you would merge:</strong> they plan with you, build in their own worktrees, and review the change before you do.</p>

<p align="center"><em>Planning, as a discussion (sped up). <a href="#demo">Watch the full demo</a>.</em></p>

_"Ever since the first MVP was shipped, Code-Automata™ has started modifying its **own code**..."_ — It felt weird at first, but it is fun to watch it ship its own features one by one to production. That's the power of a clean workflow design!

| | |
|---|---|
| ![A new task with an agent per phase](docs/images/screenshots/new-task-agents.png) | ![The planning discussion](docs/images/screenshots/discussion.png) |
| A new task: an agent and model per phase, plan review on | The planning discussion: one question at a time, with its recommendation, and the decisions beside it |
| ![Reviewing the plan](docs/images/screenshots/plan-review.png) | ![The task's subtasks](docs/images/screenshots/task-details.png) |
| The plan to approve, edit or send back | Eight subtasks, development under way |
| ![An agent's run, live](docs/images/screenshots/agent-run.png) | ![The board](docs/images/screenshots/board.png) |
| A development run as it happens: searches, edits, tests | Four tasks: one in discussion, three in development |
| ![Human review](docs/images/screenshots/human-review.png) | ![MCP servers and project memory](docs/images/screenshots/settings-mcp-memory.png) |
| Human review: what the agents learned, what was built, checks, QA | Settings: MCP servers for agents, and what agents learned |

### Demo

https://github.com/user-attachments/assets/60175a07-d98f-4772-a192-3408e79c696c

---

> [!IMPORTANT]
> **Code-Automata 3.0** is a rewrite: a Rust core and a Tauri desktop app replace the Electron app of 2.x. It does not read 2.x task data. The last 2.x version, 2.2.4, stays on the [releases page](https://github.com/danted4/Code-Automata/releases) and its code on the [`main-backup`](https://github.com/danted4/Code-Automata/tree/main-backup) branch.

## Install

| Platform&nbsp;/&nbsp;system | Download from the [latest release](https://github.com/danted4/Code-Automata/releases/latest) | Notes |
| --- | --- | --- |
| <img src="docs/images/os-windows.svg" alt="Windows" width="22" height="22" align="absmiddle">&nbsp;**[Windows](#windows)** | `Code-Automata-<version>-windows-x64-setup.exe` | Windows 10 or 11, x64; installs for your user, no admin |
| <img src="docs/images/os-macos.svg" alt="macOS" width="22" height="22" align="absmiddle">&nbsp;**[macOS](#macos)** | `Code-Automata-<version>-macos-universal.dmg` | macOS 11 or newer, Apple silicon and Intel |
| <img src="docs/images/os-linux.svg" alt="Linux" width="22" height="22" align="absmiddle">&nbsp;**[Linux](#linux)** | `Code-Automata-<version>-linux-x86_64.AppImage` or `-linux-amd64.deb` | x64; the deb for Debian and Ubuntu |

You also need:

- **Git.**
- **At least one agent CLI, logged in:** Claude Code, Codex, Cursor's `agent`, Amp, or Gemini CLI (experimental).
- **The [GitHub CLI](https://cli.github.com/)** (`gh`, logged in), to open pull requests on GitHub.

The installers are not code-signed, so Windows and macOS warn on the first launch. The steps below get past that once. Updates the app installs itself need no such step.

### Windows

1. Download `Code-Automata-<version>-windows-x64-setup.exe` from the [latest release](https://github.com/danted4/Code-Automata/releases/latest).
2. Double-click it. It installs for your user, without admin rights, and adds Code-Automata to the Start menu. On a Windows 10 PC without the WebView2 runtime, the installer fetches it first.

> [!IMPORTANT]
> Windows SmartScreen often shows **Windows protected your PC**, because the installer is not code-signed. The installer did not fail; SmartScreen stopped it.
>
> | ⚠️ | Do this or the installer **never starts** |
> |---:|:---|
> | 1️⃣ | Click **More info** |
> | 2️⃣ | Click **Run anyway** |

If Explorer still blocks the file: right-click it → **Properties** → tick **Unblock** → **OK**, and run it again. Microsoft Defender may scan it the first time.

### macOS

1. Download `Code-Automata-<version>-macos-universal.dmg` from the [latest release](https://github.com/danted4/Code-Automata/releases/latest). One file serves Apple silicon and Intel Macs.
2. Open the DMG and drag **Code-Automata** to **Applications**.
3. Open Code-Automata from Applications.

> [!IMPORTANT]
> The first time, macOS says **"Code-Automata" Not Opened** (or that Apple could not verify it is free of malware), because the app is not signed with an Apple Developer ID. On macOS 15 and later, right-click → **Open** no longer gets past this.
>
> | ⚠️ | Do this or the app **never opens** |
> |---:|:---|
> | 1️⃣ | Click **Done** (**Cancel** on macOS 14 and earlier) |
> | 2️⃣ | Open **System Settings → Privacy & Security**, scroll down to the message about Code-Automata |
> | 3️⃣ | Click **Open Anyway**, enter your password, then click **Open** |

Or clear the quarantine flag macOS puts on downloaded files, then open the app:

```bash
xattr -dr com.apple.quarantine /Applications/Code-Automata.app
open /Applications/Code-Automata.app
```

Git: `xcode-select --install` gives you Apple's, or use Homebrew's (`brew install git`).

### Linux

Linux shows no warning for unsigned files. Take the AppImage or the deb.

**AppImage** (any x64 distribution):

1. Download `Code-Automata-<version>-linux-x86_64.AppImage` from the [latest release](https://github.com/danted4/Code-Automata/releases/latest).
2. Make it executable and run it:

   ```bash
   chmod +x Code-Automata-*-linux-x86_64.AppImage
   ./Code-Automata-*-linux-x86_64.AppImage
   ```

3. If it says it needs FUSE, install FUSE 2. On Ubuntu 22.04: `sudo apt install libfuse2`; on Ubuntu 24.04 and later: `sudo apt install libfuse2t64`.

**deb** (Debian, Ubuntu and their relatives):

1. Download `Code-Automata-<version>-linux-amd64.deb`.
2. Install it with its dependencies (Git and the system web view come with it):

   ```bash
   sudo apt install ./Code-Automata-*-linux-amd64.deb
   ```

3. Start Code-Automata from your applications menu.

### Checksums

Each release has `checksums.sha256`, the SHA-256 of every file. Put it next to your download, then:

- macOS and Linux: `shasum -a 256 -c checksums.sha256 --ignore-missing`
- Windows (PowerShell): `Get-FileHash .\Code-Automata-<version>-windows-x64-setup.exe -Algorithm SHA256`, and compare it with the file's line in `checksums.sha256`.

### Updates

The app checks for a new version once at launch and asks before installing it. Updating restarts the app; tasks that were running stop where they are and continue with Resume. Only stable releases are offered: a pre-release (`3.0.0-rc.1`, say) is installed by hand and is offered the next stable version.

## What it is

Code-Automata is a coding harness: it runs AI coding agents (Claude Code, Codex, Cursor, Amp, and Gemini as experimental) through a five-column Kanban workflow, with an agent of your choice for each phase. Each task gets its own git worktree and branch inside the project you open.

```
┌──────────┐    ┌─────────────┐    ┌───────────┐    ┌──────────────┐    ┌──────┐
│ Planning │ -> │ In Progress │ -> │ AI Review │ -> │ Human Review │ -> │ Done │
└──────────┘    └─────────────┘    └───────────┘    └──────────────┘    └──────┘
```

- **Planning:** with plan approval, the planner settles the decisions with you in a discussion, one question at a time with its recommendation, then writes a plan (with diagrams where they help) and splits it into subtasks. Or let it run straight through.
- **In Progress:** one agent run per subtask. Each finished subtask is committed as a checkpoint, with a handoff note for the next one.
- **AI Review:** your check commands (typecheck, build, lint, tests) run first, then read-only QA agents and the engine's own review of the whole change. Findings to fix go back to development, round after round; after 5 rounds, or a round that fixed nothing, the task waits for you to decide.
- **Human Review:** open the worktree in your editor, then create a pull request; the checkpoints are squashed into one commit.

3.0 keeps every run's position on disk. Closing the app, a crash or Pause leaves the task where it was. Resume continues the same subtask, using the agent's own session and the partial work.

## Things to know

- Agents work in a git worktree per task, and they can edit any file there, including your repository's git hooks (for example husky's `.husky/`). Code-Automata runs hooks as git normally does: `post-commit` and `prepare-commit-msg` on each checkpoint commit, `pre-push` when it creates or updates the pull request, with your login shell's `PATH`. Review hook changes in a task's diff before you push it.
- Pull requests: on GitHub they are opened with the [GitHub CLI](https://cli.github.com/) (`gh`, logged in); on GitLab, including self-hosted 11.10 or later, git opens the merge request itself with push options, no CLI needed. Any other host gets the branch pushed and keeps the link the host prints for opening a pull request. The host is detected from `origin`; set it under Settings → Pull requests when the address does not say (a self-hosted GitLab, say).
- A project is a git repository's root, or a **workspace**: a folder whose every (non-hidden) folder is a git repository. In a workspace one task can change several repositories, each in its own worktree, and gets one pull request per repository it changed. A folder inside a repository is not opened as that repository; open its root.
- Usage limits: a task whose CLI hit its subscription's limit waits ("Rate-limited, resumes at …") and starts again on its own; other tasks on that CLI wait with it.
- Agents get no MCP servers unless you list them under Settings → MCP servers for agents (development and QA runs only). What agents learn about a project waits for you in Human Review; the ones you keep go into `.code-automata/memory.md` when the task is done and are given to later tasks. Edit it or turn it off in Settings.
- Gemini (experimental): Google ended Gemini CLI's free sign-in for individuals; from the app it works with Vertex AI or a company Code Assist plan. Codex needs a ChatGPT plan and has not yet been run live here; its support is built from its documentation and source. Runs leave out every CLI's API-key variable, so your subscriptions are used.
- The installers are not code-signed (see Install).

## Repository layout

| Path | What |
| --- | --- |
| `crates/core` | The Rust core (`ca_core`): task store, run engine, agent processes, git and worktrees |
| `crates/server` | The HTTP API and event stream the UI talks to (`ca_server`), and the `ca-server` binary |
| `crates/app` | The desktop app (Tauri 2): the UI in a window with the server in-process |
| `ui/` | The React UI (Vite, React Router, Tailwind), with its end-to-end scenarios in `ui/e2e/` |
| `docs/images/` | Screenshots and logos |

## Development

Requirements: Rust 1.89 or newer, Node 22 and Yarn 1, and Git; on Linux, the webview development files (`libwebkit2gtk-4.1-dev`). Agents: Claude Code, Cursor's `agent` CLI or Amp, logged in.

```bash
# Rust
cargo test
cargo clippy --all-targets -- -D warnings

# The desktop app (Tauri CLI: cargo install tauri-cli --version "^2.12" --locked)
cd ui && yarn install && cd ../crates/app && cargo tauri dev

# Or the app in a browser
cargo run -p code-automata-server --bin ca-server -- --port 7878 --token dev
cd ui && yarn install && yarn dev        # http://localhost:5173

# UI checks
cd ui && yarn lint && yarn typecheck && yarn test && yarn build

# End-to-end scenarios (agent-browser, mock agent)
cargo build && cd ui && yarn build && yarn e2e
```

## License

MIT. See [LICENSE](LICENSE).
