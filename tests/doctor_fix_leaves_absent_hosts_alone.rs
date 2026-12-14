//! #1252: `doctor --fix` ran every host's installer, so on a machine without
//! Hermes it created `~/.hermes`, and from then on Hermes counted as installed.
//! A host that is not on the machine is reported, never installed into.
//! Unix only: `dirs::home_dir()` ignores `HOME` on Windows, so a fake home
//! there would be the runner's real profile.
#![cfg(unix)]

use std::process::Command;

fn run_doctor(home: &std::path::Path, args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_contexere"))
        .args(args)
        // Nothing inherited: a `CLAUDE_CONFIG_DIR` would point `--fix` at real
        // settings, and a `pi` on `PATH` would run its installer.
        .env_clear()
        .current_dir(home)
        .env("HOME", home)
        .env("PATH", "")
        .env("CONTEXERE_DB_PATH", home.join("contexere.db"))
        .output()
        .expect("doctor should run");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn fix_creates_no_host_home_on_a_bare_machine() {
    let home = tempfile::tempdir().expect("create a temporary home");
    let stdout = run_doctor(home.path(), &["doctor", "--fix"]);

    // Contexere's own state may appear; nothing that belongs to a host may.
    let created: Vec<String> = std::fs::read_dir(home.path())
        .expect("list the temporary home")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n != "contexere.db" && !n.starts_with("contexere.db-") && n != ".contexere")
        .collect();
    assert!(
        created.is_empty(),
        "doctor --fix created {created:?}\n{stdout}"
    );

    let hermes = stdout
        .lines()
        .find(|l| l.contains("Hermes"))
        .unwrap_or_else(|| panic!("no Hermes row: {stdout}"));
    assert!(hermes.contains("not installed"), "{hermes}");
    assert!(!stdout.contains("Restart Hermes"), "{stdout}");
}

#[test]
fn json_reports_an_absent_host_without_warnings() {
    let home = tempfile::tempdir().expect("create a temporary home");
    let stdout = run_doctor(home.path(), &["doctor", "--json", "--fix"]);
    let doc: serde_json::Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|e| panic!("doctor --json printed no JSON ({e}): {stdout:.200}"));
    let hermes = doc["agents"]
        .as_array()
        .expect("agents array")
        .iter()
        .find(|a| a["id"] == "hermes")
        .unwrap_or_else(|| panic!("no hermes entry: {doc}"));
    assert_eq!(hermes["present"], false, "{hermes}");
    assert_eq!(
        hermes["warnings"].as_array().map(Vec::len),
        Some(0),
        "{hermes}"
    );
    assert!(!home.path().join(".hermes").exists());
}

/// A project registration is evidence enough to check VS Code, even with no
/// user directory, as on a remote workspace (#1259 review).
#[test]
fn a_project_vscode_registration_counts_as_present() {
    let home = tempfile::tempdir().expect("create a temporary home");
    let vscode = home.path().join(".vscode");
    std::fs::create_dir_all(&vscode).expect("create .vscode");
    std::fs::write(vscode.join("mcp.json"), r#"{"servers": {}}"#).expect("write mcp.json");

    let stdout = run_doctor(home.path(), &["doctor", "--json"]);
    let doc: serde_json::Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|e| panic!("doctor --json printed no JSON ({e}): {stdout:.200}"));
    let entry = doc["agents"]
        .as_array()
        .expect("agents array")
        .iter()
        .find(|a| a["id"] == "vscode")
        .unwrap_or_else(|| panic!("no vscode entry: {doc}"));
    assert_eq!(entry["present"], true, "{entry}");
}
