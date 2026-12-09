//! The command that logs a CLI in: what the app's Log in button runs in a terminal, and what a
//! plain browser shows to copy. Logging in is interactive (a browser sign-in, sometimes a code to
//! paste back), so it is never run hidden; the user runs it and the app checks the CLI again.

use std::path::{Path, PathBuf};

use super::Binaries;
use crate::task::{AgentConfig, Provider};

/// A CLI's login command line, from the file the agents run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginCommand {
    pub program: PathBuf,
    pub args: Vec<String>,
    /// Variables left out, as for the agents (a key in the environment would hide the login).
    pub env_remove: Vec<String>,
}

/// The arguments that log each CLI in. Gemini CLI has no login command: started on its own it
/// asks for a sign-in. The mock agent needs none.
pub fn login_args(provider: Provider) -> Option<&'static [&'static str]> {
    match provider {
        Provider::Claude => Some(&["auth", "login"]),
        Provider::Codex | Provider::Cursor | Provider::Amp => Some(&["login"]),
        Provider::Gemini => Some(&[]),
        Provider::Mock => None,
    }
}

/// The login command for the CLI at `binary` (as preflight found it).
pub fn command(provider: Provider, binary: &Path, bins: &Binaries) -> Option<LoginCommand> {
    let login = login_args(provider)?;
    let (program, mut args) = bins.launch(binary);
    args.extend(login.iter().map(|a| a.to_string()));
    let agent = AgentConfig::new(provider);
    let env_remove = match provider {
        Provider::Claude => super::claude::removed_env(&agent),
        Provider::Cursor => super::cursor::removed_env(&agent),
        Provider::Codex => super::codex::removed_env(&agent),
        Provider::Gemini => super::gemini::removed_env(&agent),
        Provider::Amp | Provider::Mock => Vec::new(),
    };
    Some(LoginCommand {
        program,
        args,
        env_remove,
    })
}

/// The login command for the CLI the agents would run now; the reason when none was found (a
/// chosen file that stopped working says so, as preflight does).
pub fn find(provider: Provider, bins: &Binaries) -> Result<LoginCommand, String> {
    let (binary, _) = bins.find(provider).map_err(|e| e.to_string())?;
    command(provider, &binary, bins)
        .ok_or_else(|| format!("{} needs no login", super::provider_label(provider)))
}

impl LoginCommand {
    /// The command as one line to paste into a terminal's shell, without the variables the agents
    /// go without: PowerShell (Windows Terminal's default) on Windows, `sh` elsewhere.
    pub fn display(&self) -> String {
        let parts = std::iter::once(self.program.to_string_lossy().into_owned())
            .chain(self.args.iter().cloned());
        if cfg!(windows) {
            let unset: String = self
                .env_remove
                .iter()
                .map(|v| format!("Remove-Item Env:{v} -ErrorAction Ignore; "))
                .collect();
            let cmd: Vec<String> = parts.map(|p| ps_quote(&p)).collect();
            format!("{unset}& {}", cmd.join(" "))
        } else {
            let unset: String = self.env_remove.iter().map(|v| format!("-u {v} ")).collect();
            let env = if unset.is_empty() {
                String::new()
            } else {
                format!("env {unset}")
            };
            let cmd: Vec<String> = parts.map(|p| sh_quote_if_needed(&p)).collect();
            format!("{env}{}", cmd.join(" "))
        }
    }
}

/// A word for `sh`, always single-quoted.
pub fn sh_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// A word for `sh`, quoted unless it holds only characters no shell treats specially.
fn sh_quote_if_needed(text: &str) -> String {
    let plain = !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-+=:,@%".contains(c));
    if plain {
        text.to_string()
    } else {
        sh_quote(text)
    }
}

/// A single-quoted PowerShell string. PowerShell also ends such a string at the typographic single
/// quotes, so each of those is doubled too.
pub fn ps_quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('\'');
    for c in text.chars() {
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') {
            out.push(c);
        }
        out.push(c);
    }
    out.push('\'');
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn each_cli_logs_in_with_its_own_command() {
        assert_eq!(login_args(Provider::Claude), Some(&["auth", "login"][..]));
        assert_eq!(login_args(Provider::Codex), Some(&["login"][..]));
        assert_eq!(login_args(Provider::Cursor), Some(&["login"][..]));
        assert_eq!(login_args(Provider::Amp), Some(&["login"][..]));
        assert_eq!(login_args(Provider::Gemini), Some(&[][..]));
        assert_eq!(login_args(Provider::Mock), None);
    }

    #[test]
    fn the_command_runs_the_found_file_without_its_key() {
        let bins = Binaries::default();
        let cmd = command(Provider::Claude, Path::new("/opt/claude"), &bins).unwrap();
        assert_eq!(cmd.program, PathBuf::from("/opt/claude"));
        assert_eq!(cmd.args, ["auth", "login"]);
        assert_eq!(cmd.env_remove, ["ANTHROPIC_API_KEY"]);
        assert!(command(Provider::Mock, Path::new("/opt/mock"), &bins).is_none());
    }

    #[test]
    #[cfg(windows)]
    fn windows_shows_a_powershell_line() {
        let cmd = LoginCommand {
            program: PathBuf::from("C:\\Users\\John O\u{2019}Smith\\claude.exe"),
            args: vec!["auth".into(), "login".into()],
            env_remove: vec!["ANTHROPIC_API_KEY".into()],
        };
        assert_eq!(
            cmd.display(),
            "Remove-Item Env:ANTHROPIC_API_KEY -ErrorAction Ignore; \
             & 'C:\\Users\\John O\u{2019}\u{2019}Smith\\claude.exe' 'auth' 'login'"
        );
    }

    #[test]
    #[cfg(not(windows))]
    fn unix_shows_an_sh_line() {
        let cmd = LoginCommand {
            program: PathBuf::from("/home/a b/$x/claude"),
            args: vec!["auth".into(), "login".into()],
            env_remove: vec!["ANTHROPIC_API_KEY".into()],
        };
        assert_eq!(
            cmd.display(),
            "env -u ANTHROPIC_API_KEY '/home/a b/$x/claude' auth login"
        );
    }

    #[test]
    fn quotes_survive_their_shell() {
        assert_eq!(sh_quote("it's"), r"'it'\''s'");
        assert_eq!(ps_quote("it's"), "'it''s'");
        assert_eq!(
            ps_quote("O\u{2018}x\u{201B}"),
            "'O\u{2018}\u{2018}x\u{201B}\u{201B}'"
        );
    }

    #[test]
    fn find_names_why_there_is_no_command() {
        let dir = tempfile::tempdir().unwrap();
        let bins = Binaries::from_search_path(dir.path().as_os_str().to_owned());
        assert!(!find(Provider::Codex, &bins).unwrap_err().is_empty());
        let name = if cfg!(windows) { "codex.exe" } else { "codex" };
        let file = dir.path().join(name);
        std::fs::write(&file, "").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let found = find(Provider::Codex, &bins).unwrap();
        assert_eq!(found.program, file);
        assert_eq!(found.args, ["login"]);
    }
}
