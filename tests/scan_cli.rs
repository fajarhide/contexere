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
    // A cwd under the temp home, so the default `.env` walk never leaves it.
    let cwd = home.join("cwd");
    std::fs::create_dir_all(&cwd).unwrap();
    Command::new(env!("CARGO_BIN_EXE_contexere"))
        .arg("scan")
        .args(args)
        .current_dir(cwd)
        .env("HOME", home)
        .env("CONTEXERE_HOME", home.join(".contexere"))
        .env("CONTEXERE_DB_PATH", home.join("c.db"))
        .env_remove("CLAUDE_CONFIG_DIR")
        .output()
        .expect("scan should run")
}

/// Transcripts for Claude and Codex plus a `.env` root. Returns every fake value to look for.
fn fixture(home: &Path) -> Vec<String> {
    let gh = fake("ghp_", 36, 1);
    let st = fake("sk_live_", 24, 2);
    let in_cmd = fake("ghp_", 36, 3);
    let shapeless = fake("", 20, 4);
    let codex_key = fake("ghp_", 36, 6);
    let pem: Vec<String> = (10..13).map(|n| fake("", 64, n)).collect();
    let pem_text = format!(
        "-----BEGIN RSA PRIVATE KEY-----\n{}\n-----END RSA PRIVATE KEY-----",
        pem.join("\n")
    );
    let proj = home.join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    std::fs::write(proj.join(".env"), format!("SOME_KEY={shapeless}\n")).unwrap();
    std::fs::create_dir_all(home.join(".contexere")).unwrap();
    std::fs::write(
        home.join(".contexere/config.toml"),
        format!("[scan]\nknown_sources = [\"{}\"]\n", proj.display()),
    )
    .unwrap();

    let dir = home.join(".claude/projects/p");
    std::fs::create_dir_all(&dir).unwrap();
    let lines = [
        serde_json::json!({"type":"assistant","timestamp":"2026-11-29T10:00:00Z","message":{"content":[
            {"type":"tool_use","id":"t1","name":"Bash","input":{"command":"cat .env"}}]}}),
        serde_json::json!({"type":"user","timestamp":"2026-11-29T10:00:01Z","message":{"content":[
            {"type":"tool_result","tool_use_id":"t1","content":format!("GITHUB_TOKEN={gh}")}]}}),
        serde_json::json!({"type":"user","timestamp":"2026-10-12T09:00:00Z","message":{"content":
            format!("here is my key {st}")}}),
        serde_json::json!({"type":"assistant","timestamp":"2026-11-30T10:00:00Z","message":{"content":[
            {"type":"tool_use","id":"t2","name":"Bash","input":{"command":format!("curl -H 'Authorization: Bearer {in_cmd}' h")}}]}}),
        serde_json::json!({"type":"user","timestamp":"2026-11-30T10:00:01Z","message":{"content":[
            {"type":"tool_result","tool_use_id":"t2","content":format!("SOME_KEY={shapeless}")}]}}),
        serde_json::json!({"type":"user","timestamp":"2026-11-30T10:00:02Z","message":{"content":[
            {"type":"tool_result","tool_use_id":"t2","content":pem_text}]}}),
    ];
    let body: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    std::fs::write(dir.join("s.jsonl"), body.join("\n")).unwrap();

    let cdir = home.join(".codex/sessions/2026/12/01");
    std::fs::create_dir_all(&cdir).unwrap();
    let cline = serde_json::json!({"timestamp":"2026-12-01T10:00:00Z",
        "payload":{"output":format!("export K={codex_key}")}});
    std::fs::write(cdir.join("rollout.jsonl"), cline.to_string()).unwrap();

    let mut values = vec![gh, st, in_cmd, shapeless, codex_key];
    values.extend(pem);
    values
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
    // The fixture must really be found, or the absence checks below prove nothing.
    assert_eq!(out.status.code(), Some(1));
    let so = text(&out.stdout);
    for needle in ["github", "private key", "known", "Codex 1"] {
        assert!(so.contains(needle), "{needle} missing from the report");
    }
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
            for w in v.as_bytes().windows(8) {
                assert!(
                    !s.contains(std::str::from_utf8(w).unwrap()),
                    "an 8-char slice of a value reached the output"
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

#[test]
fn json_names_the_report_path_or_null() {
    let home = tempfile::tempdir().unwrap();
    fixture(home.path());
    let report = home.path().join("r.md");
    let out = scan(
        home.path(),
        &["--json", "--report", report.to_str().unwrap()],
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["report"], report.to_str().unwrap());

    // A report path under a regular file cannot be written.
    let blocked = home.path().join("r.md/x.md");
    let out = scan(
        home.path(),
        &["--json", "--report", blocked.to_str().unwrap()],
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(v["report"].is_null());
    assert!(text(&out.stderr).contains("could not write the report"));
}

#[test]
fn unreadable_session_path_exits_2() {
    let home = tempfile::tempdir().unwrap();
    let missing = home.path().join("nope.jsonl");
    for p in [missing.as_path(), home.path()] {
        let out = scan(home.path(), &["--session", p.to_str().unwrap()]);
        assert_eq!(out.status.code(), Some(2), "{}", p.display());
        assert!(
            text(&out.stderr).contains("--session"),
            "{}",
            text(&out.stderr)
        );
    }
}

#[test]
fn malformed_scan_config_exits_2() {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join(".contexere")).unwrap();
    std::fs::write(
        home.path().join(".contexere/config.toml"),
        "[scan]\nignore = 5\n",
    )
    .unwrap();
    let out = scan(home.path(), &[]);
    assert_eq!(out.status.code(), Some(2));
    assert!(
        text(&out.stderr).contains("[scan]"),
        "{}",
        text(&out.stderr)
    );
}
