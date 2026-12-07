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

/// What a run left running outside its process group: processes of this user whose environment
/// still names the run's scratch folder (`CODE_AUTOMATA_SCRATCH`), such as a dev server started
/// with `setsid` or Node's `detached: true`, which outlive the group's stop. They are stopped the
/// same way (SIGTERM, then SIGKILL after `grace`); returns what each was ("node serve.js (pid
/// 4121)"). Members of `group`, the agent's own group already being stopped, are left to that.
/// Windows needs none of this: the run's Job Object ends everything it started.
pub async fn stop_escaped(
    scratch: &std::path::Path,
    group: Option<u32>,
    grace: Duration,
) -> Vec<String> {
    #[cfg(unix)]
    {
        let found = escaped(scratch, group).await;
        if found.is_empty() {
            return Vec::new();
        }
        let pids: Vec<u32> = found.iter().map(|(pid, _)| *pid).collect();
        stop_pids(&pids, grace).await;
        found
            .into_iter()
            .map(|(pid, cmd)| {
                let cmd: String = cmd.chars().take(120).collect();
                format!("{cmd} (pid {pid})")
            })
            .collect()
    }
    #[cfg(not(unix))]
    {
        let _ = (scratch, group, grace);
        Vec::new()
    }
}

/// This user's processes, other than this one and members of `group`, whose environment holds
/// `CODE_AUTOMATA_SCRATCH=<scratch>`, with their command lines.
#[cfg(unix)]
async fn escaped(scratch: &std::path::Path, group: Option<u32>) -> Vec<(u32, String)> {
    let needle = format!("{SCRATCH_ENV}={}", scratch.display());
    let me = std::process::id();
    let mut found = Vec::new();
    #[cfg(target_os = "linux")]
    {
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
            if pid == me {
                continue;
            }
            // Only the user's own processes can be read; the others are skipped.
            let Ok(env) = std::fs::read(entry.path().join("environ")) else {
                continue;
            };
            if !env.split(|b| *b == 0).any(|v| v == needle.as_bytes()) {
                continue;
            }
            let stat = std::fs::read_to_string(entry.path().join("stat")).unwrap_or_default();
            let pgid = stat
                .rsplit_once(')')
                .and_then(|(_, rest)| rest.split_whitespace().nth(2))
                .and_then(|p| p.parse::<u32>().ok());
            if group.is_some() && pgid == group {
                continue;
            }
            let cmd = std::fs::read(entry.path().join("cmdline")).unwrap_or_default();
            let cmd = String::from_utf8_lossy(&cmd).replace('\0', " ");
            found.push((pid, cmd.trim().to_string()));
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        // macOS: `ps -E` adds the environment of the user's own processes to their command.
        let Ok(out) = command("ps")
            .args(["-E", "-ww", "-A", "-o", "pid=,pgid=,command="])
            .output()
            .await
        else {
            return found;
        };
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let mut words = line.split_whitespace();
            let (Some(pid), Some(pgid)) = (
                words.next().and_then(|w| w.parse::<u32>().ok()),
                words.next().and_then(|w| w.parse::<u32>().ok()),
            ) else {
                continue;
            };
            if pid == me || group == Some(pgid) || !words.any(|w| w == needle) {
                continue;
            }
            // The command alone, without the environment.
            let cmd = command("ps")
                .args(["-ww", "-o", "command=", "-p", &pid.to_string()])
                .output()
                .await
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .unwrap_or_default();
            found.push((pid, cmd));
        }
    }
    found
}

/// SIGTERM to each, then SIGKILL to whichever still lives after `grace`.
#[cfg(unix)]
async fn stop_pids(pids: &[u32], grace: Duration) {
    use nix::sys::signal::{Signal, kill};
    use nix::unistd::Pid;
    use tokio::time::Instant;

    let pid = |p: &u32| i32::try_from(*p).ok().map(Pid::from_raw);
    for p in pids.iter().filter_map(pid) {
        let _ = kill(p, Signal::SIGTERM);
    }
    let deadline = Instant::now() + grace;
    loop {
        let alive: Vec<Pid> = pids
            .iter()
            .filter_map(pid)
            .filter(|p| kill(*p, None).is_ok())
            .collect();
        if alive.is_empty() {
            return;
        }
        if Instant::now() >= deadline {
            for p in alive {
                let _ = kill(p, Signal::SIGKILL);
            }
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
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
