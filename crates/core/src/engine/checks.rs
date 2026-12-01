//! Automated checks: deterministic commands run in the worktree after the dev subtasks, before any
//! QA agent.
//!
//! The commands come from settings, or are detected:
//!
//! * **JavaScript/TypeScript** (`package.json`): the package manager comes from the lockfile, and
//!   the `typecheck`, `build`, `lint` and `test` scripts run if they exist (with `CI=1`, so test
//!   runners do not watch). A direct subfolder with a `package.json` of its own (an app's `ui/`)
//!   gets the same, run in that folder. With no `typecheck` script but a
//!   `tsconfig.json`, `npx --no-install tsc --noEmit` runs; 2.2.4 ran `tsc` in every repository.
//!   A worktree without `node_modules` (a fresh worktree never has them) installs first from the
//!   lockfile.
//! * **Rust** (`Cargo.toml`): `cargo check --all-targets`, then `cargo test`.
//!
//! Each command runs with `sh -c` in the worktree, in its own process group, with `CI=1` and no
//! stdin so nothing waits for input, and with a timeout. The last 64 KB of its combined output is
//! kept.

use std::ffi::OsStr;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use tokio::io::AsyncReadExt;

use super::settings::{CheckCommand, Settings};
use crate::project::ProjectDir;
use crate::task::Checks;
use crate::util::{ROOT_REPO, now_ms};

/// Output kept per command.
const TAIL_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckRun {
    pub name: String,
    pub command: String,
    pub passed: bool,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    /// The end of stdout and stderr together.
    pub output: String,
    /// The engine could not start the shell at all.
    pub spawn_failed: bool,
    pub duration: Duration,
}

/// Where a repository's check commands came from.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckSource {
    /// The project's settings (a one-repository project's `checks`).
    Project,
    /// The workspace's settings for this repository.
    Workspace,
    /// The repository's own settings, saved when it was opened on its own.
    Repo,
    /// Detected from the worktree's files.
    Detected,
}

/// A repository's check commands and where they came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedChecks {
    pub commands: Vec<CheckCommand>,
    pub source: CheckSource,
}

/// The check commands for `repo`, whose worktree is `worktree`: a one-repository project's
/// settings, else detected; in a workspace, the workspace's setting for the repository, else the
/// repository's own saved commands, else detected.
pub async fn commands_for(
    project: &ProjectDir,
    settings: &Settings,
    repo: &str,
    worktree: &Path,
) -> ResolvedChecks {
    let resolved = |commands, source| ResolvedChecks { commands, source };
    if repo == ROOT_REPO {
        return match &settings.checks {
            Some(c) => resolved(c.clone(), CheckSource::Project),
            None => resolved(detect(worktree).await, CheckSource::Detected),
        };
    }
    if let Some(c) = settings.repos.get(repo).and_then(|r| r.checks.clone()) {
        return resolved(c, CheckSource::Workspace);
    }
    if let Ok(main) = project.repo_path(repo)
        && let Some(own) = Settings::load_repo_own(&main).await
        && let Some(c) = own.checks
    {
        return resolved(c, CheckSource::Repo);
    }
    resolved(detect(worktree).await, CheckSource::Detected)
}

/// At most this many subfolder packages get checks of their own.
const MAX_SUB_PACKAGES: usize = 4;

/// The checks to run in `worktree` when settings name none: its own JavaScript and Rust checks,
/// then those of each direct subfolder that is a JavaScript package tracked by git (an app's
/// `ui/` or `web/`; never an untracked `dist/`), run in that folder and named after it. A
/// subfolder without a lockfile of its own uses the root's package manager, and a member of the
/// root's workspaces is installed by the root's install.
pub async fn detect(worktree: &Path) -> Vec<CheckCommand> {
    let root = JsRoot::read(worktree);
    let mut checks = js_checks(worktree, None, &root);
    if worktree.join("Cargo.toml").exists() {
        let check = |name: &str, command: &str| CheckCommand {
            name: name.to_string(),
            command: command.to_string(),
        };
        checks.push(check("cargo check", "cargo check --all-targets"));
        checks.push(check("cargo test", "cargo test"));
    }
    let tracked = crate::git::run_git(worktree, &["ls-files", "--", "*/package.json"])
        .await
        .unwrap_or_default();
    let mut packages: Vec<String> = tracked
        .lines()
        .filter_map(|l| l.trim().strip_suffix("/package.json"))
        .filter(|name| !name.contains('/'))
        .filter(|name| plain_folder_name(name) && *name != "node_modules")
        .filter(|name| worktree.join(name).join("package.json").is_file())
        .map(String::from)
        .collect();
    packages.sort();
    packages.dedup();
    if packages.len() > MAX_SUB_PACKAGES {
        log::info!(
            "{}: checks for the first {MAX_SUB_PACKAGES} of {} subfolder packages only",
            worktree.display(),
            packages.len()
        );
        packages.truncate(MAX_SUB_PACKAGES);
    }
    for name in packages {
        checks.extend(js_checks(&worktree.join(&name), Some(&name), &root));
    }
    checks
}

/// What the worktree's top says about JavaScript: its package manager (from its lockfile) and
/// whether it declares workspaces (its install then covers the members).
struct JsRoot {
    manager: Option<(&'static str, &'static str)>,
    workspaces: bool,
}

impl JsRoot {
    fn read(dir: &Path) -> JsRoot {
        let workspaces = dir.join("pnpm-workspace.yaml").exists()
            || std::fs::read_to_string(dir.join("package.json"))
                .ok()
                .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                .is_some_and(|v| v.get("workspaces").is_some());
        JsRoot {
            manager: lockfile_manager(dir),
            workspaces,
        }
    }
}

/// The package manager a lockfile in `dir` names, with its install command. Yarn 2 and later
/// (a `.yarnrc.yml`, or `packageManager: "yarn@2…"` and up) take `--immutable`; Yarn 1's
/// `--frozen-lockfile` is not theirs.
fn lockfile_manager(dir: &Path) -> Option<(&'static str, &'static str)> {
    if dir.join("pnpm-lock.yaml").exists() {
        Some(("pnpm", "pnpm install --frozen-lockfile"))
    } else if dir.join("yarn.lock").exists() {
        if modern_yarn(dir) {
            Some(("yarn", "yarn install --immutable"))
        } else {
            Some(("yarn", "yarn install --frozen-lockfile"))
        }
    } else if dir.join("bun.lockb").exists() || dir.join("bun.lock").exists() {
        Some(("bun", "bun install --frozen-lockfile"))
    } else if dir.join("package-lock.json").exists() {
        Some(("npm", "npm ci"))
    } else {
        None
    }
}

/// Whether `dir` uses Yarn 2 or later: a `.yarnrc.yml` (Yarn 1 reads `.yarnrc`), or a
/// `packageManager` naming yarn 2 or later.
fn modern_yarn(dir: &Path) -> bool {
    if dir.join(".yarnrc.yml").exists() {
        return true;
    }
    std::fs::read_to_string(dir.join("package.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("packageManager")?.as_str().map(String::from))
        .and_then(|pm| {
            let major = pm
                .strip_prefix("yarn@")?
                .split('.')
                .next()?
                .parse::<u32>()
                .ok()?;
            Some(major >= 2)
        })
        .unwrap_or(false)
}

/// A folder name that is safe to `cd` into in `sh` and `cmd` alike, and not hidden.
fn plain_folder_name(name: &str) -> bool {
    !name.starts_with('.')
        && !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// A JavaScript package's checks (none without a `package.json`): install when it has no
/// `node_modules` (a subfolder in the root's workspaces is installed by the root), then
/// typecheck, build, lint and test (not `npm init`'s placeholder that always fails). In a
/// subfolder `sub`, each runs there and its name says so (`ui: lint`).
fn js_checks(dir: &Path, sub: Option<&str>, root: &JsRoot) -> Vec<CheckCommand> {
    let Ok(text) = std::fs::read_to_string(dir.join("package.json")) else {
        return Vec::new();
    };
    let check = |name: &str, command: String| match sub {
        None => CheckCommand {
            name: name.to_string(),
            command,
        },
        Some(sub) => CheckCommand {
            name: format!("{sub}: {name}"),
            command: format!("cd {sub} && {command}"),
        },
    };
    let mut checks = Vec::new();
    let scripts: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| v.get("scripts").and_then(|s| s.as_object()).cloned())
            .unwrap_or_default();
    let has = |s: &str| {
        scripts.get(s).and_then(|v| v.as_str()).is_some_and(|body| {
            // `npm init` writes a test script that only fails.
            !(s == "test" && body.contains("no test specified"))
        })
    };
    let own = lockfile_manager(dir);
    let (pm, install) = own
        .or(if sub.is_some() { root.manager } else { None })
        .unwrap_or(("npm", "npm install"));
    let member = sub.is_some() && own.is_none() && root.workspaces;
    if !member && !dir.join("node_modules").exists() {
        checks.push(check("install", install.to_string()));
    }
    if has("typecheck") {
        checks.push(check("typecheck", format!("{pm} run typecheck")));
    } else if dir.join("tsconfig.json").exists() {
        checks.push(check(
            "typecheck",
            "npx --no-install tsc --noEmit".to_string(),
        ));
    }
    for script in ["build", "lint", "test"] {
        if has(script) {
            checks.push(check(script, format!("{pm} run {script}")));
        }
    }
    checks
}

/// Run `commands` in order, stopping at the first failure (later checks would only repeat it).
pub async fn run_all(
    worktree: &Path,
    commands: &[CheckCommand],
    path_var: Option<&OsStr>,
    timeout: Duration,
) -> Vec<CheckRun> {
    let mut runs = Vec::new();
    for c in commands {
        let run = run_one(worktree, c, path_var, timeout).await;
        let failed = !run.passed;
        runs.push(run);
        if failed {
            break;
        }
    }
    runs
}

async fn run_one(
    worktree: &Path,
    check: &CheckCommand,
    path_var: Option<&OsStr>,
    timeout: Duration,
) -> CheckRun {
    let started = Instant::now();
    let mut cmd = crate::proc::shell_command(&check.command);
    cmd.current_dir(worktree)
        .env("CI", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(p) = path_var {
        cmd.env("PATH", p);
    }

    let finish = |passed, exit_code, timed_out, output: String| CheckRun {
        name: check.name.clone(),
        command: check.command.clone(),
        passed,
        exit_code,
        timed_out,
        output,
        spawn_failed: false,
        duration: started.elapsed(),
    };
    let child = match crate::proc::spawn(cmd) {
        Ok(c) => c,
        Err(e) => {
            let mut run = finish(false, None, false, format!("could not start: {e}"));
            run.spawn_failed = true;
            return run;
        }
    };
    // Kills the command's whole process tree however this function is left: normal exit, timeout,
    // or the future being dropped (pause, shutdown).
    let mut child = TreeGuard(child);
    let output = Arc::new(StdMutex::new(Vec::new()));
    let readers = [
        child
            .0
            .take_stdout()
            .map(|p| tokio::spawn(read_into(p, output.clone()))),
        child
            .0
            .take_stderr()
            .map(|p| tokio::spawn(read_into(p, output.clone()))),
    ];

    // The check is over when the command exits, not when its pipes close: something it started
    // (a daemon, a watcher) may hold them open indefinitely.
    let (exit_code, timed_out) = match tokio::time::timeout(timeout, child.0.wait()).await {
        Ok(status) => (status.ok().and_then(|s| s.code()), false),
        Err(_) => (None, true),
    };
    drop(child); // stop anything left in the tree, so the pipes close
    for reader in readers.into_iter().flatten() {
        let abort = reader.abort_handle();
        if tokio::time::timeout(DRAIN, reader).await.is_err() {
            // Something outside the tree (a setsid daemon) still holds the pipe; stop reading.
            abort.abort();
        }
    }
    let mut text = {
        let buf = output.lock().unwrap_or_else(|p| p.into_inner());
        String::from_utf8_lossy(&buf).into_owned()
    };
    if timed_out {
        text.push_str(&format!("\n[timed out after {} s]", timeout.as_secs()));
    }
    finish(
        exit_code == Some(0) && !timed_out,
        exit_code,
        timed_out,
        text,
    )
}

/// How long to keep reading after the command exits and its group is killed.
const DRAIN: Duration = Duration::from_millis(500);

async fn read_into<R: tokio::io::AsyncRead + Unpin>(mut pipe: R, out: Arc<StdMutex<Vec<u8>>>) {
    let mut chunk = [0u8; 8192];
    loop {
        match pipe.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => push_tail(
                &mut out.lock().unwrap_or_else(|p| p.into_inner()),
                &chunk[..n],
            ),
        }
    }
}

fn push_tail(buf: &mut Vec<u8>, bytes: &[u8]) {
    buf.extend_from_slice(bytes);
    if buf.len() > TAIL_BYTES {
        let cut = buf.len() - TAIL_BYTES;
        buf.drain(..cut);
    }
}

/// Kills a process tree when dropped.
struct TreeGuard(crate::proc::TreeChild);

impl Drop for TreeGuard {
    fn drop(&mut self) {
        self.0.kill_now();
    }
}

/// The task-file record of a set of check runs against `commit`.
pub fn summarize(runs: &[CheckRun], commit: &str) -> Checks {
    if runs.is_empty() {
        return Checks {
            passed: true,
            summary: "no checks configured".into(),
            details: None,
            timed_out: false,
            cannot_run: false,
            at: now_ms(),
            commit: commit.to_string(),
        };
    }
    let passed = runs.iter().all(|r| r.passed);
    let summary = runs
        .iter()
        .map(|r| {
            let mark = if r.passed { "✓" } else { "✗" };
            let why = if r.timed_out { " (timed out)" } else { "" };
            format!("{mark} {}{why}", r.name)
        })
        .collect::<Vec<_>>()
        .join(", ");
    let details = runs
        .iter()
        .filter(|r| !r.passed)
        .map(|r| format!("$ {}\n{}", r.command, r.output.trim_end()))
        .collect::<Vec<_>>()
        .join("\n\n");
    Checks {
        passed,
        summary,
        details: (!details.is_empty()).then_some(details),
        timed_out: runs.iter().any(|r| r.timed_out),
        cannot_run: runs.iter().any(|r| !r.passed && could_not_run(r)),
        at: now_ms(),
        commit: commit.to_string(),
    }
}

/// A failed check that never really ran: the engine could not start its shell, or the shell
/// could not find a program the command line itself names (`yarn` in `cd ui && yarn test`). A
/// program missing further in (a script calling `eslint` that is not installed) is a failure
/// development can fix, as is anything the check's own output says.
fn could_not_run(r: &CheckRun) -> bool {
    if r.spawn_failed {
        return true;
    }
    // `sh` exits 127 for a program it cannot find; `cmd /C` sets 9009 but exits 1, so its exit
    // code alone says little: there only its own "is not recognized" words count.
    let sh_missing = r.exit_code == Some(127);
    let cmd_missing = matches!(r.exit_code, Some(1 | 9009));
    if !sh_missing && !cmd_missing {
        return false;
    }
    let out = r.output.to_lowercase();
    command_programs(&r.command).iter().any(|p| {
        let p = p.to_lowercase();
        out.lines().any(|l| {
            let l = l.trim();
            // The program's whole name: at the line's start or after a space or a colon, so
            // `node` does not match `ts-node` missing inside the script.
            let named = |tail: &str| {
                l.strip_suffix(tail).is_some_and(|head| {
                    head.strip_suffix(p.as_str()).is_some_and(|before| {
                        before.is_empty() || before.ends_with(' ') || before.ends_with(':')
                    })
                })
            };
            (sh_missing && (named(": command not found") || named(": not found")))
                || (cmd_missing
                    && l.starts_with(&format!(
                        "'{p}' is not recognized as an internal or external command"
                    )))
        })
    })
}

/// The programs a check's command line starts: the first word of each part between `&&`, `||`,
/// `;` and `|`, past `VAR=value` assignments, leaving out `cd`, `export` and `env`.
fn command_programs(command: &str) -> Vec<String> {
    command
        .split(['&', '|', ';'])
        .filter_map(|part| {
            part.split_whitespace()
                .find(|w| !w.contains('='))
                .filter(|w| !matches!(*w, "cd" | "export" | "env" | "set"))
                .map(|w| w.trim_matches(['"', '\'']).to_string())
        })
        .filter(|w| !w.is_empty())
        .collect()
}

/// What a rework subtask is told to fix after failing checks.
pub fn rework_feedback(runs: &[CheckRun]) -> String {
    let mut s = String::from("The automated checks failed. Fix the cause of each failure:\n");
    for r in runs.iter().filter(|r| !r.passed) {
        s.push_str(&format!(
            "\n## {} (`{}`){}\n\n```\n{}\n```\n",
            r.name,
            r.command,
            if r.timed_out { ", timed out" } else { "" },
            r.output.trim_end()
        ));
    }
    s
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn dir_with(files: &[(&str, &str)]) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        for (name, text) in files {
            let path = d.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        d
    }

    fn names(c: &[CheckCommand]) -> Vec<(&str, &str)> {
        c.iter()
            .map(|c| (c.name.as_str(), c.command.as_str()))
            .collect()
    }

    /// A git repository with `files`, every one tracked except those under `untracked/`-style
    /// paths listed in `loose`.
    fn repo_with(files: &[(&str, &str)], loose: &[(&str, &str)]) -> tempfile::TempDir {
        let d = dir_with(files);
        let git = |args: &[&str]| {
            std::process::Command::new("git")
                .args(args)
                .current_dir(d.path())
                .output()
                .unwrap()
        };
        git(&["init", "-q"]);
        git(&["add", "-A"]);
        for (name, text) in loose {
            let path = d.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        d
    }

    #[tokio::test]
    async fn detects_yarn_scripts_and_installs_first() {
        let d = repo_with(
            &[
                (
                    "package.json",
                    r#"{"scripts":{"typecheck":"tsc","build":"next build","test":"vitest"}}"#,
                ),
                ("yarn.lock", ""),
            ],
            &[],
        );
        assert_eq!(
            names(&detect(d.path()).await),
            [
                ("install", "yarn install --frozen-lockfile"),
                ("typecheck", "yarn run typecheck"),
                ("build", "yarn run build"),
                ("test", "yarn run test"),
            ]
        );
    }

    #[test]
    fn a_check_that_never_ran_is_told_apart_from_one_that_failed() {
        let run = |exit_code, output: &str| CheckRun {
            name: "test".into(),
            command: "cd ui && CI=1 yarn test".into(),
            passed: false,
            exit_code,
            timed_out: false,
            output: output.into(),
            spawn_failed: false,
            duration: Duration::ZERO,
        };
        let cannot = |r: CheckRun| summarize(&[r], "c").cannot_run;
        // The command line's own program is missing.
        assert!(cannot(run(Some(127), "sh: yarn: command not found")));
        assert!(cannot(run(Some(127), "sh: 1: yarn: not found")));
        assert!(cannot(run(
            Some(9009),
            "'yarn' is not recognized as an internal or external command,"
        )));
        // `cmd /C` itself exits 1 for it.
        assert!(cannot(run(
            Some(1),
            "'yarn' is not recognized as an internal or external command,"
        )));
        assert!(
            !cannot(run(Some(1), "sh: yarn: command not found")),
            "not sh's code"
        );
        let mut spawn = run(None, "could not start: No such file");
        spawn.spawn_failed = true;
        assert!(cannot(spawn));
        // A program the project's script calls is development's to add, also one whose name ends
        // like the command's own.
        let mut node = run(Some(127), "sh: ts-node: command not found");
        node.command = "node x.js".into();
        assert!(!cannot(node));
        let mut node = run(Some(127), "sh: node: command not found");
        node.command = "node x.js".into();
        assert!(cannot(node));
        assert!(!cannot(run(
            Some(127),
            "$ eslint .\nsh: eslint: command not found"
        )));
        // What the check prints is the check's own business.
        assert!(!cannot(run(Some(1), "Could not start server on port 3000")));
        assert!(!cannot(run(Some(1), "1 test failed")));
        let mut passed = run(Some(0), "");
        passed.passed = true;
        assert!(!cannot(passed));
        assert_eq!(
            command_programs("cd ui && CI=1 yarn test; npx tsc | tee x"),
            ["yarn", "npx", "tee"]
        );
    }

    #[tokio::test]
    async fn yarn_2_and_later_install_immutable() {
        let pkg = r#"{"packageManager":"yarn@4.5.0","scripts":{"test":"vitest"}}"#;
        let classic = r#"{"packageManager":"yarn@1.22.22"}"#;
        let cases: [(&[(&str, &str)], &str); 3] = [
            (
                &[("package.json", pkg), ("yarn.lock", "")],
                "yarn install --immutable",
            ),
            (
                &[("package.json", classic), ("yarn.lock", "")],
                "yarn install --frozen-lockfile",
            ),
            (
                &[
                    ("package.json", "{}"),
                    ("yarn.lock", ""),
                    (".yarnrc.yml", ""),
                ],
                "yarn install --immutable",
            ),
        ];
        for (files, install) in cases {
            let d = repo_with(files, &[]);
            assert_eq!(detect(d.path()).await[0].command, install, "{files:?}");
        }
    }

    #[tokio::test]
    async fn npm_inits_placeholder_test_is_not_a_check() {
        let d = repo_with(
            &[(
                "package.json",
                r#"{"scripts":{"test":"echo \"Error: no test specified\" && exit 1"}}"#,
            )],
            &[("node_modules/.keep", "")],
        );
        assert!(detect(d.path()).await.is_empty());
    }

    #[tokio::test]
    async fn tsc_only_with_a_tsconfig_and_no_install_when_modules_exist() {
        let d = repo_with(
            &[
                ("package.json", r#"{"scripts":{"lint":"eslint ."}}"#),
                ("package-lock.json", "{}"),
            ],
            &[("node_modules/.keep", "")],
        );
        assert_eq!(names(&detect(d.path()).await), [("lint", "npm run lint")]);

        std::fs::write(d.path().join("tsconfig.json"), "{}").unwrap();
        assert_eq!(
            names(&detect(d.path()).await)[0],
            ("typecheck", "npx --no-install tsc --noEmit")
        );
    }

    #[tokio::test]
    async fn detects_cargo_and_nothing_in_a_plain_repo() {
        let d = repo_with(&[("Cargo.toml", "[package]")], &[]);
        assert_eq!(
            names(&detect(d.path()).await),
            [
                ("cargo check", "cargo check --all-targets"),
                ("cargo test", "cargo test")
            ]
        );
        let empty = repo_with(&[("README.md", "x")], &[]);
        assert!(detect(empty.path()).await.is_empty());
    }

    #[tokio::test]
    async fn a_tracked_package_in_a_subfolder_is_checked_there() {
        let d = repo_with(
            &[
                ("Cargo.toml", "[workspace]"),
                (
                    "ui/package.json",
                    r#"{"scripts":{"lint":"eslint .","test":"vitest"}}"#,
                ),
                ("ui/yarn.lock", ""),
                (".hidden/package.json", r#"{"scripts":{"lint":"x"}}"#),
                ("has space/package.json", r#"{"scripts":{"lint":"x"}}"#),
                ("docs/README.md", "x"),
            ],
            &[
                ("ui/node_modules/.keep", ""),
                ("node_modules/pkg/package.json", "{}"),
                // Not tracked: a build output's package.json is no package to check.
                ("dist/package.json", r#"{"scripts":{"lint":"x"}}"#),
            ],
        );
        assert_eq!(
            names(&detect(d.path()).await),
            [
                ("cargo check", "cargo check --all-targets"),
                ("cargo test", "cargo test"),
                ("ui: lint", "cd ui && yarn run lint"),
                ("ui: test", "cd ui && yarn run test"),
            ]
        );
    }

    #[tokio::test]
    async fn a_workspace_member_uses_the_roots_manager_and_install() {
        let d = repo_with(
            &[
                (
                    "package.json",
                    r#"{"workspaces":["ui"],"scripts":{"build":"tsc -b"}}"#,
                ),
                ("pnpm-lock.yaml", ""),
                ("ui/package.json", r#"{"scripts":{"lint":"eslint ."}}"#),
            ],
            &[],
        );
        assert_eq!(
            names(&detect(d.path()).await),
            [
                ("install", "pnpm install --frozen-lockfile"),
                ("build", "pnpm run build"),
                ("ui: lint", "cd ui && pnpm run lint"),
            ]
        );
    }

    #[tokio::test]
    async fn runs_stop_at_the_first_failure_and_keep_output() {
        let d = tempfile::tempdir().unwrap();
        let cmds = vec![
            CheckCommand {
                name: "ok".into(),
                command: "echo fine".into(),
            },
            CheckCommand {
                name: "bad".into(),
                // Valid in both sh and cmd.
                command: "echo broken 1>&2&& exit 3".into(),
            },
            CheckCommand {
                name: "never".into(),
                command: "echo x> ran.txt".into(),
            },
        ];
        let runs = run_all(d.path(), &cmds, None, Duration::from_secs(10)).await;
        assert_eq!(runs.len(), 2);
        assert!(runs[0].passed);
        assert_eq!(runs[1].exit_code, Some(3));
        assert!(runs[1].output.contains("broken"));
        assert!(!d.path().join("ran.txt").exists());

        let summary = summarize(&runs, "abc");
        assert!(!summary.passed);
        assert_eq!(summary.summary, "✓ ok, ✗ bad");
        assert!(summary.details.unwrap().contains("broken"));
        assert!(rework_feedback(&runs).contains("## bad"));
    }

    #[tokio::test]
    async fn a_hanging_check_times_out() {
        let d = tempfile::tempdir().unwrap();
        let cmds = vec![CheckCommand {
            name: "hang".into(),
            command: SLEEP_30.into(),
        }];
        let started = Instant::now();
        let runs = run_all(d.path(), &cmds, None, Duration::from_millis(300)).await;
        assert!(runs[0].timed_out);
        assert!(!runs[0].passed);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[tokio::test]
    async fn a_check_that_leaves_a_daemon_behind_still_passes_promptly() {
        let d = tempfile::tempdir().unwrap();
        let cmds = vec![CheckCommand {
            name: "build".into(),
            command: if cfg!(windows) {
                // The background ping inherits the output pipe and holds it open.
                "echo built& start \"\" /b ping -n 31 127.0.0.1".into()
            } else {
                "echo built; (sleep 30 &) ; exit 0".into()
            },
        }];
        let started = Instant::now();
        let runs = run_all(d.path(), &cmds, None, Duration::from_secs(10)).await;
        assert!(runs[0].passed, "{:?}", runs[0]);
        assert!(runs[0].output.contains("built"));
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{:?}",
            started.elapsed()
        );
    }

    #[tokio::test]
    async fn a_timed_out_check_keeps_its_output() {
        let d = tempfile::tempdir().unwrap();
        let cmds = vec![CheckCommand {
            name: "slow".into(),
            command: format!("echo compiling module 7&& {SLEEP_30}"),
        }];
        let runs = run_all(d.path(), &cmds, None, Duration::from_millis(500)).await;
        assert!(runs[0].timed_out);
        assert!(
            runs[0].output.contains("compiling module 7"),
            "{:?}",
            runs[0].output
        );
        assert!(runs[0].output.contains("timed out"));
    }

    /// Thirty seconds of doing nothing, in the platform's check shell.
    const SLEEP_30: &str = if cfg!(windows) {
        "ping -n 31 127.0.0.1 > nul"
    } else {
        "sleep 30"
    };

    #[tokio::test]
    #[cfg(unix)] // needs the grandchild's pid from the shell ($!)
    async fn dropping_a_running_check_kills_its_processes() {
        let d = tempfile::tempdir().unwrap();
        let pid_file = d.path().join("pid");
        let cmds = vec![CheckCommand {
            name: "long".into(),
            command: format!("sleep 60 & echo $! > {}; wait", pid_file.display()),
        }];
        let path = d.path().to_path_buf();
        let task =
            tokio::spawn(async move { run_all(&path, &cmds, None, Duration::from_secs(60)).await });
        let mut pid = None;
        for _ in 0..100 {
            if let Ok(t) = std::fs::read_to_string(&pid_file)
                && let Ok(p) = t.trim().parse::<u32>()
            {
                pid = Some(p);
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let pid = pid.expect("no pid");
        task.abort();
        let _ = task.await;
        let mut dead = false;
        for _ in 0..40 {
            let alive = std::process::Command::new("kill")
                .args(["-0", &pid.to_string()])
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            if !alive {
                dead = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(dead, "the check's child outlived the dropped check");
    }

    #[test]
    fn no_checks_is_a_pass() {
        let s = summarize(&[], "abc");
        assert!(s.passed);
        assert_eq!(s.summary, "no checks configured");
    }
}
