//! The Node version a project asks for (`.nvmrc`, `.node-version`, or `volta.node` in
//! `package.json`), so checks and agents run on the one its developers use instead of whatever the
//! login shell's `PATH` starts with. An installed version (nvm, fnm) goes first on the `PATH`; one
//! that is not installed is reported, and the run goes on with the `PATH`'s node.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use crate::agent::Binaries;

/// What a folder pins, and in which file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pin {
    pub spec: String,
    pub source: &'static str,
}

/// A pin and the installed version it resolved to, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub pin: Pin,
    /// The version ("v22.19.0") and its `bin` folder.
    pub found: Option<(String, PathBuf)>,
}

impl Resolved {
    /// One line saying which node runs, for a check's output and a run's log.
    pub fn note(&self) -> String {
        match &self.found {
            Some((version, _)) => format!("[Node {version}, from {}]", self.pin.source),
            None => format!(
                "[{} asks for Node {}, which is not installed under nvm or fnm: running with the \
                 PATH's node]",
                self.pin.source, self.pin.spec
            ),
        }
    }

    pub fn bin(&self) -> Option<&Path> {
        self.found.as_ref().map(|(_, bin)| bin.as_path())
    }
}

/// The pin in `dir`, if any: `.nvmrc`, then `.node-version`, then `package.json`'s `volta.node`.
/// Comments and blank lines in the version files are skipped.
pub fn read(dir: &Path) -> Option<Pin> {
    for source in [".nvmrc", ".node-version"] {
        if let Ok(text) = std::fs::read_to_string(dir.join(source))
            && let Some(spec) = text
                .lines()
                .map(|l| l.split('#').next().unwrap_or("").trim())
                .find(|l| !l.is_empty())
        {
            return Some(Pin {
                spec: spec.to_string(),
                source,
            });
        }
    }
    let package = std::fs::read_to_string(dir.join("package.json")).ok()?;
    let json: serde_json::Value = serde_json::from_str(&package).ok()?;
    let spec = json.pointer("/volta/node")?.as_str()?.trim();
    (!spec.is_empty()).then(|| Pin {
        spec: spec.to_string(),
        source: "package.json (volta)",
    })
}

/// The pin in `dir`, resolved against the installed versions.
pub fn resolve(bins: &Binaries, dir: &Path) -> Option<Resolved> {
    let pin = read(dir)?;
    let found = bins.node_bin(&pin.spec);
    Some(Resolved { pin, found })
}

/// One node for a run that spans several folders (a workspace task's agents): the version every
/// folder with a pin resolves to, or `None` when they differ or none resolves.
pub fn common(bins: &Binaries, dirs: &[PathBuf]) -> Option<Resolved> {
    let pins: Vec<Resolved> = dirs.iter().filter_map(|d| resolve(bins, d)).collect();
    let first = pins.first()?.clone();
    first.bin()?;
    pins.iter().all(|p| p.bin() == first.bin()).then_some(first)
}

/// `path_var` (or, without one, this process's `PATH`) with `bin` first.
pub fn path_with(bin: &Path, path_var: Option<&OsStr>) -> OsString {
    let base = path_var
        .map(OsStr::to_os_string)
        .or_else(|| std::env::var_os("PATH"))
        .unwrap_or_default();
    let rest: Vec<PathBuf> = std::env::split_paths(&base).collect();
    std::env::join_paths(std::iter::once(bin.to_path_buf()).chain(rest)).unwrap_or(base)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn node(home: &Path, version: &str) -> PathBuf {
        let bin = home.join(".nvm/versions/node").join(version).join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        bin
    }

    #[test]
    fn reads_the_pin_files_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        assert_eq!(read(d), None);
        std::fs::write(d.join("package.json"), r#"{"volta":{"node":"20.11.1"}}"#).unwrap();
        assert_eq!(read(d).unwrap().spec, "20.11.1");
        std::fs::write(d.join(".node-version"), "# pinned\n\n18\n").unwrap();
        assert_eq!(
            read(d).unwrap(),
            Pin {
                spec: "18".into(),
                source: ".node-version"
            }
        );
        std::fs::write(d.join(".nvmrc"), "lts/iron\n").unwrap();
        assert_eq!(read(d).unwrap().source, ".nvmrc");
    }

    #[test]
    fn resolves_versions_prefixes_and_nvm_aliases_to_installed_ones() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let v18 = node(h, "v18.20.4");
        let v20 = node(h, "v20.11.1");
        let v22old = node(h, "v22.19.0");
        let v22 = node(h, "v22.22.1");
        let bins = Binaries::from_search_path(OsString::new()).with_home(h);
        let found = |spec: &str| bins.node_bin(spec);
        assert_eq!(found("v22.19.0"), Some(("v22.19.0".into(), v22old)));
        assert_eq!(found("22"), Some(("v22.22.1".into(), v22.clone())));
        assert_eq!(found("20.11"), Some(("v20.11.1".into(), v20.clone())));
        assert_eq!(found("node").unwrap().1, v22);
        assert_eq!(found("16"), None);
        assert_eq!(found(">=18"), None);
        // nvm's aliases, an alias of an alias included.
        let alias = h.join(".nvm/alias/lts");
        std::fs::create_dir_all(&alias).unwrap();
        std::fs::write(alias.join("iron"), "v20.11.1\n").unwrap();
        // nvm names it `lts/*`, which Windows cannot hold as a file name.
        #[cfg(unix)]
        std::fs::write(alias.join("*"), "lts/iron\n").unwrap();
        std::fs::write(h.join(".nvm/alias/default"), "18\n").unwrap();
        assert_eq!(found("lts/iron").unwrap().1, v20);
        #[cfg(unix)]
        assert_eq!(found("lts/*").unwrap().1, v20);
        assert_eq!(found("default").unwrap().1, v18);
        assert_eq!(found("lts/hydrogen"), None);
    }

    #[test]
    fn notes_say_which_node_runs_and_the_path_puts_it_first() {
        let home = tempfile::tempdir().unwrap();
        let bin = node(home.path(), "v20.11.1");
        let bins = Binaries::from_search_path(OsString::new()).with_home(home.path());
        let repo = tempfile::tempdir().unwrap();
        std::fs::write(repo.path().join(".nvmrc"), "20\n").unwrap();
        let r = resolve(&bins, repo.path()).unwrap();
        assert_eq!(r.note(), "[Node v20.11.1, from .nvmrc]");
        std::fs::write(repo.path().join(".nvmrc"), "16\n").unwrap();
        let missing = resolve(&bins, repo.path()).unwrap();
        assert!(
            missing
                .note()
                .contains("asks for Node 16, which is not installed")
        );
        assert_eq!(missing.bin(), None);
        let path = path_with(&bin, Some(OsStr::new("/usr/bin")));
        let parts: Vec<PathBuf> = std::env::split_paths(&path).collect();
        assert_eq!(parts, [bin, PathBuf::from("/usr/bin")]);
    }

    #[test]
    fn a_workspace_gets_one_node_only_when_its_pins_agree() {
        let home = tempfile::tempdir().unwrap();
        node(home.path(), "v20.11.1");
        node(home.path(), "v22.22.1");
        let bins = Binaries::from_search_path(OsString::new()).with_home(home.path());
        let ws = tempfile::tempdir().unwrap();
        let (a, b, c) = (
            ws.path().join("a"),
            ws.path().join("b"),
            ws.path().join("c"),
        );
        for d in [&a, &b, &c] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(a.join(".nvmrc"), "20\n").unwrap();
        std::fs::write(b.join(".node-version"), "v20.11.1\n").unwrap();
        let dirs = vec![a.clone(), b.clone(), c.clone()];
        assert_eq!(common(&bins, &dirs).unwrap().found.unwrap().0, "v20.11.1");
        std::fs::write(c.join(".nvmrc"), "22\n").unwrap();
        assert_eq!(common(&bins, &dirs), None);
    }
}
