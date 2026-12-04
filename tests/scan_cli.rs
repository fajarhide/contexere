//! `contexere scan` end to end: the report names the route and fix, never the value.

#![cfg(unix)]

use std::path::Path;
use std::process::{Command, Output};

/// Fake key built at runtime so no key-shaped literal sits in the source.
fn fake(prefix: &str, len: usize, seed: u64) -> String {
    const SET: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let mut x = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    let mut s = prefix.to_string();
    for _ in 0..len {
        x = x
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        s.push(SET[(x >> 33) as usize % SET.len()] as char);
    }
    s
}

fn scan(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_contexere"))
        .arg("scan")
        .args(args)
        .env("HOME", home)
        .env("CONTEXERE_HOME", home.join(".contexere"))
        .env("CONTEXERE_DB_PATH", home.join("c.db"))
        .env_remove("CLAUDE_CONFIG_DIR")
        .output()
        .expect("scan should run")
}

/// A Claude transcript where one key came back from `cat .env` and one was pasted.
fn fixture(home: &Path) -> [String; 2] {
    let gh = fake("ghp_", 36, 1);
    let st = fake("sk_live_", 24, 2);
    let dir = home.join(".claude/projects/p");
    std::fs::create_dir_all(&dir).unwrap();
    let lines = [
        serde_json::json!({"type":"assistant","timestamp":"2026-11-29T10:00:00Z","message":{"content":[
            {"type":"tool_use","id":"t1","name":"Bash","input":{"command":"cat .env"}}]}}),
        serde_json::json!({"type":"user","timestamp":"2026-11-29T10:00:01Z","message":{"content":[
            {"type":"tool_result","tool_use_id":"t1","content":format!("GITHUB_TOKEN={gh}")}]}}),
        serde_json::json!({"type":"user","timestamp":"2026-10-12T09:00:00Z","message":{"content":
            format!("here is my key {st}")}}),
    ];
    let body: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    std::fs::write(dir.join("s.jsonl"), body.join("\n")).unwrap();
    [gh, st]
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

#[test]
fn finds_a_leaked_key_and_exits_1() {
    let home = tempfile::tempdir().unwrap();
    fixture(home.path());
    let out = scan(home.path(), &[]);
    let so = text(&out.stdout);
    assert_eq!(out.status.code(), Some(1), "{so}");
    assert!(so.contains("github"), "{so}");
    assert!(so.contains("fp "), "{so}");
    assert!(so.contains("tool output (Bash: cat .env)"), "{so}");
    assert!(so.contains("you pasted it"), "{so}");
    assert!(so.contains("Report:"), "{so}");
}

#[test]
fn never_prints_a_value() {
    let home = tempfile::tempdir().unwrap();
    let values = fixture(home.path());
    let report = home.path().join("r.md");
    let out = scan(home.path(), &["--report", report.to_str().unwrap()]);
    let json = scan(home.path(), &["--json"]);
    let mut seen = vec![
        text(&out.stdout),
        text(&out.stderr),
        text(&json.stdout),
        text(&json.stderr),
        std::fs::read_to_string(&report).unwrap(),
    ];
    // The default report goes under the temp home too.
    for e in std::fs::read_dir(home.path().join(".contexere/scan")).unwrap() {
        seen.push(std::fs::read_to_string(e.unwrap().path()).unwrap());
    }
    for v in &values {
        for s in &seen {
            assert!(!s.contains(v.as_str()), "a whole value reached the output");
            for w in v.as_bytes().windows(12) {
                assert!(
                    !s.contains(std::str::from_utf8(w).unwrap()),
                    "a 12-char slice of a value reached the output"
                );
            }
        }
    }
}

#[test]
fn clean_exits_0_and_says_not_found() {
    let home = tempfile::tempdir().unwrap();
    let out = scan(home.path(), &[]);
    let so = text(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "{so}");
    for a in ["Claude Code", "Codex", "Gemini"] {
        assert!(so.contains(&format!("{a} not found")), "{so}");
    }
}

#[test]
fn json_output_parses() {
    let home = tempfile::tempdir().unwrap();
    fixture(home.path());
    let out = scan(home.path(), &["--json"]);
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).expect("one JSON document");
    assert!(v.get("coverage").is_some());
    assert!(v["findings"].as_array().is_some_and(|f| !f.is_empty()));
    assert!(v.get("unreadable_lines").is_some());
}

#[test]
fn bad_flag_exits_2() {
    let home = tempfile::tempdir().unwrap();
    let out = scan(home.path(), &["--agnt", "claude"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(text(&out.stderr).contains("USAGE"), "{}", text(&out.stderr));
}

#[test]
fn bad_values_exit_2_and_write_nothing() {
    let home = tempfile::tempdir().unwrap();
    fixture(home.path());
    let cwd = tempfile::tempdir().unwrap();
    let cases: [&[&str]; 5] = [
        &["--since", "2026-13-40"],
        &["--agent", "cursor"],
        &["--report", "--json"],
        &["--report"],
        &["--since", "--json"],
    ];
    for args in cases {
        let out = Command::new(env!("CARGO_BIN_EXE_contexere"))
            .arg("scan")
            .args(args)
            .current_dir(cwd.path())
            .env("HOME", home.path())
            .env("CONTEXERE_HOME", home.path().join(".contexere"))
            .env("CONTEXERE_DB_PATH", home.path().join("c.db"))
            .env_remove("CLAUDE_CONFIG_DIR")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(text(&out.stderr).contains("USAGE"), "{args:?}");
    }
    assert_eq!(std::fs::read_dir(cwd.path()).unwrap().count(), 0);
    assert!(!home.path().join(".contexere/scan").exists());
}

#[test]
fn agent_all_is_accepted() {
    let home = tempfile::tempdir().unwrap();
    assert_eq!(
        scan(home.path(), &["--agent", "all"]).status.code(),
        Some(0)
    );
}

#[test]
fn writes_the_report_to_the_given_path() {
    let home = tempfile::tempdir().unwrap();
    fixture(home.path());
    let report = home.path().join("sub/r.md");
    scan(home.path(), &["--report", report.to_str().unwrap()]);
    assert!(report.exists());
}
