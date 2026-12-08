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

/// The login command for the CLI the agents would run now, if one is found.
pub fn find(provider: Provider, bins: &Binaries) -> Option<LoginCommand> {
    let (binary, _) = bins.find(provider).ok()?;
    command(provider, &binary, bins)
}

impl LoginCommand {
    /// The command as one line to read or paste into a shell: each part quoted when it holds a
    /// space or a quote.
    pub fn display(&self) -> String {
        std::iter::once(self.program.to_string_lossy().into_owned())
            .chain(self.args.iter().cloned())
            .map(|part| quote(&part))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

fn quote(part: &str) -> String {
    if !part.is_empty() && !part.contains([' ', '"', '\'', '\t']) {
        return part.to_string();
    }
    if cfg!(windows) {
        format!("\"{}\"", part.replace('"', "\"\""))
    } else {
        format!("'{}'", part.replace('\'', r"'\''"))
    }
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
        assert_eq!(cmd.display(), "/opt/claude auth login");
        assert!(command(Provider::Mock, Path::new("/opt/mock"), &bins).is_none());
    }

    #[test]
    fn a_path_with_spaces_is_quoted_for_display() {
        let cmd = LoginCommand {
            program: PathBuf::from("C:/Program Files/codex/codex.exe"),
            args: vec!["login".into()],
            env_remove: Vec::new(),
        };
        let shown = cmd.display();
        assert!(shown.ends_with(" login"), "{shown}");
        assert!(shown.starts_with(['"', '\'']), "{shown}");
    }
}
