//! `init --plan` writes nothing, and install then reset gives the user's own bytes
//! back (#1100). Drives the binary because every host path comes from `HOME`.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// Every host `init` supports: its init flag. `reset` takes the same flag.
const HOSTS: [&str; 14] = [
    "--claude",
    "--cursor",
    "--zed",
    "--cline",
    "--roo-code",
    "--copilot",
    "--gemini",
    "--opencode",
    "--codex",
    "--openclaw",
    "--antigravity",
    "--hermes",
    "--vscode",
    "--pi",
];

fn run(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_contexere"))
        .args(args)
        .current_dir(home)
        .env("HOME", home)
        .env("CONTEXERE_HOME", home.join(".contexere-home"))
        .env("CONTEXERE_DB_PATH", home.join("d.db"))
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("CODEX_HOME")
        .env_remove("XDG_CONFIG_HOME")
        .output()
        .expect("run contexere")
}

fn said(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// Every file under `root` with its bytes, and every directory, so a created
/// directory counts as a change.
fn tree(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    walkdir::WalkDir::new(root)
        .min_depth(1)
        .into_iter()
        .flatten()
        .filter(|e| !e.path().ends_with("d.db") && !e.path().to_string_lossy().contains("d.db-"))
        .map(|e| {
            let bytes = e
                .file_type()
                .is_file()
                .then(|| std::fs::read(e.path()).expect("read"));
            (e.path().to_path_buf(), bytes)
        })
        .collect()
}

/// What a user's own config of that kind looks like: odd layout, no trailing newline.
fn seed_for(path: &Path) -> Option<&'static str> {
    let name = path.file_name()?.to_str()?;
    // Plugin directories are ours: install fills them and uninstall removes them whole.
    if path.components().any(|c| c.as_os_str() == "plugins") {
        return None;
    }
    match path.extension()?.to_str()? {
        "json" => Some("{\"user\":{\"keep\":true},   \"zz\":1}"),
        "toml" => Some("# mine\nuser = 1"),
        "yaml" if name == "config.yaml" => Some("# mine\nmodel: x"),
        _ => None,
    }
}

/// A home with the config files `flag` writes already holding the user's content.
/// Found by installing once into a scratch home.
fn seeded_home(flag: &str) -> (tempfile::TempDir, Vec<PathBuf>) {
    let scratch = tempfile::tempdir().expect("tempdir");
    run(scratch.path(), &["init", flag]);
    let home = tempfile::tempdir().expect("tempdir");
    let mut seeded = Vec::new();
    for path in tree(scratch.path()).into_keys() {
        let rel = path.strip_prefix(scratch.path()).expect("under scratch");
        if let Some(seed) = seed_for(&path) {
            let target = home.path().join(rel);
            std::fs::create_dir_all(target.parent().expect("parent")).expect("mkdir");
            std::fs::write(&target, seed).expect("seed");
            seeded.push(target);
        }
    }
    (home, seeded)
}

#[test]
fn plan_leaves_every_host_tree_byte_identical() {
    for flag in HOSTS {
        // Empty home, and a home holding the user's config.
        let empty = tempfile::tempdir().expect("tempdir");
        let (seeded, _) = seeded_home(flag);
        for home in [empty.path(), seeded.path()] {
            let before = tree(home);
            let out = run(home, &["init", flag, "--plan"]);
            assert_eq!(out.status.code(), Some(0), "{flag}: {}", said(&out));
            assert_eq!(before, tree(home), "{flag} --plan changed the tree");
        }
    }
}

#[test]
fn plan_names_each_file_it_would_change() {
    for flag in HOSTS.iter().filter(|f| **f != "--pi") {
        let (home, seeded) = seeded_home(flag);
        if seeded.is_empty() {
            continue;
        }
        let text = said(&run(home.path(), &["init", flag, "--plan"]));
        assert!(
            seeded
                .iter()
                .any(|p| text.contains(&p.display().to_string())),
            "{flag} --plan names none of {seeded:?}: {text}"
        );
    }
}

/// Hermes writes `config.yaml` twice; the plan shows both edits (review of #1227).
#[test]
fn hermes_plan_shows_both_edits_to_config_yaml() {
    let home = tempfile::tempdir().expect("tempdir");
    let config = home.path().join(".hermes/config.yaml");
    std::fs::create_dir_all(config.parent().expect("parent")).expect("mkdir");
    std::fs::write(&config, "model: x\n").expect("seed");
    let text = said(&run(home.path(), &["init", "--hermes", "--plan"]));
    assert!(text.contains("mcp_servers:"), "{text}");
    assert!(text.contains("compression:"), "{text}");
}

/// A real install and `reset` hand back the config's bytes, backup gone.
#[test]
fn install_then_reset_restores_every_hosts_own_bytes() {
    // Hosts whose install really rewrote a seeded file: otherwise the test proves nothing.
    let mut proved = 0;
    for flag in HOSTS {
        let (home, seeded) = seeded_home(flag);
        let before: Vec<_> = seeded
            .iter()
            .map(|p| std::fs::read(p).expect("read"))
            .collect();
        let installed = run(home.path(), &["init", flag]);
        let changed = seeded
            .iter()
            .zip(&before)
            .any(|(p, b)| std::fs::read(p).expect("read") != *b);
        proved += usize::from(changed);
        let reset = run(home.path(), &["reset", flag]);
        assert!(reset.status.success(), "{flag}: {}", said(&reset));
        for (path, bytes) in seeded.iter().zip(&before) {
            let now = std::fs::read(path)
                .unwrap_or_else(|e| panic!("{flag}: {} is gone after reset: {e}", path.display()));
            assert_eq!(
                now,
                *bytes,
                "{flag}: {} is not the user's bytes after reset. install said: {}",
                path.display(),
                said(&installed)
            );
            let mut bak = path.clone().into_os_string();
            bak.push(".bak");
            assert!(
                !PathBuf::from(&bak).exists(),
                "{flag}: {} left behind",
                PathBuf::from(&bak).display()
            );
        }
    }
    assert!(proved >= 8, "only {proved} hosts changed a seeded file");
}

/// An edit made after install is the user's: reset keeps it and the backup stays.
#[test]
fn an_edit_after_install_survives_reset() {
    let (home, seeded) = seeded_home("--gemini");
    let path = seeded.first().expect("gemini has a config").clone();
    run(home.path(), &["init", "--gemini"]);
    let installed = std::fs::read_to_string(&path).expect("read");
    std::fs::write(&path, installed.replacen('{', "{\"added_later\":1,", 1)).expect("edit");
    run(home.path(), &["reset", "--gemini"]);
    let after = std::fs::read_to_string(&path).expect("read");
    assert!(after.contains("added_later"), "{after}");
    let mut bak = path.into_os_string();
    bak.push(".bak");
    assert!(PathBuf::from(bak).exists(), "backup was removed");
}
