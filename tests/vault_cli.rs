//! `contexere vault set | rm | list` end to end (#1094): a value goes in, and no
//! command output ever carries it back out.

#![cfg(unix)]

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

const VALUE: &str = "canary";

fn vault(home: &Path, args: &[&str], stdin: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_contexere"))
        .arg("vault")
        .args(args)
        .env("HOME", home)
        .env("CONTEXERE_CONFIG_HOME", home.join("config"))
        .env("CONTEXERE_DATA_HOME", home.join("data"))
        .env("CONTEXERE_VAULT_BACKEND", "file")
        .env_remove("CONTEXERE_HOME")
        .env_remove("CONTEXERE_DB_PATH")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("vault should run");
    // A run refused before it reads stdin closes the pipe; that EPIPE is not a failure.
    let _ = child
        .stdin
        .take()
        .expect("stdin")
        .write_all(stdin.as_bytes());
    child.wait_with_output().expect("vault should finish")
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn list_json(home: &Path) -> (String, serde_json::Value) {
    let out = vault(home, &["list", "--json"], "");
    assert_eq!(out.status.code(), Some(0));
    let raw = String::from_utf8_lossy(&out.stdout).to_string();
    let doc = serde_json::from_str(&raw).expect("list --json is JSON");
    (raw, doc)
}

#[test]
fn set_reads_stdin_when_piped() {
    let home = tempfile::tempdir().unwrap();
    let out = vault(home.path(), &["set", "gh", "--note", "x"], VALUE);
    assert_eq!(out.status.code(), Some(0));
    assert!(!text(&out).contains(VALUE), "set echoed the value");
}

#[test]
fn list_json_has_no_value_and_matches_contract() {
    let home = tempfile::tempdir().unwrap();
    let out = vault(
        home.path(),
        &["set", "gh", "--note", "x"],
        &format!("{VALUE}\n"),
    );
    assert_eq!(out.status.code(), Some(0));
    assert!(!text(&out).contains(VALUE), "set printed the value");
    let table = vault(home.path(), &["list"], "");
    assert_eq!(table.status.code(), Some(0));
    assert!(!text(&table).contains(VALUE), "list printed the value");
    assert!(String::from_utf8_lossy(&table.stdout).contains("gh"));
    let json = vault(home.path(), &["list", "--json"], "");
    assert!(
        !text(&json).contains(VALUE),
        "list --json printed the value"
    );
    let (_, doc) = list_json(home.path());

    assert_eq!(doc["version"], "1");
    let here = doc["here"].as_str().expect("here is a string");
    assert!(!here.is_empty());
    let keys = doc["keys"].as_array().expect("keys");
    assert_eq!(keys.len(), 1);
    let k = &keys[0];
    assert_eq!(k["name"], "gh");
    assert_eq!(k["note"], "x");
    assert!(k["used_by"].is_array());
    assert!(k["set_at"].as_i64().is_some_and(|t| t > 0));
    assert_eq!(k["unlocked"][here], true);
    assert!(k["last_use"].is_null());
    assert_eq!(k["uses_7d"], 0);
    assert_eq!(k["uses"], serde_json::json!([]));
    assert_eq!(k["seen"], serde_json::json!([]));
    let guard = &doc["guard"];
    assert_eq!(guard["held_30d"], 0);
    assert_eq!(guard["sessions_30d"], 0);
    assert!(guard["last_held"].is_null());

    // Same field names as the fixture the desktop app is tested against.
    let fixture: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("apps/desktop/fixtures/active/vault-list.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let names = |v: &serde_json::Value| {
        let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
        k.sort();
        k
    };
    assert_eq!(names(&doc), names(&fixture));
    assert_eq!(names(k), names(&fixture["keys"][0]));
    assert_eq!(names(guard), names(&fixture["guard"]));
}

#[test]
fn list_json_shows_uses_and_refusals() {
    let home = tempfile::tempdir().unwrap();
    assert_eq!(
        vault(home.path(), &["set", "gh"], VALUE).status.code(),
        Some(0)
    );
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let used = home.path().join("config/vault/used");
    std::fs::create_dir_all(&used).unwrap();
    let mut lines = format!("{} old-tool\n", now - 30 * 86400);
    for i in 0..25 {
        lines.push_str(&format!("{} gh-cli\n", now - 25 + i));
    }
    std::fs::write(used.join("gh"), lines).unwrap();

    let audit = home.path().join("data/audit.jsonl");
    std::fs::create_dir_all(audit.parent().unwrap()).unwrap();
    let iso = |t: i64| {
        chrono::DateTime::from_timestamp(t, 0)
            .unwrap()
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    };
    std::fs::write(
        &audit,
        format!(
            "{{\"time\":\"{}\",\"agent\":\"a\",\"action\":\"read\",\"source\":\"old.env\",\"result\":\"refused\"}}\n\
             {{\"time\":\"{}\",\"agent\":\"a\",\"action\":\"read\",\"source\":\"~/.portico\",\"result\":\"refused\"}}\n",
            iso(now - 40 * 86400),
            iso(now - 60),
        ),
    )
    .unwrap();

    let (_, doc) = list_json(home.path());
    let here = doc["here"].as_str().unwrap().to_string();
    let k = &doc["keys"][0];
    let uses = k["uses"].as_array().unwrap();
    assert_eq!(uses.len(), 20);
    assert_eq!(k["uses_7d"], 25);
    assert_eq!(uses[0]["at"], now - 1);
    assert_eq!(k["last_use"], uses[0]);
    assert_eq!(
        uses[0],
        serde_json::json!({"at": now - 1, "agent": {"id": "run", "name": "gh-cli"}, "machine": here, "how": "run"})
    );
    assert_eq!(doc["guard"]["held_30d"], 1);
    assert_eq!(doc["guard"]["last_held"]["what"], "~/.portico");
    assert_eq!(doc["guard"]["last_held"]["at"], now - 60);
}

#[test]
fn list_json_on_empty_machine() {
    let home = tempfile::tempdir().unwrap();
    let (_, doc) = list_json(home.path());
    assert_eq!(doc["keys"], serde_json::json!([]));
    assert!(doc["here"].as_str().is_some_and(|h| !h.is_empty()));
    assert!(
        !home.path().join("config/vault").exists(),
        "list created the vault dir"
    );
}

#[test]
fn rm_then_list_is_empty() {
    let home = tempfile::tempdir().unwrap();
    assert_eq!(
        vault(home.path(), &["set", "gh"], VALUE).status.code(),
        Some(0)
    );
    let out = vault(home.path(), &["rm", "gh"], "");
    assert_eq!(out.status.code(), Some(0));
    assert!(!text(&out).contains(VALUE), "rm printed the value");
    let (_, doc) = list_json(home.path());
    assert_eq!(doc["keys"], serde_json::json!([]));
}

#[test]
fn set_refuses_empty_and_bad_names() {
    let home = tempfile::tempdir().unwrap();
    let out = vault(home.path(), &["set", "gh"], "\n");
    assert_eq!(out.status.code(), Some(1));
    let out = vault(home.path(), &["set", "Bad/Name"], VALUE);
    assert_ne!(out.status.code(), Some(0));
    assert!(!text(&out).contains(VALUE));
    assert!(
        !home.path().join("config/vault").exists(),
        "a refused set created the vault dir"
    );
    let out = vault(home.path(), &["set"], VALUE);
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn unknown_subcommand_is_refused() {
    let home = tempfile::tempdir().unwrap();
    let out = vault(home.path(), &["get", "gh"], "");
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("vault set"));
}

#[test]
fn stray_arguments_are_refused_without_echo() {
    let home = tempfile::tempdir().unwrap();
    let flag = format!("--sk-{VALUE}");
    let runs: [&[&str]; 6] = [
        &["set", "gh", VALUE],
        &["set", "gh", &flag],
        &["rm", "gh", "--note", VALUE],
        &["list", VALUE],
        &["list", &flag],
        &["set", "gh", "--json"],
    ];
    for args in runs {
        let out = vault(home.path(), args, "piped");
        assert_eq!(out.status.code(), Some(2), "{:?} was accepted", args.len());
        assert!(!text(&out).contains(VALUE), "a refused argument was echoed");
    }
    assert!(
        !home.path().join("config/vault").exists(),
        "a refused run created the vault dir"
    );
}

#[test]
fn set_refuses_a_value_over_64_kib() {
    let home = tempfile::tempdir().unwrap();
    let out = vault(home.path(), &["set", "big"], &"x".repeat(64 * 1024 + 1));
    assert_eq!(out.status.code(), Some(1));
    assert!(!home.path().join("config/vault").exists());
    let out = vault(home.path(), &["set", "fits"], &"x".repeat(64 * 1024));
    assert_eq!(out.status.code(), Some(0));
}
