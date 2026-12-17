//! #353: `omni doctor --json` wrote 58 lines of human-readable report before
//! the document, so `omni doctor --json | jq .` died on the first character.
//!
//! Asserted against the real binary rather than the function, because the defect
//! was in what reached stdout, which an in-process test cannot see.

use std::process::Command;

fn doctor_stdout(args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_contexere"))
        .args(args)
        // Keep the suite off the developer's real database.
        .env(
            "CONTEXERE_DB_PATH",
            std::env::temp_dir().join("omni_doctor_json.db"),
        )
        .output()
        .expect("doctor should run");

    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn emits_nothing_but_the_document_on_stdout() {
    let stdout = doctor_stdout(&["doctor", "--json"]);

    let parsed: serde_json::Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|e| panic!("stdout is not one JSON document ({e}), starts: {stdout:.120}"));
    assert!(parsed.get("checks").is_some(), "missing checks: {parsed}");
}

/// `--fix` lets `doctor_check` call the installers, which report too. Their
/// output leaked even after the doctor path itself was fixed, so both are
/// asserted.
#[test]
fn stays_parseable_when_fix_runs_the_installers() {
    let stdout = doctor_stdout(&["doctor", "--json", "--fix"]);

    let parsed: serde_json::Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|e| panic!("--fix stdout is not one JSON document ({e}): {stdout:.120}"));
    assert!(parsed.get("healthy").is_some(), "missing healthy: {parsed}");
}

/// The report is the point of the human path; capturing it for `--json` must not
/// silence it here.
#[test]
fn still_prints_the_report_without_json() {
    let stdout = doctor_stdout(&["doctor"]);

    // The heading carried a colon until #685 gave the list fixed columns and took
    // the name from `AgentIntegration::name()`, so the row is asserted by what it
    // is for: this host, and what OMNI is allowed to do on it.
    let row = stdout
        .lines()
        .find(|l| l.contains("Claude Code"))
        .unwrap_or_else(|| panic!("human doctor lost its per-agent report: {stdout:.200}"));
    assert!(row.contains("Full"), "row lost its tier: {row}");
}

/// `doctor` run on a temp home, isolated from the developer's own configs.
#[cfg(unix)]
fn doctor_in(home: &std::path::Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_contexere"))
        .args(args)
        .current_dir(home)
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("CONTEXERE_CONFIG_HOME", home.join("cx-config"))
        .env("CONTEXERE_DATA_HOME", home.join("cx-data"))
        .env("CONTEXERE_DB_PATH", home.join("doctor.db"))
        .env("CONTEXERE_VAULT_BACKEND", "file")
        .env_remove("CONTEXERE_HOME")
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("CODEX_HOME")
        .output()
        .expect("doctor should run")
}

/// A temp home with one adoptable literal MCP key and one in args: doctor counts
/// both, prints no value, and creates no vault (#1094).
#[cfg(unix)]
#[test]
fn counts_plain_mcp_keys_without_printing_them() {
    const CANARY: &str = "canary-doctor-7c2d";
    let home = tempfile::tempdir().expect("tmp");
    let config = serde_json::json!({
        "mcpServers": {"github": {"command": "npx", "args": ["-y", "@x/github"],
            "env": {"GITHUB_TOKEN": CANARY}},
            "search": {"command": "npx", "args": ["-y", "@x/search", "--api-token", CANARY]}}
    });
    std::fs::write(home.path().join(".claude.json"), config.to_string()).expect("write");
    let out = doctor_in(home.path(), &["doctor", "--json"]);
    let said = |b: &[u8]| String::from_utf8_lossy(b).contains(CANARY);
    assert!(
        !said(&out.stdout) && !said(&out.stderr),
        "doctor printed a value"
    );
    let v: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("stdout is one JSON document");
    assert_eq!(v["plain_mcp_keys"], 1, "{v}");
    assert_eq!(v["plain_mcp_keys_by_hand"], 1, "{v}");
    assert_eq!(v["vault_backend"], "file", "{v}");
    assert!(
        !home.path().join("cx-config/vault").exists(),
        "doctor created the vault dir"
    );
}

/// A config that does not parse makes the count unknown, never `none` (#1094 review).
#[cfg(unix)]
#[test]
fn an_unparseable_config_makes_the_count_unknown() {
    let home = tempfile::tempdir().expect("tmp");
    std::fs::write(home.path().join(".claude.json"), "{\"mcpServers\": {").expect("write");
    let out = doctor_in(home.path(), &["doctor", "--json"]);
    let v: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("stdout is one JSON document");
    assert!(v["plain_mcp_keys"].is_null(), "{v}");
    assert!(v["plain_mcp_keys_by_hand"].is_null(), "{v}");
    let text = doctor_in(home.path(), &["doctor"]);
    let text = String::from_utf8_lossy(&text.stdout);
    assert!(
        text.contains("mcp keys: unknown, a host config could not be read (Claude Code)"),
        "{text}"
    );
}
