//! "Open in terminal": a terminal window at a task's worktree (the task folder in a workspace).
//!
//! The terminal is the one chosen in the app settings (`AppSettings::terminal`) when it is
//! installed, else the first one found. Each opens the folder its own way:
//!
//! * macOS: Terminal, iTerm and Warp with `open -a <app> <folder>`; Ghostty, WezTerm and kitty
//!   start a new instance given the folder (`open -na <app> --args …`).
//! * Windows: Windows Terminal (`wt -d <folder>`), else PowerShell in a new console window (the
//!   app's child processes otherwise get none).
//! * Linux: the chosen terminal with its working-directory flag, else `x-terminal-emulator` started
//!   in the folder.
//!
//! "Log in" runs a CLI's login command in such a terminal (`launch_command_for`), which stays open
//! when the command ends: PowerShell with `-NoExit` on Windows; elsewhere `sh -c` ending in "Press
//! Enter to close", given to the terminal's command flag, or for Terminal and iTerm (which take no
//! command) a throwaway owner-only `.command` script handed to `open -a`, which removes itself;
//! an AppleScript would make macOS ask for permission to control the terminal. Warp takes neither,
//! so the next terminal found is used.

use std::path::{Path, PathBuf};

use ca_core::agent::Binaries;
use ca_core::agent::login::{ps_quote, sh_quote};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TerminalId {
    Terminal,
    Iterm,
    Ghostty,
    Warp,
    Wezterm,
    Kitty,
    WindowsTerminal,
    Powershell,
    Gnome,
    Konsole,
    Alacritty,
    Default,
}

impl TerminalId {
    pub fn label(self) -> &'static str {
        match self {
            TerminalId::Terminal => "Terminal",
            TerminalId::Iterm => "iTerm",
            TerminalId::Ghostty => "Ghostty",
            TerminalId::Warp => "Warp",
            TerminalId::Wezterm => "WezTerm",
            TerminalId::Kitty => "kitty",
            TerminalId::WindowsTerminal => "Windows Terminal",
            TerminalId::Powershell => "PowerShell",
            TerminalId::Gnome => "GNOME Terminal",
            TerminalId::Konsole => "Konsole",
            TerminalId::Alacritty => "Alacritty",
            TerminalId::Default => "Default terminal",
        }
    }

    /// The terminals this system can have, in the order they are offered.
    pub fn for_this_os() -> &'static [TerminalId] {
        if cfg!(target_os = "macos") {
            &[
                TerminalId::Terminal,
                TerminalId::Iterm,
                TerminalId::Ghostty,
                TerminalId::Warp,
                TerminalId::Wezterm,
                TerminalId::Kitty,
            ]
        } else if cfg!(windows) {
            &[TerminalId::WindowsTerminal, TerminalId::Powershell]
        } else {
            &[
                TerminalId::Default,
                TerminalId::Gnome,
                TerminalId::Konsole,
                TerminalId::Kitty,
                TerminalId::Wezterm,
                TerminalId::Alacritty,
            ]
        }
    }
}

/// `native.ts`'s `Terminal`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Terminal {
    pub id: TerminalId,
    pub label: &'static str,
    pub available: bool,
}

/// How to start a terminal at a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    pub program: PathBuf,
    pub args: Vec<String>,
    /// Start the program in the folder (for terminals that open where they are started).
    pub cwd: bool,
    /// Windows: give it a console window of its own.
    pub new_console: bool,
}

/// macOS app bundles, by terminal.
fn mac_bundle(id: TerminalId) -> &'static [&'static str] {
    match id {
        TerminalId::Terminal => &[
            "/System/Applications/Utilities/Terminal.app",
            "/Applications/Utilities/Terminal.app",
        ],
        TerminalId::Iterm => &["/Applications/iTerm.app"],
        TerminalId::Ghostty => &["/Applications/Ghostty.app"],
        TerminalId::Warp => &["/Applications/Warp.app"],
        TerminalId::Wezterm => &["/Applications/WezTerm.app"],
        TerminalId::Kitty => &["/Applications/kitty.app"],
        _ => &[],
    }
}

/// How `id` opens `folder` here, if it is installed. `exists` and `search` are the file system
/// and the `PATH` (replaced in tests).
pub fn launch_for(
    id: TerminalId,
    folder: &Path,
    exists: &dyn Fn(&Path) -> bool,
    search: &dyn Fn(&str) -> Option<PathBuf>,
) -> Option<Launch> {
    let dir = folder.to_string_lossy().into_owned();
    let launch = |program: PathBuf, args: Vec<String>| Launch {
        program,
        args,
        cwd: false,
        new_console: false,
    };
    if cfg!(target_os = "macos") {
        let bundle = mac_bundle(id).iter().map(Path::new).find(|p| exists(p))?;
        let bundle = bundle.to_string_lossy().into_owned();
        let open = PathBuf::from("/usr/bin/open");
        let args = match id {
            TerminalId::Ghostty => vec![
                "-na".into(),
                bundle,
                "--args".into(),
                format!("--working-directory={dir}"),
            ],
            TerminalId::Wezterm => vec![
                "-na".into(),
                bundle,
                "--args".into(),
                "start".into(),
                "--cwd".into(),
                dir,
            ],
            TerminalId::Kitty => vec![
                "-na".into(),
                bundle,
                "--args".into(),
                "--directory".into(),
                dir,
            ],
            _ => vec!["-a".into(), bundle, dir],
        };
        return Some(launch(open, args));
    }
    if cfg!(windows) {
        return match id {
            TerminalId::WindowsTerminal => {
                search("wt").map(|wt| launch(wt, vec!["-d".into(), wt_arg(&dir)]))
            }
            TerminalId::Powershell => {
                search("pwsh")
                    .or_else(|| search("powershell"))
                    .map(|ps| Launch {
                        program: ps,
                        args: vec!["-NoExit".into()],
                        cwd: true,
                        new_console: true,
                    })
            }
            _ => None,
        };
    }
    let (name, args): (&str, Vec<String>) = match id {
        TerminalId::Default => ("x-terminal-emulator", vec![]),
        TerminalId::Gnome => ("gnome-terminal", vec![format!("--working-directory={dir}")]),
        TerminalId::Konsole => ("konsole", vec!["--workdir".into(), dir]),
        TerminalId::Kitty => ("kitty", vec!["--directory".into(), dir]),
        TerminalId::Wezterm => ("wezterm", vec!["start".into(), "--cwd".into(), dir]),
        TerminalId::Alacritty => ("alacritty", vec!["--working-directory".into(), dir]),
        _ => return None,
    };
    search(name).map(|program| Launch {
        program,
        args,
        // Each also starts in the folder, for terminals that ignore the flag.
        cwd: true,
        new_console: false,
    })
}

fn system_exists(p: &Path) -> bool {
    p.exists()
}

/// The terminals of this system and whether each is installed.
pub fn detect(bins: &Binaries) -> Vec<Terminal> {
    let here = Path::new(".");
    TerminalId::for_this_os()
        .iter()
        .map(|&id| Terminal {
            id,
            label: id.label(),
            available: launch_for(id, here, &system_exists, &|n| bins.search(n)).is_some(),
        })
        .collect()
}

/// Open `folder` in `chosen` if it is installed, else in the first terminal found.
pub async fn open(
    chosen: Option<TerminalId>,
    folder: &Path,
    bins: &Binaries,
) -> Result<(), String> {
    let search = |n: &str| bins.search(n);
    let launch = chosen
        .into_iter()
        .chain(TerminalId::for_this_os().iter().copied())
        .find_map(|id| launch_for(id, folder, &system_exists, &search))
        .ok_or_else(|| "no terminal app was found".to_string())?;
    spawn(&launch, folder, bins, &[])
}

/// How to run a command in a terminal: the launch, and for macOS's Terminal and iTerm the script
/// to write first (its path is in the launch's arguments).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandLaunch {
    pub launch: Launch,
    pub script: Option<(PathBuf, String)>,
}

/// How `id` runs `command` (the program, then its arguments) at `folder`, leaving the window open
/// when it ends, if it is installed and can run one. `script` is where a `.command` script would
/// go (macOS Terminal and iTerm).
pub fn launch_command_for(
    id: TerminalId,
    folder: &Path,
    command: &[String],
    env_remove: &[String],
    script: &Path,
    exists: &dyn Fn(&Path) -> bool,
    search: &dyn Fn(&str) -> Option<PathBuf>,
) -> Option<CommandLaunch> {
    let dir = folder.to_string_lossy().into_owned();
    let plain = |launch: Launch| {
        Some(CommandLaunch {
            launch,
            script: None,
        })
    };
    if cfg!(windows) {
        let ps = search("pwsh").or_else(|| search("powershell"))?;
        let ps_args = vec![
            "-NoExit".to_string(),
            "-Command".to_string(),
            powershell_line(command),
        ];
        return match id {
            TerminalId::WindowsTerminal => {
                let wt = search("wt")?;
                let mut args = vec!["-d".to_string(), dir, ps.to_string_lossy().into_owned()];
                args.extend(ps_args);
                plain(Launch {
                    program: wt,
                    args: args.iter().map(|a| wt_arg(a)).collect(),
                    cwd: false,
                    new_console: false,
                })
            }
            TerminalId::Powershell => plain(Launch {
                program: ps,
                args: ps_args,
                cwd: true,
                new_console: true,
            }),
            _ => None,
        };
    }
    let line = sh_line(command, env_remove);
    let sh = |before: &[&str]| -> Vec<String> {
        before
            .iter()
            .map(|a| a.to_string())
            .chain(["sh".to_string(), "-c".to_string(), line.clone()])
            .collect()
    };
    if cfg!(target_os = "macos") {
        let bundle = mac_bundle(id).iter().map(Path::new).find(|p| exists(p))?;
        let bundle = bundle.to_string_lossy().into_owned();
        let open = PathBuf::from("/usr/bin/open");
        let launch = |args: Vec<String>| Launch {
            program: open.clone(),
            args,
            cwd: false,
            new_console: false,
        };
        let head = |rest: Vec<String>| -> Vec<String> {
            ["-na".to_string(), bundle.clone(), "--args".to_string()]
                .into_iter()
                .chain(rest)
                .collect()
        };
        return match id {
            TerminalId::Terminal | TerminalId::Iterm => {
                let text = format!(
                    "#!/bin/sh\nrm -f \"$0\"\ncd {} || exit 1\n{line}\n",
                    sh_quote(&dir)
                );
                Some(CommandLaunch {
                    launch: launch(vec![
                        "-a".into(),
                        bundle.clone(),
                        script.to_string_lossy().into_owned(),
                    ]),
                    script: Some((script.to_path_buf(), text)),
                })
            }
            TerminalId::Ghostty => plain(launch(head(
                [format!("--working-directory={dir}"), "-e".into()]
                    .into_iter()
                    .chain(sh(&[]))
                    .collect(),
            ))),
            TerminalId::Wezterm => plain(launch(head(
                ["start".into(), "--cwd".into(), dir.clone(), "--".into()]
                    .into_iter()
                    .chain(sh(&[]))
                    .collect(),
            ))),
            TerminalId::Kitty => plain(launch(head(
                ["--directory".into(), dir.clone()]
                    .into_iter()
                    .chain(sh(&[]))
                    .collect(),
            ))),
            _ => None,
        };
    }
    let (name, args): (&str, Vec<String>) = match id {
        TerminalId::Default => ("x-terminal-emulator", sh(&["-e"])),
        TerminalId::Gnome => (
            "gnome-terminal",
            sh(&[format!("--working-directory={dir}").as_str(), "--"]),
        ),
        TerminalId::Konsole => ("konsole", sh(&["--workdir", dir.as_str(), "-e"])),
        TerminalId::Kitty => ("kitty", sh(&["--directory", dir.as_str()])),
        TerminalId::Wezterm => ("wezterm", sh(&["start", "--cwd", dir.as_str(), "--"])),
        TerminalId::Alacritty => (
            "alacritty",
            sh(&["--working-directory", dir.as_str(), "-e"]),
        ),
        _ => return None,
    };
    search(name).and_then(|program| {
        plain(Launch {
            program,
            args,
            cwd: true,
            new_console: false,
        })
    })
}

/// The command for `sh -c`: without the variables the agents go without, then a pause so the
/// window stays open to read.
fn sh_line(command: &[String], env_remove: &[String]) -> String {
    let unset: String = env_remove
        .iter()
        .map(|v| format!("-u {} ", sh_quote(v)))
        .collect();
    let cmd: Vec<String> = command.iter().map(|a| sh_quote(a)).collect();
    let env = if unset.is_empty() {
        String::new()
    } else {
        format!("env {unset}")
    };
    format!(
        "{env}{}; echo; printf 'Press Enter to close. '; read _",
        cmd.join(" ")
    )
}

/// The command for PowerShell's `-Command`: the call operator and each part single-quoted. It
/// holds no `;` of its own (Windows Terminal reads one as the start of its next command; one in a
/// path is escaped by `wt_arg`).
fn powershell_line(command: &[String]) -> String {
    let parts: Vec<String> = command.iter().map(|a| ps_quote(a)).collect();
    format!("& {}", parts.join(" "))
}

/// An argument for Windows Terminal, which splits its command line at a bare `;`.
fn wt_arg(text: &str) -> String {
    text.replace(';', r"\;")
}

/// Whether a launch's standard streams go nowhere. A shell in a console window of its own keeps
/// them: with NUL input PowerShell leaves `-NoExit` as soon as its command ends, and the CLI could
/// print no sign-in link and read no code. The app has no streams of its own, so the new console's
/// are used.
fn quiet(launch: &Launch) -> bool {
    !launch.new_console
}

/// Run `command` (the program, then its arguments) in `chosen` if it can, else in the first
/// terminal found that can, at `folder`, leaving the window open when it ends.
pub async fn run_command(
    chosen: Option<TerminalId>,
    folder: &Path,
    command: &[String],
    env_remove: &[String],
    bins: &Binaries,
) -> Result<(), String> {
    let search = |n: &str| bins.search(n);
    let script = std::env::temp_dir().join(format!(
        "code-automata-login-{}.command",
        &ca_core::util::uuid_v4()[..8]
    ));
    let plan = chosen
        .into_iter()
        .chain(TerminalId::for_this_os().iter().copied())
        .find_map(|id| {
            launch_command_for(
                id,
                folder,
                command,
                env_remove,
                &script,
                &system_exists,
                &search,
            )
        })
        .ok_or_else(|| "no terminal app that can run a command was found".to_string())?;
    if let Some((path, text)) = &plan.script {
        write_script(path, text).map_err(|e| format!("could not write {}: {e}", path.display()))?;
    }
    let started = spawn(&plan.launch, folder, bins, env_remove);
    if started.is_err()
        && let Some((path, _)) = &plan.script
    {
        // Nothing will run it, so nothing would remove it.
        let _ = std::fs::remove_file(path);
    }
    started
}

/// A new owner-only executable file (refused if one is already there).
fn write_script(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o700);
    }
    options.open(path)?.write_all(text.as_bytes())
}

fn spawn(
    launch: &Launch,
    folder: &Path,
    bins: &Binaries,
    env_remove: &[String],
) -> Result<(), String> {
    let mut cmd = ca_core::proc::command(&launch.program);
    cmd.args(&launch.args);
    if quiet(launch) {
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
    }
    if launch.cwd {
        cmd.current_dir(folder);
    }
    if let Some(path) = bins.path_var() {
        cmd.env("PATH", path);
    }
    for var in env_remove {
        cmd.env_remove(var);
    }
    #[cfg(windows)]
    if launch.new_console {
        // `proc::command` hides the console of the app's own children; a shell needs one.
        const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
        cmd.creation_flags(CREATE_NEW_CONSOLE);
    }
    #[cfg(not(windows))]
    let _ = launch.new_console;
    // A terminal stays open after we return; it is not ours to wait for or kill.
    cmd.kill_on_drop(false);
    cmd.spawn()
        .map(drop)
        .map_err(|e| format!("could not start {}: {e}", launch.program.display()))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    #[cfg(target_os = "macos")]
    fn mac_terminals_open_the_folder() {
        let folder = Path::new("/w/task 1");
        let all = |_: &Path| true;
        let none = |_: &str| None;
        let terminal = launch_for(TerminalId::Terminal, folder, &all, &none);
        assert_eq!(
            terminal.map(|l| l.args),
            Some(vec![
                "-a".to_string(),
                "/System/Applications/Utilities/Terminal.app".into(),
                "/w/task 1".into()
            ])
        );
        let ghostty = launch_for(TerminalId::Ghostty, folder, &all, &none);
        assert_eq!(
            ghostty.map(|l| l.args.last().cloned()),
            Some(Some("--working-directory=/w/task 1".into()))
        );
        let nothing = |_: &Path| false;
        assert_eq!(launch_for(TerminalId::Iterm, folder, &nothing, &none), None);
        assert_eq!(launch_for(TerminalId::Konsole, folder, &all, &none), None);
    }

    #[test]
    #[cfg(all(unix, not(target_os = "macos")))]
    fn linux_terminals_get_the_folder_and_start_in_it() {
        let folder = Path::new("/w/t");
        let found = |n: &str| Some(PathBuf::from(format!("/usr/bin/{n}")));
        let gnome = launch_for(TerminalId::Gnome, folder, &|_| false, &found).unwrap();
        assert_eq!(gnome.args, ["--working-directory=/w/t"]);
        assert!(gnome.cwd);
        assert_eq!(
            launch_for(TerminalId::Default, folder, &|_| false, &|_| None),
            None
        );
    }

    #[test]
    #[cfg(windows)]
    fn windows_terminal_or_a_powershell_console() {
        let folder = Path::new(r"C:\w\t");
        let found = |n: &str| Some(PathBuf::from(format!(r"C:\bin\{n}.exe")));
        let wt = launch_for(TerminalId::WindowsTerminal, folder, &|_| false, &found).unwrap();
        assert_eq!(wt.args, ["-d", r"C:\w\t"]);
        let ps = launch_for(TerminalId::Powershell, folder, &|_| false, &found).unwrap();
        assert!(ps.new_console && ps.cwd);
    }

    fn login() -> Vec<String> {
        vec![
            "/opt/my tools/claude".to_string(),
            "auth".into(),
            "login".into(),
        ]
    }

    #[test]
    #[cfg(windows)]
    fn windows_runs_the_login_in_powershell_that_stays_open() {
        let folder = Path::new(r"C:\w\p");
        let found = |n: &str| Some(PathBuf::from(format!(r"C:\bin\{n}.exe")));
        let script = Path::new(r"C:\t\x.command");
        let none = |_: &Path| false;
        let wt = launch_command_for(
            TerminalId::WindowsTerminal,
            folder,
            &login(),
            &[],
            script,
            &none,
            &found,
        )
        .unwrap();
        assert_eq!(wt.script, None);
        assert_eq!(
            wt.launch.args,
            [
                "-d",
                r"C:\w\p",
                r"C:\bin\pwsh.exe",
                "-NoExit",
                "-Command",
                "& '/opt/my tools/claude' 'auth' 'login'"
            ]
        );
        let ps = launch_command_for(
            TerminalId::Powershell,
            folder,
            &login(),
            &[],
            script,
            &none,
            &found,
        )
        .unwrap();
        assert!(ps.launch.new_console && ps.launch.cwd);
        assert_eq!(ps.launch.args[0], "-NoExit");
        // A quote in a path is doubled, and a `;` is escaped for Windows Terminal.
        let quoted = powershell_line(&[r"C:\it's\codex.exe".into(), "login".into()]);
        assert_eq!(quoted, r"& 'C:\it''s\codex.exe' 'login'");
        let semi = launch_command_for(
            TerminalId::WindowsTerminal,
            Path::new(r"C:\w;x"),
            &[r"C:\a;b\codex.exe".to_string(), "login".into()],
            &[],
            script,
            &none,
            &found,
        )
        .unwrap();
        assert_eq!(semi.launch.args[1], r"C:\w\;x");
        assert!(
            semi.launch.args[5].contains(r"a\;b"),
            "{:?}",
            semi.launch.args
        );
        // Its own console keeps its streams; the Windows Terminal launcher needs none.
        assert!(!quiet(&ps.launch));
        assert!(quiet(&wt.launch));
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn mac_terminal_gets_a_script_and_ghostty_a_command() {
        let folder = Path::new("/w/p");
        let script = Path::new("/tmp/x.command");
        let all = |_: &Path| true;
        let none = |_: &str| None;
        let keys = ["ANTHROPIC_API_KEY".to_string()];
        let terminal = launch_command_for(
            TerminalId::Terminal,
            folder,
            &login(),
            &keys,
            script,
            &all,
            &none,
        )
        .unwrap();
        assert_eq!(
            terminal.launch.args,
            [
                "-a",
                "/System/Applications/Utilities/Terminal.app",
                "/tmp/x.command"
            ]
        );
        let (path, text) = terminal.script.unwrap();
        assert_eq!(path, script);
        assert!(
            text.starts_with("#!/bin/sh\nrm -f \"$0\"\ncd '/w/p' || exit 1\n"),
            "{text}"
        );
        assert!(
            text.contains(
                "env -u 'ANTHROPIC_API_KEY' '/opt/my tools/claude' 'auth' 'login'; echo;"
            ),
            "{text}"
        );
        let ghostty = launch_command_for(
            TerminalId::Ghostty,
            folder,
            &login(),
            &[],
            script,
            &all,
            &none,
        )
        .unwrap();
        assert_eq!(ghostty.script, None);
        let args = ghostty.launch.args;
        assert_eq!(
            &args[..5],
            [
                "-na",
                "/Applications/Ghostty.app",
                "--args",
                "--working-directory=/w/p",
                "-e"
            ]
        );
        assert_eq!(&args[5..7], ["sh", "-c"]);
        assert_eq!(
            launch_command_for(TerminalId::Warp, folder, &login(), &[], script, &all, &none),
            None
        );
    }

    #[test]
    #[cfg(all(unix, not(target_os = "macos")))]
    fn linux_terminals_run_the_login_through_sh() {
        let folder = Path::new("/w/p");
        let found = |n: &str| Some(PathBuf::from(format!("/usr/bin/{n}")));
        let script = Path::new("/tmp/x.command");
        let gnome = launch_command_for(
            TerminalId::Gnome,
            folder,
            &login(),
            &[],
            script,
            &|_| false,
            &found,
        )
        .unwrap();
        assert_eq!(
            &gnome.launch.args[..4],
            ["--working-directory=/w/p", "--", "sh", "-c"]
        );
        assert_eq!(
            gnome.launch.args[4],
            "'/opt/my tools/claude' 'auth' 'login'; echo; printf 'Press Enter to close. '; read _"
        );
        let konsole = launch_command_for(
            TerminalId::Konsole,
            folder,
            &login(),
            &[],
            script,
            &|_| false,
            &found,
        )
        .unwrap();
        assert_eq!(&konsole.launch.args[..4], ["--workdir", "/w/p", "-e", "sh"]);
        assert!(gnome.launch.cwd);
    }
}
