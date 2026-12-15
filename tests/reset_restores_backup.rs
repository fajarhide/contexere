//! `reset` puts each host config back byte for byte (#1229). Drives the binary
//! because every host path comes from `HOME`.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// Every host `init` supports with the flag `reset` takes for it. Pi is left out:
/// a real `init --pi` runs `pi install` against the network.
const HOSTS: [&str; 13] = [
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
];

fn run(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_contexere"))
        .args(args)
        .current_dir(home)
        .stdin(Stdio::null())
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

/// Every file under `root` except backups and the database, with its bytes.
fn files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    walkdir::WalkDir::new(root)
        .min_depth(1)
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file())
        .filter(|e| {
            let p = e.path().to_string_lossy();
            !p.ends_with(".bak") && !p.contains("d.db")
        })
        .map(|e| {
            (
                e.path().to_path_buf(),
                std::fs::read(e.path()).expect("read"),
            )
        })
        .collect()
}

/// A user's own config of the kind the host reads: odd layout, no trailing newline.
fn seed_for(path: &Path) -> Option<&'static str> {
    let name = path.file_name()?.to_str()?;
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

/// A home holding the user's config at every path `flag` writes, and those paths.
fn seeded_home(flag: &str) -> (tempfile::TempDir, Vec<PathBuf>) {
    let scratch = tempfile::tempdir().expect("tempdir");
    run(scratch.path(), &["init", flag]);
    let home = tempfile::tempdir().expect("tempdir");
    let mut seeded = Vec::new();
    for path in files(scratch.path()).into_keys() {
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

fn bytes_of(paths: &[PathBuf]) -> Vec<Vec<u8>> {
    paths
        .iter()
        .map(|p| std::fs::read(p).expect("read"))
        .collect()
}

#[test]
fn restores_every_hosts_config_byte_for_byte() {
    for flag in HOSTS {
        let (home, seeded) = seeded_home(flag);
        assert!(!seeded.is_empty(), "{flag} wrote no config to seed");
        let before = bytes_of(&seeded);
        let out = run(home.path(), &["init", flag]);
        assert_ne!(
            before,
            bytes_of(&seeded),
            "{flag}: init changed nothing: {}",
            said(&out)
        );
        let out = run(home.path(), &["reset", flag]);
        assert_eq!(out.status.code(), Some(0), "{flag}: {}", said(&out));
        assert_eq!(before, bytes_of(&seeded), "{flag}: reset did not restore");
    }
}

/// A fresh install has no backup, and a second `init` backs up the file it just
/// installed; restoring that would put the hooks back.
#[test]
fn removes_hooks_when_the_only_backup_holds_them() {
    for flag in HOSTS {
        let once = tempfile::tempdir().expect("tempdir");
        run(once.path(), &["init", flag]);
        run(once.path(), &["reset", flag]);
        let twice = tempfile::tempdir().expect("tempdir");
        run(twice.path(), &["init", flag]);
        run(twice.path(), &["init", flag]);
        run(twice.path(), &["reset", flag]);
        let strip = |m: BTreeMap<PathBuf, Vec<u8>>, root: &Path| {
            m.into_iter()
                .map(|(p, b)| (p.strip_prefix(root).expect("under root").to_path_buf(), b))
                .collect::<BTreeMap<_, _>>()
        };
        assert_eq!(
            strip(files(once.path()), once.path()),
            strip(files(twice.path()), twice.path()),
            "{flag}: a second init left hooks behind after reset"
        );
    }
}

/// `"hooks": null` parses; it must not stop the install, the restore or `--all`.
#[test]
fn restores_gemini_settings_with_null_hooks_and_resets_all_hosts() {
    let home = tempfile::tempdir().expect("tempdir");
    let path = home.path().join(".gemini/settings.json");
    std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    let theirs = "{\"hooks\": null,\n \"mine\":1}";
    std::fs::write(&path, theirs).expect("seed");
    let out = run(home.path(), &["init", "--gemini"]);
    assert_eq!(out.status.code(), Some(0), "{}", said(&out));
    assert_ne!(std::fs::read_to_string(&path).expect("read"), theirs);
    let out = run(home.path(), &["reset", "--all"]);
    assert_eq!(out.status.code(), Some(0), "{}", said(&out));
    assert!(!said(&out).contains("panicked"), "{}", said(&out));
    assert_eq!(std::fs::read_to_string(&path).expect("read"), theirs);
}

/// A config that will not parse must not keep the hooks file from its backup.
#[test]
fn restores_one_file_when_another_of_the_host_is_broken() {
    let home = tempfile::tempdir().expect("tempdir");
    let settings = home.path().join(".claude/settings.json");
    std::fs::create_dir_all(settings.parent().expect("parent")).expect("mkdir");
    let theirs = "{\"user\":{\"keep\":true},   \"zz\":1}";
    let broken = "{\n  // comment\n  \"x\": 1\n}\n";
    std::fs::write(&settings, theirs).expect("seed");
    std::fs::write(home.path().join(".claude.json"), broken).expect("seed");
    run(home.path(), &["init", "--claude"]);
    assert_ne!(std::fs::read_to_string(&settings).expect("read"), theirs);
    run(home.path(), &["reset", "--claude"]);
    assert_eq!(std::fs::read_to_string(&settings).expect("read"), theirs);
    assert_eq!(
        std::fs::read_to_string(home.path().join(".claude.json")).expect("read"),
        broken
    );
}

/// A backup older than the user's own edit must not undo that edit.
#[test]
fn keeps_an_edit_made_after_install() {
    let (home, seeded) = seeded_home("--claude");
    run(home.path(), &["init", "--claude"]);
    let settings = seeded
        .iter()
        .find(|p| p.ends_with(".claude/settings.json"))
        .expect("settings seeded");
    let text = std::fs::read_to_string(settings).expect("read");
    std::fs::write(settings, text.replacen('{', "{\n  \"edited\": 1,", 1)).expect("edit");
    run(home.path(), &["reset", "--claude"]);
    let after = std::fs::read_to_string(settings).expect("read");
    assert!(after.contains("\"edited\": 1"), "{after}");
    assert!(!after.contains("--pre-hook"), "{after}");
}

/// The other way round: a settings file broken after install must not hide
/// `.claude.json`, which the installer reads after it.
#[test]
fn restores_one_file_when_an_earlier_one_of_the_host_broke_after_install() {
    let (home, seeded) = seeded_home("--claude");
    let theirs = std::fs::read(
        seeded
            .iter()
            .find(|p| p.ends_with(".claude.json"))
            .expect("claude.json seeded"),
    )
    .expect("read");
    run(home.path(), &["init", "--claude"]);
    let settings = home.path().join(".claude/settings.json");
    std::fs::write(&settings, "{\n  // broken\n}\n").expect("break");
    run(home.path(), &["reset", "--claude"]);
    assert_eq!(
        std::fs::read(home.path().join(".claude.json")).expect("read"),
        theirs
    );
}

/// A server of the user's that happens to be named `omni` is theirs; its backup
/// still restores.
#[test]
fn restores_a_config_holding_an_unrelated_server_named_omni() {
    let home = tempfile::tempdir().expect("tempdir");
    let path = home.path().join(".gemini/settings.json");
    std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    let theirs = "{\"mcpServers\":{\"omni\":{\"command\":\"/opt/their/tool\"}}}";
    std::fs::write(&path, theirs).expect("seed");
    run(home.path(), &["init", "--gemini"]);
    run(home.path(), &["reset", "--gemini"]);
    assert_eq!(std::fs::read_to_string(&path).expect("read"), theirs);
}

/// Discovery runs the installer; its "registered" lines must not reach the user.
#[test]
fn prints_no_install_report_while_resetting() {
    let (home, _) = seeded_home("--claude");
    run(home.path(), &["init", "--claude"]);
    let out = run(home.path(), &["reset", "--claude"]);
    let text = said(&out);
    assert!(text.contains("Removed"), "{text}");
    assert!(
        !text.contains("registered") && !text.contains("Installed"),
        "{text}"
    );
}

/// Since 0.9.0 there is no `omni` binary, so a backup whose hook or server runs it
/// would restore a command that is gone. Reset cleans instead.
#[test]
fn skips_a_backup_holding_an_old_omni_hook() {
    let cases = [
        (
            "--gemini",
            ".gemini/settings.json",
            "{\"hooks\":{\"BeforeTool\":[{\"matcher\":\"run_shell_command\",\"hooks\":[{\"type\":\"command\",\"command\":\"/opt/homebrew/bin/omni --pre-hook\"}]}]}}",
        ),
        (
            "--codex",
            ".codex/config.toml",
            "[mcp_servers.omni]\ncommand = \"/opt/homebrew/bin/omni\"\nargs = [\"--mcp\"]\n",
        ),
    ];
    for (flag, file, theirs) in cases {
        let home = tempfile::tempdir().expect("tempdir");
        let path = home.path().join(file);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(&path, theirs).expect("seed");
        run(home.path(), &["init", flag]);
        run(home.path(), &["reset", flag]);
        let after = std::fs::read_to_string(&path).expect("read");
        assert!(
            !after.contains("omni"),
            "{flag}: restored an old omni command: {after}"
        );
    }
}

#[test]
fn skips_a_backup_loading_the_old_openclaw_plugin() {
    let home = tempfile::tempdir().expect("tempdir");
    let old_dir = home.path().join(".openclaw/plugins/omni-signal-engine");
    std::fs::create_dir_all(&old_dir).expect("mkdir");
    let path = home.path().join(".openclaw/openclaw.json");
    let theirs = serde_json::json!({
        "plugins": { "enabled": true, "load": { "paths": [old_dir.to_string_lossy()] } }
    })
    .to_string();
    std::fs::write(&path, &theirs).expect("seed");
    run(home.path(), &["init", "--openclaw"]);
    run(home.path(), &["reset", "--openclaw"]);
    let after = std::fs::read_to_string(&path).expect("read");
    assert!(
        !after.contains("omni-signal-engine"),
        "restored a load path to a deleted plugin: {after}"
    );
}
