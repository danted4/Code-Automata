//! Finding the agent CLIs: the file the user chose, then the provider's install folder, then the
//! PATH; and choosing a file. The fake CLIs are shell scripts.
#![cfg(unix)]
#![allow(clippy::unwrap_used)]

mod common;

use std::path::{Path, PathBuf};

use ca_core::Provider;
use ca_core::agent::Binaries;
use ca_core::agent::env::{BinarySource, ChosenPaths};
use ca_core::agent::preflight::check;

fn script(path: &Path, body: &str) -> PathBuf {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    common::write_script(path, &format!("#!/bin/sh\n{body}\n"));
    path.to_path_buf()
}

#[test]
fn the_native_install_wins_over_an_older_copy_on_path() {
    // `claude install` after an npm install under nvm: the npm copy is still on PATH.
    let home = tempfile::tempdir().unwrap();
    let nvm = tempfile::tempdir().unwrap();
    let native = script(&home.path().join(".local/bin/claude"), "echo native");
    script(&nvm.path().join("claude"), "echo npm");

    let bins = Binaries::from_search_path(nvm.path().into()).with_home(home.path());
    assert_eq!(
        bins.find(Provider::Claude).unwrap(),
        (native, BinarySource::InstallFolder)
    );
    // Without a home (tests, `from_env`), only the PATH is searched.
    let path_only = Binaries::from_search_path(nvm.path().into());
    assert_eq!(
        path_only.find(Provider::Claude).unwrap(),
        (nvm.path().join("claude"), BinarySource::Path)
    );
}

#[test]
fn the_older_local_install_reached_by_an_alias_is_found() {
    let home = tempfile::tempdir().unwrap();
    let local = script(&home.path().join(".claude/local/claude"), "echo local");
    let empty = tempfile::tempdir().unwrap();
    let bins = Binaries::from_search_path(empty.path().into()).with_home(home.path());
    assert_eq!(
        bins.find(Provider::Claude).unwrap(),
        (local, BinarySource::InstallFolder)
    );
}

#[test]
fn a_current_copy_on_path_wins_over_the_older_local_install() {
    // 3.0.0 found this one on PATH; a copy of the old local install left behind must not win.
    let home = tempfile::tempdir().unwrap();
    script(&home.path().join(".claude/local/claude"), "echo old");
    let path = tempfile::tempdir().unwrap();
    let current = script(&path.path().join("claude"), "echo current");
    let bins = Binaries::from_search_path(path.path().into()).with_home(home.path());
    assert_eq!(
        bins.find(Provider::Claude).unwrap(),
        (current, BinarySource::Path)
    );
}

#[test]
fn only_cursors_own_name_is_trusted_ahead_of_path() {
    let home = tempfile::tempdir().unwrap();
    // Some other program called `agent` in ~/.local/bin is not taken for Cursor's.
    script(&home.path().join(".local/bin/agent"), "echo other");
    let path = tempfile::tempdir().unwrap();
    let on_path = script(&path.path().join("agent"), "echo cursor");
    let bins = Binaries::from_search_path(path.path().into()).with_home(home.path());
    assert_eq!(
        bins.find(Provider::Cursor).unwrap(),
        (on_path, BinarySource::Path)
    );
    let cursor = script(&home.path().join(".local/bin/cursor-agent"), "echo cursor");
    assert_eq!(
        bins.find(Provider::Cursor).unwrap(),
        (cursor, BinarySource::InstallFolder)
    );
}

#[test]
fn a_dangling_link_in_the_install_folder_is_skipped() {
    let home = tempfile::tempdir().unwrap();
    let bin = home.path().join(".local/bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::os::unix::fs::symlink(home.path().join("gone"), bin.join("claude")).unwrap();
    let path = tempfile::tempdir().unwrap();
    let on_path = script(&path.path().join("claude"), "echo path");
    let bins = Binaries::from_search_path(path.path().into()).with_home(home.path());
    assert_eq!(
        bins.find(Provider::Claude).unwrap(),
        (on_path, BinarySource::Path)
    );
}

#[test]
fn nothing_found_says_where_it_looked() {
    let empty = tempfile::tempdir().unwrap();
    let bins = Binaries::from_search_path(empty.path().into()).with_home(empty.path());
    let message = bins.find(Provider::Amp).unwrap_err().to_string();
    assert!(message.contains("install folder or on PATH"), "{message}");
    assert!(message.contains("choose its file"), "{message}");
}

#[tokio::test]
async fn a_chosen_file_wins_and_is_saved() {
    let home = tempfile::tempdir().unwrap();
    script(&home.path().join(".local/bin/claude"), "echo native");
    let elsewhere = tempfile::tempdir().unwrap();
    let chosen = script(
        &elsewhere.path().join("my-claude"),
        "echo '2.1.0 (Claude Code)'",
    );
    let file = home.path().join("app-data/cli-paths.json");

    let bins = Binaries::from_search_path(elsewhere.path().into())
        .with_home(home.path())
        .with_chosen_paths(ChosenPaths::load(file.clone()).await);
    // A clone made before the choice (an engine already open) sees it too.
    let engine_copy = bins.clone();
    bins.choose(Provider::Claude, Some(chosen.clone()))
        .await
        .unwrap();
    assert_eq!(
        engine_copy.find(Provider::Claude).unwrap(),
        (chosen.clone(), BinarySource::Chosen)
    );

    // Saved, and read back by the next launch.
    let reloaded = Binaries::default().with_chosen_paths(ChosenPaths::load(file.clone()).await);
    assert_eq!(
        reloaded.chosen_paths().get(&Provider::Claude),
        Some(&chosen)
    );

    // A chosen file that disappears is reported, not replaced by the install folder's copy.
    std::fs::remove_file(&chosen).unwrap();
    let message = bins.find(Provider::Claude).unwrap_err().to_string();
    assert!(message.contains("choose it again"), "{message}");

    // Preflight still names the choice, so the UI can offer to go back to finding it.
    let report = check(Provider::Claude, &bins).await;
    assert_eq!(report.binary, None);
    assert_eq!(report.chosen.as_deref(), Some(chosen.as_path()));

    // Going back to finding it.
    bins.choose(Provider::Claude, None).await.unwrap();
    assert_eq!(
        bins.find(Provider::Claude).unwrap().1,
        BinarySource::InstallFolder
    );
    let reloaded = Binaries::default().with_chosen_paths(ChosenPaths::load(file).await);
    assert!(reloaded.chosen_paths().is_empty());
}

#[tokio::test]
async fn an_unreadable_choices_file_is_moved_aside_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("cli-paths.json");
    std::fs::write(&file, "{ not json").unwrap();
    let chosen = ChosenPaths::load(file.clone()).await;
    assert!(chosen.all().is_empty());
    assert!(!file.exists());
    let aside: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.starts_with("cli-paths.json.unreadable-"))
        .collect();
    assert_eq!(aside.len(), 1, "{aside:?}");
    assert_eq!(
        std::fs::read_to_string(dir.path().join(&aside[0])).unwrap(),
        "{ not json"
    );
}

#[tokio::test]
async fn only_a_runnable_file_can_be_chosen() {
    let dir = tempfile::tempdir().unwrap();
    let bins = Binaries::from_search_path(dir.path().into());

    let relative = bins
        .choose(Provider::Claude, Some(PathBuf::from("bin/claude")))
        .await
        .unwrap_err();
    assert!(
        relative.to_string().contains("not a full path"),
        "{relative}"
    );

    let plain = dir.path().join("notes.txt");
    std::fs::write(&plain, "hello").unwrap();
    let not_exec = bins
        .choose(Provider::Claude, Some(plain))
        .await
        .unwrap_err();
    assert!(
        not_exec.to_string().contains("not an executable"),
        "{not_exec}"
    );

    let broken = script(&dir.path().join("broken"), "echo 'bad install' >&2; exit 3");
    let fails = bins
        .choose(Provider::Claude, Some(broken))
        .await
        .unwrap_err();
    assert!(fails.to_string().contains("bad install"), "{fails}");

    // Another program that answers --version is not Claude Code.
    let git_like = script(&dir.path().join("git"), "echo 'git version 2.50.0'");
    let wrong = bins
        .choose(Provider::Claude, Some(git_like))
        .await
        .unwrap_err();
    assert!(wrong.to_string().contains("is not Claude Code"), "{wrong}");

    let mock = script(&dir.path().join("mock"), "echo 1");
    assert!(bins.choose(Provider::Mock, Some(mock)).await.is_err());

    // Nothing was kept from the refused choices.
    assert!(bins.chosen_paths().is_empty());
}

#[tokio::test]
async fn an_old_cli_without_auth_status_is_named() {
    // An old npm copy: `--version` works, `auth status` is an unknown command.
    let home = tempfile::tempdir().unwrap();
    let old = script(
        &home.path().join(".local/bin/claude"),
        r#"case "$1" in
  --version) echo '0.2.9 (Claude Code)' ;;
  *) echo "error: unknown command '$1'" >&2; exit 1 ;;
esac"#,
    );
    let empty = tempfile::tempdir().unwrap();
    let bins = Binaries::from_search_path(empty.path().into()).with_home(home.path());
    let report = check(Provider::Claude, &bins).await;
    assert_eq!(report.binary.as_deref(), Some(old.as_path()));
    assert_eq!(report.source, Some(BinarySource::InstallFolder));
    assert_eq!(report.logged_in, None);
    let problem = report.problem.unwrap();
    assert!(problem.contains(&old.display().to_string()), "{problem}");
    assert!(problem.contains("0.2.9"), "{problem}");
    assert!(problem.contains("choose another file"), "{problem}");
}

#[test]
fn a_cli_under_another_nvm_version_is_named_but_not_used() {
    // `npm i -g` under v22 while v24 (without the CLI) is the active version on PATH.
    let home = tempfile::tempdir().unwrap();
    let versions = home.path().join(".nvm/versions/node");
    let active = versions.join("v24.13.0/bin");
    script(&active.join("node"), "echo v24");
    for v in ["v9.11.2", "v22.22.0"] {
        script(&versions.join(v).join("bin/node"), "echo node");
        script(&versions.join(v).join("bin/gemini"), &format!("echo {v}"));
    }
    let bins = Binaries::from_search_path(active.clone().into()).with_home(home.path());
    let newest = versions.join("v22.22.0/bin/gemini");
    // The newest version holding it (v22 over v9: by number, not by name) is named, not used.
    script(&versions.join("v9.11.2/bin/amp"), "echo amp9");
    script(&versions.join("v22.22.0/bin/amp"), "echo amp22");
    let other = bins.in_other_node(Provider::Amp).unwrap();
    assert_eq!(other.path, versions.join("v22.22.0/bin/amp"));
    assert_eq!(other.version, "v22.22.0");
    let err = bins.find(Provider::Amp).unwrap_err().to_string();
    assert!(
        err.starts_with("`amp` was found under Node v22.22.0 ("),
        "{err}"
    );
    // A node script there, once chosen, runs on its own version's node; the PATH is not changed.
    let script_cli = versions.join("v22.22.0/bin/codex");
    common::write_script(&script_cli, "#!/usr/bin/env node\nconsole.log(1)\n");
    let (program, args) = bins.launch(&script_cli);
    assert_eq!(program, versions.join("v22.22.0/bin/node"));
    assert_eq!(args, [script_cli.to_string_lossy()]);
    // Flags on the #! line go to node.
    let flagged = versions.join("v22.22.0/bin/flagged");
    common::write_script(&flagged, "#!/usr/bin/env -S node --no-warnings\n");
    assert_eq!(
        bins.launch(&flagged).1,
        [
            "--no-warnings".to_string(),
            flagged.to_string_lossy().into_owned()
        ]
    );
    // A native binary in that folder, or anything on the PATH, runs as itself.
    assert_eq!(bins.launch(&newest), (newest.clone(), vec![]));
    assert_eq!(
        bins.launch(&active.join("node")),
        (active.join("node"), vec![])
    );
    // A copy on the PATH is used.
    script(&active.join("amp"), "echo amp24");
    assert_eq!(
        bins.find(Provider::Amp).unwrap(),
        (active.join("amp"), BinarySource::Path)
    );
    // Without a home (tests, `from_env`), version folders are not searched.
    let path_only = Binaries::from_search_path(tempfile::tempdir().unwrap().path().into());
    assert!(path_only.in_other_node(Provider::Amp).is_none());
}

#[tokio::test]
async fn preflight_never_runs_a_cli_from_another_node_version_until_it_is_chosen() {
    // The office laptop: an abandoned npm Codex under an older nvm version; running it set off a
    // security tool. Preflight names it and runs nothing; choosing it is the user's "Use it".
    let home = tempfile::tempdir().unwrap();
    let versions = home.path().join(".nvm/versions/node");
    let active = versions.join("v22.22.1/bin");
    script(&active.join("node"), "echo v22.22.1");
    let ran = home.path().join("ran");
    let codex = script(
        &versions.join("v22.19.0/bin/codex"),
        &format!(
            r#"echo "$@" >> '{}'
case "$1" in
  --version) echo 'codex-cli 0.40.0' ;;
  login) echo 'Logged in using ChatGPT' >&2 ;;
esac"#,
            ran.display()
        ),
    );
    let chosen = ChosenPaths::load(home.path().join("cli-paths.json")).await;
    let bins = Binaries::from_search_path(active.clone().into())
        .with_home(home.path())
        .with_chosen_paths(chosen);
    let report = check(Provider::Codex, &bins).await;
    assert_eq!(report.binary, None);
    let other = report.other_node.unwrap();
    assert_eq!(
        (other.path.as_path(), other.version.as_str()),
        (codex.as_path(), "v22.19.0")
    );
    let problem = report.problem.unwrap();
    assert!(
        problem.contains("found under Node v22.19.0") && problem.contains("not on your PATH"),
        "{problem}"
    );
    assert!(!problem.starts_with("invalid task"), "{problem}");
    assert!(!ran.exists(), "preflight ran the other node version's CLI");

    bins.choose(Provider::Codex, Some(codex.clone()))
        .await
        .unwrap();
    let report = check(Provider::Codex, &bins).await;
    assert_eq!(report.binary.as_deref(), Some(codex.as_path()));
    assert_eq!(report.source, Some(BinarySource::Chosen));
    assert_eq!(report.other_node, None);
    assert_eq!(report.logged_in, Some(true));
}

#[tokio::test]
async fn a_cli_that_does_not_start_may_have_been_blocked() {
    // An npm wrapper whose native program a security tool removed: nothing answers.
    let home = tempfile::tempdir().unwrap();
    let broken = script(
        &home.path().join(".local/bin/codex"),
        "echo 'Error: spawn ENOENT' >&2; exit 1",
    );
    let empty = tempfile::tempdir().unwrap();
    let bins = Binaries::from_search_path(empty.path().into()).with_home(home.path());
    let report = check(Provider::Codex, &bins).await;
    assert_eq!(report.binary.as_deref(), Some(broken.as_path()));
    assert_eq!((report.version, report.logged_in), (None, None));
    let problem = report.problem.unwrap();
    assert!(problem.contains("security tool"), "{problem}");
    assert!(problem.contains(&broken.display().to_string()), "{problem}");
}

#[tokio::test]
async fn a_missing_cli_is_reported_in_plain_words() {
    let home = tempfile::tempdir().unwrap();
    let empty = tempfile::tempdir().unwrap();
    let bins = Binaries::from_search_path(empty.path().into()).with_home(home.path());
    let report = check(Provider::Codex, &bins).await;
    assert_eq!(
        report.problem.as_deref(),
        Some(
            "`codex` was not found in its install folder or on PATH; install it, or choose its file"
        )
    );
    assert_eq!(report.other_node, None);
}

#[test]
fn a_node_cli_keeps_its_own_node_when_the_project_pins_another() {
    // The project pins Node 16 (installed), the CLI is an npm install in the active v22.
    let home = tempfile::tempdir().unwrap();
    let versions = home.path().join(".nvm/versions/node");
    let active = versions.join("v22.22.1/bin");
    let pinned = versions.join("v16.20.2/bin");
    script(&active.join("node"), "echo v22");
    script(&pinned.join("node"), "echo v16");
    let cli = active.join("gemini");
    common::write_script(&cli, "#!/usr/bin/env node\nconsole.log(1)\n");
    let native = script(&active.join("claude"), "echo native");
    let bins = Binaries::from_search_path(active.clone().into()).with_home(home.path());
    // The pinned node would come first on the run's PATH: the script starts on the active one.
    assert_eq!(
        bins.launch_for(&cli, Some(&pinned)),
        (
            active.join("node"),
            vec![cli.to_string_lossy().into_owned()]
        )
    );
    // No pin, or a native CLI: as before.
    assert_eq!(bins.launch_for(&cli, None), (cli.clone(), vec![]));
    assert_eq!(
        bins.launch_for(&native, Some(&pinned)),
        (native.clone(), vec![])
    );
    // A CLI installed in the pinned version itself runs on it.
    let own = pinned.join("amp");
    common::write_script(&own, "#!/usr/bin/env node\n");
    assert_eq!(
        bins.launch_for(&own, Some(&pinned)),
        (
            pinned.join("node"),
            vec![own.to_string_lossy().into_owned()]
        )
    );
}
