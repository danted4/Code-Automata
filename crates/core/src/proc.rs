//! Process trees: a child process plus everything it starts, stopped together.
//!
//! * **Unix:** the child leads its own process group. Stopping sends SIGTERM to the group, then
//!   SIGKILL after a grace period; killing sends SIGKILL at once.
//! * **Windows:** the child runs in its own Job Object, created with kill-on-close. It is spawned
//!   suspended and assigned to the job before it runs (`process-wrap`), so nothing it starts can
//!   escape. Stopping and killing both terminate the job at once, since Windows has no SIGTERM.
//!   Because the job's only handle is held here, the whole tree also dies if this process exits,
//!   crash included, so a crashed engine leaves no orphaned agents behind.
//!
//! [`TreeChild::wait`] waits for the child itself, not for what it started: a leftover daemon must
//! not keep a finished run open.

use std::io;
use std::process::ExitStatus;
use std::time::Duration;

use tokio::process::{ChildStderr, ChildStdin, ChildStdout, Command};

pub(crate) struct TreeChild {
    #[cfg(unix)]
    child: tokio::process::Child,
    #[cfg(windows)]
    child: Box<dyn process_wrap::tokio::ChildWrapper>,
    #[cfg(windows)]
    job: process_wrap::tokio::JobObjectHandle,
    pid: Option<u32>,
}

/// `CREATE_NO_WINDOW`: start a console program without a console window.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The `PATH` every child process gets, once set (see [`set_child_path`]).
static CHILD_PATH: std::sync::OnceLock<std::ffi::OsString> = std::sync::OnceLock::new();

/// Give every child process from now on this `PATH`: the login shell's, which the app resolves
/// at start (`Binaries::from_login_shell`). An app started from the Dock or Finder has only the
/// system's minimal `PATH`, so without this a `git push` would run the repository's pre-push hook
/// (husky calling `yarn` or `node`) without the user's tools. Only the first call counts; until
/// then, and in tests, children inherit this process's `PATH`.
pub fn set_child_path(path: std::ffi::OsString) {
    let _ = CHILD_PATH.set(path);
}

/// A command for a program run in the background. Every process this crate starts is made here
/// (a test in `tests/no_console_windows.rs` checks):
///
/// * it gets the `PATH` from [`set_child_path`], if one was set;
/// * on Windows it gets no console window, which a GUI app, having no console of its own, would
///   otherwise open for each `git`, agent or check it runs.
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut cmd = Command::new(program);
    if let Some(path) = CHILD_PATH.get() {
        cmd.env("PATH", path);
    }
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

/// Start `cmd` as the root of a new process tree.
pub(crate) fn spawn(mut cmd: Command) -> io::Result<TreeChild> {
    cmd.kill_on_drop(true);
    #[cfg(unix)]
    {
        cmd.process_group(0);
        let child = cmd.spawn()?;
        let pid = child.id();
        Ok(TreeChild { child, pid })
    }
    #[cfg(windows)]
    {
        use process_wrap::tokio::{
            CommandWrap, CreationFlags, JobObject, JobObjectChild, KillOnDrop,
        };
        let mut wrap = CommandWrap::from(cmd);
        // The job wrapper sets the creation flags itself; this keeps CREATE_NO_WINDOW in them.
        wrap.wrap(CreationFlags(CREATE_NO_WINDOW))
            .wrap(JobObject)
            .wrap(KillOnDrop);
        let child = wrap.spawn()?;
        let any: &dyn std::any::Any = child.as_ref();
        let job = any
            .downcast_ref::<JobObjectChild>()
            .map(|c| c.job_handle().clone())
            .ok_or_else(|| io::Error::other("the process was not placed in a job object"))?;
        let pid = child.id();
        Ok(TreeChild { child, job, pid })
    }
}

impl TreeChild {
    pub fn id(&self) -> Option<u32> {
        self.pid
    }

    pub fn take_stdin(&mut self) -> Option<ChildStdin> {
        #[cfg(unix)]
        {
            self.child.stdin.take()
        }
        #[cfg(windows)]
        {
            self.child.stdin().take()
        }
    }

    pub fn take_stdout(&mut self) -> Option<ChildStdout> {
        #[cfg(unix)]
        {
            self.child.stdout.take()
        }
        #[cfg(windows)]
        {
            self.child.stdout().take()
        }
    }

    pub fn take_stderr(&mut self) -> Option<ChildStderr> {
        #[cfg(unix)]
        {
            self.child.stderr.take()
        }
        #[cfg(windows)]
        {
            self.child.stderr().take()
        }
    }

    /// Wait for the child itself to exit (not the rest of its tree). Cancel-safe.
    pub async fn wait(&mut self) -> io::Result<ExitStatus> {
        #[cfg(unix)]
        {
            self.child.wait().await
        }
        // The job wrapper's own wait also waits for every process in the job; the layer under it
        // is the plain child.
        #[cfg(windows)]
        {
            self.child.inner_mut().wait().await
        }
    }

    /// Kill the whole tree now.
    ///
    /// On Unix this signals the process group the child led. Call it only while the child is
    /// unreaped, or right after reaping it while its group may still have members: once the group
    /// is empty its id can be reused.
    pub fn kill_now(&mut self) {
        #[cfg(unix)]
        if let Some(raw) = self.pid.and_then(|p| i32::try_from(p).ok()) {
            let _ = nix::sys::signal::killpg(
                nix::unistd::Pid::from_raw(raw),
                nix::sys::signal::Signal::SIGKILL,
            );
        } else {
            let _ = self.child.start_kill();
        }
        #[cfg(windows)]
        let _ = self.job.terminate(1);
    }

    /// Stop the whole tree in the background: politely first where the platform can (Unix:
    /// SIGTERM, then SIGKILL after `grace`), at once where it cannot (Windows).
    pub fn terminate(&mut self, grace: Duration) {
        #[cfg(unix)]
        match self.pid {
            Some(pgid) => {
                tokio::spawn(terminate_group(pgid, grace));
            }
            None => {
                let _ = self.child.start_kill();
            }
        }
        #[cfg(windows)]
        {
            let _ = grace;
            let _ = self.job.terminate(1);
        }
    }
}

/// SIGTERM the group, wait up to `grace` for it to empty, then SIGKILL whatever is left.
///
/// The group id is the child's pid. Once the child has been reaped, the id stays reserved only
/// while some member of the group lives, so polling stops the moment the group is empty, and the
/// group is checked again immediately before SIGKILL. A wrong target would need the pid space to
/// wrap around inside that window.
#[cfg(unix)]
async fn terminate_group(pgid: u32, grace: Duration) {
    use nix::sys::signal::{Signal, killpg};
    use nix::unistd::Pid;
    use tokio::time::Instant;

    let Ok(raw) = i32::try_from(pgid) else { return };
    let group = Pid::from_raw(raw);
    if killpg(group, Signal::SIGTERM).is_err() {
        return; // the group is already gone
    }
    let deadline = Instant::now() + grace;
    while Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
        if killpg(group, None).is_err() {
            return;
        }
    }
    if killpg(group, None).is_ok() {
        let _ = killpg(group, Signal::SIGKILL);
    }
}

/// The engine's safety net for what a run left running outside its process group (a dev server
/// started with `setsid` or Node's `detached: true`), for runs that could not stop it themselves
/// (cut off by a pause, a limit, a timeout or a crash) or forgot to; the prompts ask every agent
/// to stop what it started. Deliberately narrow: only processes of this user whose environment
/// still names the run's scratch folder (`CODE_AUTOMATA_SCRATCH`), whose working folder is inside
/// `within` (the task's worktree), and that are no shared helper ([`shared_helper`]: a build
/// cache, a daemon, ssh, a browser another task or the user may be using). For a process whose
/// environment the system does not show (macOS 26, for system binaries such as `/bin/sleep`), the
/// environment test becomes: started since the scratch folder was made, and adopted by launchd
/// (its parent gone, so it left the run) or started by a process already chosen
/// ([`macos_escaped`]); a shell the user opened in the worktree has a live parent, its terminal,
/// and is never one. They are stopped the
/// same way as the group (SIGTERM, then SIGKILL after `grace`); returns what each was ("node
/// serve.js (pid 4121)"). Members of `group`, the agent's own group already being stopped, are
/// left to that. Windows needs none of this: the run's Job Object ends everything it started.
pub async fn stop_escaped(
    scratch: &std::path::Path,
    group: Option<u32>,
    within: &std::path::Path,
    grace: Duration,
) -> Vec<String> {
    #[cfg(unix)]
    {
        let found = escaped(scratch, group, within).await;
        if found.is_empty() {
            return Vec::new();
        }
        let marks: Vec<(u32, Mark)> = found.iter().map(|(pid, _, m)| (*pid, m.clone())).collect();
        stop_pids(&marks, grace).await;
        found
            .into_iter()
            .map(|(pid, cmd, _)| {
                let cmd: String = cmd.split_whitespace().collect::<Vec<_>>().join(" ");
                let cmd: String = cmd.chars().take(120).collect();
                if cmd.is_empty() {
                    format!("a process (pid {pid})")
                } else {
                    format!("{cmd} (pid {pid})")
                }
            })
            .collect()
    }
    #[cfg(not(unix))]
    {
        let _ = (scratch, group, within, grace);
        Vec::new()
    }
}

/// A shared helper a run may have started first but others use too, never stopped at a run's
/// end: build caches and daemons (sccache, Gradle, Kotlin), watchman, ssh connections, terminal
/// multiplexers, adb, and browsers and editors opened through the desktop.
pub fn shared_helper(command: &str) -> bool {
    const PROGRAMS: [&str; 22] = [
        "sccache",
        "watchman",
        "ssh",
        "ssh-agent",
        "gpg-agent",
        "tmux",
        "screen",
        "adb",
        "dbus-daemon",
        "code",
        "cursor",
        "chrome",
        "google-chrome",
        "chromium",
        "chromium-browser",
        "firefox",
        "brave",
        "msedge",
        "safari",
        "bazel",
        "buck2",
        "nx",
    ];
    const MARKERS: [&str; 6] = [
        "GradleDaemon",
        "KotlinCompileDaemon",
        "kotlin-daemon",
        ".app/Contents/MacOS/",
        "sccache",
        "nx/src/daemon",
    ];
    let first = command.split_whitespace().next().unwrap_or("");
    let program = first.rsplit(['/', '\\']).next().unwrap_or(first);
    let program = program.strip_suffix(".exe").unwrap_or(program);
    PROGRAMS.contains(&program) || MARKERS.iter().any(|m| command.contains(m))
}

/// How long one `ps` or `lsof` may take before the search gives up on it (macOS; Linux reads
/// `/proc`).
#[cfg(all(unix, not(target_os = "linux")))]
const LIST_TIMEOUT: Duration = Duration::from_secs(5);

/// Run a listing program (by absolute path, not whatever the login `PATH` has), its output, or
/// nothing if it cannot run or takes too long.
#[cfg(all(unix, not(target_os = "linux")))]
async fn listing(program: &str, args: &[&str]) -> Option<String> {
    let out = tokio::time::timeout(LIST_TIMEOUT, command(program).args(args).output())
        .await
        .ok()?
        .ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// How a found process is recognised again before each signal, so a reused pid is never
/// signalled.
#[cfg(unix)]
#[derive(Debug, Clone, PartialEq)]
enum Mark {
    /// Its environment holds this entry (`CODE_AUTOMATA_SCRATCH=<folder>`).
    Env(String),
    /// Its start time as `ps -o lstart` prints it (macOS, a process whose environment is not
    /// shown).
    #[cfg(not(target_os = "linux"))]
    Started(String),
}

/// This user's processes, other than this one and members of `group`, whose environment names
/// `scratch` (`CODE_AUTOMATA_SCRATCH=<folder>`), whose working folder is inside `within`, and
/// that are no shared helper, with their command lines and how to recognise each again (on
/// macOS, also some whose environment is not shown: [`macos_escaped`]).
#[cfg(unix)]
async fn escaped(
    scratch: &std::path::Path,
    group: Option<u32>,
    within: &std::path::Path,
) -> Vec<(u32, String, Mark)> {
    let needle = format!("{SCRATCH_ENV}={}", scratch.display());
    let needle = needle.as_str();
    let within = std::fs::canonicalize(within).unwrap_or_else(|_| within.to_path_buf());
    #[cfg(target_os = "linux")]
    {
        let needle = needle.to_string();
        let me = std::process::id();
        // A walk of /proc, off the async runtime.
        tokio::task::spawn_blocking(move || {
            let mut found = Vec::new();
            let Ok(dir) = std::fs::read_dir("/proc") else {
                return found;
            };
            for entry in dir.flatten() {
                let Some(pid) = entry
                    .file_name()
                    .to_str()
                    .and_then(|n| n.parse::<u32>().ok())
                else {
                    continue;
                };
                if pid == me || !linux_carries(pid, &needle) {
                    continue;
                }
                let stat = std::fs::read_to_string(entry.path().join("stat")).unwrap_or_default();
                let mut after = stat.rsplit_once(')').map(|(_, r)| r.split_whitespace());
                let state = after.as_mut().and_then(|w| w.next());
                let pgid = after
                    .as_mut()
                    .and_then(|w| w.nth(1))
                    .and_then(|p| p.parse::<u32>().ok());
                if state == Some("Z") || (group.is_some() && pgid == group) {
                    continue;
                }
                let inside = std::fs::read_link(entry.path().join("cwd"))
                    .is_ok_and(|cwd| cwd.starts_with(&within));
                let cmd = std::fs::read(entry.path().join("cmdline")).unwrap_or_default();
                let cmd = String::from_utf8_lossy(&cmd).replace('\0', " ");
                if inside && !shared_helper(&cmd) {
                    found.push((pid, cmd.trim().to_string(), Mark::Env(needle.clone())));
                }
            }
            found
        })
        .await
        .unwrap_or_default()
    }
    #[cfg(not(target_os = "linux"))]
    {
        macos_escaped(scratch, needle, group, &within).await
    }
}

/// macOS, from one `ps -E` listing (which adds the environment to each command, one word per
/// variable): the processes whose environment holds `needle`; and, since macOS 26 shows no
/// environment for some processes (system binaries such as `/bin/sleep`), those whose
/// environment is not shown that started since `scratch` was made (the run's start) and were
/// adopted by launchd (pid 1: the parent that started them is gone, as the run's are once its
/// group is stopped) or started by a process already chosen. A process whose parent lives, such
/// as a shell the user opened in the worktree, is never chosen that way. Then only those whose
/// working folder is inside `within` and that are no shared helper.
#[cfg(all(unix, not(target_os = "linux")))]
async fn macos_escaped(
    scratch: &std::path::Path,
    needle: &str,
    group: Option<u32>,
    within: &std::path::Path,
) -> Vec<(u32, String, Mark)> {
    let mut found = Vec::new();
    // One word per variable: a scratch folder with a space in its path cannot be matched.
    let by_env = !needle.contains(char::is_whitespace);
    if !by_env {
        log::warn!("{needle}: a path with a space; only processes started since are looked for");
    }
    // `etime` counts whole seconds: a second's slack. No creation time, no such processes.
    let limit = std::fs::metadata(scratch)
        .and_then(|m| m.created())
        .ok()
        .and_then(|c| c.elapsed().ok())
        .map(|age| age.as_secs() + 1);
    let me = std::process::id();
    let uid = nix::unistd::getuid().as_raw();
    let Some(list) = listing(
        "/bin/ps",
        &[
            "-E",
            "-ww",
            "-A",
            "-o",
            "pid=,ppid=,pgid=,uid=,stat=,etime=,lstart=,command=",
        ],
    )
    .await
    else {
        return found;
    };
    let mut rows = Vec::new();
    for line in list.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        // Six columns, the start time's five words, then the command and its environment.
        if words.len() < 12 {
            continue;
        }
        let num = |i: usize| words[i].parse::<u32>().ok();
        let (Some(pid), Some(ppid), Some(pgid), Some(owner)) = (num(0), num(1), num(2), num(3))
        else {
            continue;
        };
        if pid == me || owner != uid || group == Some(pgid) || words[4].starts_with('Z') {
            continue;
        }
        let rest = &words[11..];
        let carries = by_env && rest.contains(&needle);
        // Every run's processes inherit a HOME: without one, ps shows no environment for it.
        let hidden = !rest.iter().any(|w| w.starts_with("HOME="));
        let young = limit.is_some_and(|l| etime_secs(words[5]).is_some_and(|e| e <= l));
        if carries || (hidden && young) {
            rows.push(PsRow {
                pid,
                ppid,
                started: words[6..11].join(" "),
                carries,
            });
        }
    }
    let chosen = chosen_rows(&rows);
    for row in rows.into_iter().filter(|r| chosen.contains(&r.pid)) {
        if !cwd_inside(row.pid, within).await {
            continue;
        }
        // The command alone, without the environment.
        let pid = row.pid.to_string();
        let cmd = listing("/bin/ps", &["-ww", "-o", "command=", "-p", &pid])
            .await
            .map(|o| o.trim().to_string())
            .unwrap_or_default();
        if shared_helper(&cmd) {
            continue;
        }
        let mark = if row.carries {
            Mark::Env(needle.to_string())
        } else {
            Mark::Started(row.started)
        };
        found.push((row.pid, cmd, mark));
    }
    found
}

/// A process `ps` listed that may be one the run left running: it carries the run's scratch
/// folder in its environment, or shows no environment and started since the run began.
#[cfg(all(unix, not(target_os = "linux")))]
struct PsRow {
    pid: u32,
    ppid: u32,
    started: String,
    carries: bool,
}

/// Which of `rows` the run left running: those carrying its folder, then, of the rest, those
/// adopted by launchd (pid 1) or started by one already chosen, until none is added.
#[cfg(all(unix, not(target_os = "linux")))]
fn chosen_rows(rows: &[PsRow]) -> std::collections::HashSet<u32> {
    let mut chosen: std::collections::HashSet<u32> =
        rows.iter().filter(|r| r.carries).map(|r| r.pid).collect();
    loop {
        let more: Vec<u32> = rows
            .iter()
            .filter(|r| !chosen.contains(&r.pid) && (r.ppid == 1 || chosen.contains(&r.ppid)))
            .map(|r| r.pid)
            .collect();
        if more.is_empty() {
            return chosen;
        }
        chosen.extend(more);
    }
}

/// Whether `pid`'s working folder is inside `within` (macOS, from `lsof`).
#[cfg(all(unix, not(target_os = "linux")))]
async fn cwd_inside(pid: u32, within: &std::path::Path) -> bool {
    let pid = pid.to_string();
    listing("/usr/sbin/lsof", &["-a", "-p", &pid, "-d", "cwd", "-Fn"])
        .await
        .and_then(|out| {
            out.lines()
                .find_map(|l| l.strip_prefix('n').map(String::from))
        })
        .is_some_and(|c| std::path::Path::new(&c).starts_with(within))
}

/// `ps`'s elapsed time (`[[dd-]hh:]mm:ss`) in seconds.
#[cfg(all(unix, not(target_os = "linux")))]
fn etime_secs(text: &str) -> Option<u64> {
    let (days, rest) = match text.split_once('-') {
        Some((d, r)) => (d.parse::<u64>().ok()?, r),
        None => (0, text),
    };
    let mut secs = 0u64;
    for part in rest.split(':') {
        secs = secs * 60 + part.parse::<u64>().ok()?;
    }
    Some(days * 86_400 + secs)
}

/// Whether `pid`'s environment holds `needle` as a whole entry (Linux).
#[cfg(target_os = "linux")]
fn linux_carries(pid: u32, needle: &str) -> bool {
    std::fs::read(format!("/proc/{pid}/environ"))
        .is_ok_and(|env| env.split(|b| *b == 0).any(|v| v == needle.as_bytes()))
}

/// Whether `pid` is still the live process `mark` recognises, so a reused pid is never
/// signalled.
#[cfg(unix)]
async fn still_ours(pid: u32, mark: &Mark) -> bool {
    let needle = match mark {
        Mark::Env(needle) => needle.as_str(),
        #[cfg(not(target_os = "linux"))]
        Mark::Started(started) => {
            let pid = pid.to_string();
            return listing("/bin/ps", &["-o", "stat=,lstart=", "-p", &pid])
                .await
                .is_some_and(|out| {
                    let words: Vec<&str> = out.split_whitespace().collect();
                    words.len() == 6
                        && !words[0].starts_with('Z')
                        && words[1..].join(" ") == *started
                });
        }
    };
    #[cfg(target_os = "linux")]
    {
        let zombie = std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|s| {
                s.rsplit_once(')')
                    .map(|(_, r)| r.trim_start().starts_with('Z'))
            })
            .unwrap_or(true);
        !zombie && linux_carries(pid, needle)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let pid = pid.to_string();
        listing(
            "/bin/ps",
            &["-E", "-ww", "-o", "stat=,command=", "-p", &pid],
        )
        .await
        .is_some_and(|out| {
            let mut words = out.split_whitespace();
            words.next().is_some_and(|stat| !stat.starts_with('Z')) && words.any(|w| w == needle)
        })
    }
}

/// SIGTERM to each, then SIGKILL to whichever still lives after `grace`. A pid is dropped once it
/// is seen gone, and checked to still be the same process before either signal.
#[cfg(unix)]
async fn stop_pids(pids: &[(u32, Mark)], grace: Duration) {
    use nix::sys::signal::{Signal, kill};
    use nix::unistd::Pid;
    use tokio::time::Instant;

    let signal = |p: u32, s: Signal| {
        if let Ok(raw) = i32::try_from(p) {
            let _ = kill(Pid::from_raw(raw), s);
        }
    };
    let mut alive: Vec<&(u32, Mark)> = Vec::new();
    for entry in pids {
        if still_ours(entry.0, &entry.1).await {
            signal(entry.0, Signal::SIGTERM);
            alive.push(entry);
        }
    }
    let deadline = Instant::now() + grace;
    while !alive.is_empty() {
        tokio::time::sleep(Duration::from_millis(50)).await;
        let mut left = Vec::new();
        for entry in alive {
            if still_ours(entry.0, &entry.1).await {
                left.push(entry);
            }
        }
        alive = left;
        if Instant::now() >= deadline {
            for entry in alive {
                signal(entry.0, Signal::SIGKILL);
            }
            return;
        }
    }
}

/// The shell that runs a user's command line: `sh -c` on Unix, `cmd /D /S /C` on Windows.
pub(crate) fn shell_command(line: &str) -> Command {
    #[cfg(unix)]
    {
        let mut cmd = command("sh");
        cmd.arg("-c").arg(line);
        cmd
    }
    #[cfg(windows)]
    {
        // cmd does not parse arguments the way the C runtime does, so the line is passed raw.
        // With /S, cmd strips exactly the outer quotes and runs the rest as written. /D skips
        // AutoRun commands from the registry.
        // %ComSpec% rather than a PATH lookup: checks run with the user's PATH, which need not
        // include System32. A command line is limited to about 8191 characters.
        let comspec = std::env::var_os("ComSpec").unwrap_or_else(|| "cmd.exe".into());
        let mut cmd = command(comspec);
        cmd.args(["/D", "/S", "/C"]).raw_arg(format!("\"{line}\""));
        cmd
    }
}

/// An agent run's own scratch folder, named to it as `CODE_AUTOMATA_SCRATCH` and removed with
/// everything in it when this is dropped (the run ended, or never started), so scratch copies do
/// not pile up in the system temp folder. It sits there under a short name (`ca-<8 characters>`).
///
/// It is not the run's `TMPDIR`: a process the run starts that outlives it (a dev server, an nx
/// or turbo daemon) would keep a temp folder that no longer exists, and Node, for one, then fails
/// every temp file (`ENOENT`). Tools keep the user's temp folder; only the agent's own scratch
/// files go here, as the dev prompt asks.
///
/// Its path is written to `marker` (beside the run's log) while it exists, so a crash's leftover
/// is found and removed when the project is next opened ([`sweep_scratch`]). A leftover whose
/// marker went with its task (deleted after a crash), or in a project never opened again, stays
/// in the temp folder for the OS to clear.
pub struct Scratch {
    dir: std::path::PathBuf,
    marker: Option<std::path::PathBuf>,
}

/// What a scratch folder's name starts with.
const SCRATCH_PREFIX: &str = "ca-";

/// The variable that names an agent run's scratch folder.
pub const SCRATCH_ENV: &str = "CODE_AUTOMATA_SCRATCH";

/// The suffix of a scratch folder's marker file.
pub const SCRATCH_MARKER_SUFFIX: &str = ".scratch";

impl Scratch {
    /// A new, empty folder only the user can enter.
    pub fn create(marker: Option<&std::path::Path>) -> io::Result<Scratch> {
        let base = std::env::temp_dir();
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        let mut tries = 0;
        let dir = loop {
            let dir = base.join(format!("{SCRATCH_PREFIX}{}", crate::util::random_base36(8)));
            match builder.create(&dir) {
                Ok(()) => break dir,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && tries < 5 => tries += 1,
                Err(e) => return Err(e),
            }
        };
        let scratch = Scratch {
            dir,
            marker: marker.map(std::path::Path::to_path_buf),
        };
        if let Some(m) = &scratch.marker {
            if let Some(parent) = m.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(m, scratch.dir.to_string_lossy().as_bytes())?;
        }
        Ok(scratch)
    }

    pub fn path(&self) -> &std::path::Path {
        &self.dir
    }

    /// Name this folder to `cmd` (`CODE_AUTOMATA_SCRATCH`).
    pub fn apply(&self, cmd: &mut Command) {
        cmd.env(SCRATCH_ENV, &self.dir);
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let dir = std::mem::take(&mut self.dir);
        let marker = self.marker.take();
        let remove = move || {
            if let Err(e) = std::fs::remove_dir_all(&dir)
                && e.kind() != io::ErrorKind::NotFound
            {
                // A file still open on Windows, say; the next open's sweep tries again.
                log::warn!("could not remove {}: {e}", dir.display());
                return;
            }
            if let Some(m) = &marker {
                let _ = std::fs::remove_file(m);
            }
        };
        // A large folder must not block the async runtime.
        match tokio::runtime::Handle::try_current() {
            Ok(rt) => drop(rt.spawn_blocking(remove)),
            Err(_) => remove(),
        }
    }
}

/// Remove the scratch folder a crash left, named by `marker`, and the marker. Only a folder
/// directly in the system temp folder with a scratch folder's name is ever removed, whatever the
/// marker says.
pub fn sweep_scratch(marker: &std::path::Path) {
    let Ok(text) = std::fs::read_to_string(marker) else {
        return;
    };
    let dir = std::path::PathBuf::from(text.trim());
    let ours = dir.parent() == Some(std::env::temp_dir().as_path())
        && dir
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with(SCRATCH_PREFIX) && n.len() == SCRATCH_PREFIX.len() + 8);
    if ours {
        let _ = std::fs::remove_dir_all(&dir);
    }
    if !ours || !dir.exists() {
        let _ = std::fs::remove_file(marker);
    }
}

#[cfg(test)]
mod tests {
    use super::shared_helper;

    #[test]
    fn shared_helpers_are_known_by_program_or_marker_and_dev_servers_are_not() {
        for helper in [
            "sccache",
            "/home/u/.cargo/bin/sccache --start-server",
            "/usr/bin/ssh -fN -o ControlMaster=auto git@github.com",
            "watchman --foreground",
            "tmux new -d",
            "java -Xmx2g org.gradle.launcher.daemon.bootstrap.GradleDaemon 8.5",
            "java -cp k.jar org.jetbrains.kotlin.daemon.KotlinCompileDaemon",
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "/usr/bin/google-chrome --no-first-run",
        ] {
            assert!(shared_helper(helper), "{helper}");
        }
        for server in [
            "node /w/node_modules/.bin/webpack serve --port 3000",
            "/usr/bin/python3 -m http.server 8000",
            "npm run dev",
            "cargo run --bin api",
        ] {
            assert!(!shared_helper(server), "{server}");
        }
    }
}

#[cfg(all(test, unix, not(target_os = "linux")))]
mod macos_tests {
    use super::*;

    fn row(pid: u32, ppid: u32, carries: bool) -> PsRow {
        PsRow {
            pid,
            ppid,
            started: String::new(),
            carries,
        }
    }

    #[test]
    fn chooses_carriers_adopted_processes_and_what_they_started() {
        let rows = [
            row(10, 4000, true), // carries the folder, its parent alive
            row(11, 10, false),  // started by it, environment not shown
            row(12, 11, false),  // and by that one
            row(20, 1, false),   // adopted by launchd: its parent left with the run
            row(21, 20, false),
            row(30, 5000, false), // a parent that lives and was not chosen: a user's shell
            row(31, 30, false),
        ];
        let mut chosen: Vec<u32> = chosen_rows(&rows).into_iter().collect();
        chosen.sort();
        assert_eq!(chosen, [10, 11, 12, 20, 21]);
    }

    #[test]
    fn reads_ps_elapsed_times() {
        assert_eq!(etime_secs("00:07"), Some(7));
        assert_eq!(etime_secs("28:10"), Some(28 * 60 + 10));
        assert_eq!(etime_secs("01:02:03"), Some(3723));
        assert_eq!(etime_secs("2-01:02:03"), Some(2 * 86_400 + 3723));
        assert_eq!(etime_secs("x"), None);
    }
}
