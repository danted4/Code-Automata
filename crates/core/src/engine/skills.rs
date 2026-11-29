//! Agent skills in a workspace, named in its tasks' prompts.
//!
//! A workspace task's agents run in `.code-automata/worktrees/<id>/`, a folder in no repository.
//! No CLI finds skills there on its own: Claude Code looks for `.claude/skills` only in its folder
//! and below, Codex for `.agents/skills` from its folder up to the repository root, Gemini CLI and
//! Cursor in their own folder. So the skills at the workspace's root and at each repository's root
//! are listed in the prompt (`prompts::Layout`), whichever CLI wrote them, and the agent reads a
//! skill's `SKILL.md` when its job comes up. A one-repository project's worktree is a checkout of
//! the repository, where each CLI finds its own committed skills.

use std::path::{Path, PathBuf};

/// The folders skills are kept in, by CLI: Claude Code, the shared `.agents` (Codex, Gemini CLI,
/// Cursor), Cursor, Codex's older one, Gemini CLI.
pub const SKILL_DIRS: [&str; 5] = [
    ".claude/skills",
    ".agents/skills",
    ".cursor/skills",
    ".codex/skills",
    ".gemini/skills",
];

/// At most this many skills per folder searched (a workspace root, or one repository).
const MAX_SKILLS: usize = 20;
/// A longer name is cut.
const MAX_NAME: usize = 64;
/// A longer description is cut, to keep prompts small.
const MAX_DESCRIPTION: usize = 240;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skill {
    pub name: String,
    pub description: Option<String>,
    /// Its `SKILL.md`, as the prompt names it.
    pub path: String,
}

/// The skills under `dir`'s skill folders: `<skills>/<name>/SKILL.md`, or a `SKILL.md` directly in
/// `<skills>` (Gemini CLI allows one). `shown` turns a file's path into the prompt's text (relative
/// to the task folder, or absolute). The same file reached twice (a symlinked folder) is listed
/// once. Blocking: call it off the async runtime.
pub fn find(dir: &Path, shown: impl Fn(&Path) -> String) -> Vec<Skill> {
    let mut files: Vec<PathBuf> = Vec::new();
    let mut seen: Vec<PathBuf> = Vec::new();
    for sub in SKILL_DIRS {
        // One component at a time, so a path shown as it is has one kind of separator on Windows.
        let root = sub
            .split('/')
            .fold(dir.to_path_buf(), |p, part| p.join(part));
        let mut here = Vec::new();
        if root.join("SKILL.md").is_file() {
            here.push(root.join("SKILL.md"));
        }
        if let Ok(entries) = std::fs::read_dir(&root) {
            let mut named: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path().join("SKILL.md"))
                .filter(|f| f.is_file())
                .collect();
            named.sort();
            here.extend(named);
        }
        for file in here {
            let real = std::fs::canonicalize(&file).unwrap_or_else(|_| file.clone());
            if !seen.contains(&real) {
                seen.push(real);
                files.push(file);
            }
        }
    }
    files
        .into_iter()
        .take(MAX_SKILLS)
        .map(|file| {
            let (name, description) = std::fs::read_to_string(&file)
                .map(|text| frontmatter(&text))
                .unwrap_or_default();
            let folder = file
                .parent()
                .and_then(Path::file_name)
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            Skill {
                name: cut(&name.unwrap_or(folder), MAX_NAME),
                description: description.map(|d| cut(&d, MAX_DESCRIPTION)),
                path: shown(&file),
            }
        })
        .collect()
}

/// `name` and `description` from a `SKILL.md`'s YAML front matter: plain or quoted values (also
/// wrapped over indented lines), or a folded or literal block (`>`, `|`), joined into one line. Not a
/// YAML parser.
fn frontmatter(text: &str) -> (Option<String>, Option<String>) {
    let mut lines = text.lines();
    if lines.next().map(str::trim_end) != Some("---") {
        return (None, None);
    }
    let body: Vec<&str> = lines.take_while(|l| l.trim_end() != "---").collect();
    let value = |key: &str| -> Option<String> {
        let at = body
            .iter()
            .position(|l| l.strip_prefix(key).is_some_and(|r| r.starts_with(':')))?;
        let first = body[at][key.len() + 1..].trim();
        // The lines that continue the value: indented, or blank inside it.
        let more = body[at + 1..]
            .iter()
            .take_while(|l| l.trim().is_empty() || l.starts_with([' ', '\t']))
            .map(|l| l.trim())
            .filter(|l| !l.is_empty());
        let text = if first.starts_with('>') || first.starts_with('|') {
            more.collect::<Vec<_>>().join(" ")
        } else {
            let whole = std::iter::once(first)
                .chain(more)
                .collect::<Vec<_>>()
                .join(" ");
            unquote(&whole).to_string()
        };
        Some(text).filter(|t| !t.is_empty())
    };
    (value("name"), value("description"))
}

fn unquote(s: &str) -> &str {
    for q in ['"', '\''] {
        if let Some(inner) = s.strip_prefix(q).and_then(|r| r.strip_suffix(q)) {
            return inner;
        }
    }
    s
}

fn cut(text: &str, max: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= max {
        return text;
    }
    let mut s: String = text.chars().take(max - 1).collect();
    s.push('…');
    s
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn reads_name_and_description_in_their_usual_forms() {
        assert_eq!(
            frontmatter("---\nname: grill-me\ndescription: \"Ask: one at a time\"\n---\nbody"),
            (Some("grill-me".into()), Some("Ask: one at a time".into()))
        );
        assert_eq!(
            frontmatter("---\nname: 'x'\ndescription: >\n  Two\n  lines\nother: 1\n---\n"),
            (Some("x".into()), Some("Two lines".into()))
        );
        assert_eq!(frontmatter("# no front matter"), (None, None));
        // Wrapped plain and quoted values.
        assert_eq!(
            frontmatter("---\nname: x\ndescription: \"One\n  two\"\n---\n").1,
            Some("One two".into())
        );
        assert_eq!(
            frontmatter("---\ndescription: One\n  two\nname: y\n---\n"),
            (Some("y".into()), Some("One two".into()))
        );
        // A key that only starts the same is not the key.
        assert_eq!(frontmatter("---\nnamespace: a\n---\n"), (None, None));
    }

    #[test]
    fn finds_skills_in_every_clis_folder_once() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        write(
            &d.join(".claude/skills/review/SKILL.md"),
            "---\nname: review\ndescription: Review a change\n---\n",
        );
        write(&d.join(".cursor/skills/deploy/SKILL.md"), "no front matter");
        write(
            &d.join(".gemini/skills/SKILL.md"),
            &format!("---\ndescription: {}\n---\n", "word ".repeat(100)),
        );
        // Not a skill: no SKILL.md.
        std::fs::create_dir_all(d.join(".agents/skills/empty")).unwrap();
        // The same folder linked for another CLI is listed once.
        #[cfg(unix)]
        {
            std::fs::create_dir_all(d.join(".codex")).unwrap();
            std::os::unix::fs::symlink(d.join(".claude/skills"), d.join(".codex/skills")).unwrap();
        }
        let found = find(d, |p| {
            let rel = p.strip_prefix(d).unwrap();
            rel.components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/")
        });
        let names: Vec<_> = found.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["review", "deploy", "skills"]);
        assert_eq!(found[0].path, ".claude/skills/review/SKILL.md");
        assert_eq!(found[0].description.as_deref(), Some("Review a change"));
        assert_eq!(found[1].description, None);
        let long = found[2].description.as_deref().unwrap();
        assert_eq!(long.chars().count(), MAX_DESCRIPTION);
        assert!(long.ends_with('…'));
        // A name is cut too.
        write(
            &d.join(".agents/skills/long/SKILL.md"),
            &format!("---\nname: {}\n---\n", "n".repeat(500)),
        );
        let long = find(d, |p| p.display().to_string());
        let named = long.iter().find(|s| s.path.contains("long")).unwrap();
        assert_eq!(named.name.chars().count(), MAX_NAME);
        assert!(find(&d.join("missing"), |p| p.display().to_string()).is_empty());
    }
}
