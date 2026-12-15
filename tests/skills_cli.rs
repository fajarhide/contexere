//! `contexere skills status` end to end on a temp HOME with fabricated skill folders.

use std::path::Path;
use std::process::Command;

fn write(p: &Path, body: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, body).unwrap();
}

fn run(home: &Path, args: &[&str]) -> (i32, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_contexere"))
        .arg("skills")
        .args(args)
        .env("HOME", home)
        .env("CONTEXERE_HOME", home.join("cfg"))
        // Set, not removed: Windows ignores HOME, so the host dirs must be named.
        .env("CLAUDE_CONFIG_DIR", home.join(".claude"))
        .env("CODEX_HOME", home.join(".codex"))
        .output()
        .expect("skills should run");
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&o.stdout).into_owned(),
    )
}

#[test]
fn lists_one_row_per_skill_per_agent_and_as_json() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    write(&h.join("cfg/skills/alpha/SKILL.md"), "v1");
    write(&h.join(".claude/skills/alpha/SKILL.md"), "v1");
    write(
        &h.join("cfg/skills.lock.json"),
        &format!(
            "{{\"version\":1,\"agents\":{{\"claude\":{{\"alpha\":\"{}\"}}}}}}",
            contexere_digest(&h.join("cfg/skills/alpha"))
        ),
    );
    let (code, out) = run(h, &["status"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("alpha") && out.contains("in sync") && out.contains("not installed"),
        "{out}"
    );
    let (_, json) = run(h, &["status", "--json"]);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["rows"].as_array().unwrap().len(), 2);
    assert_eq!(run(h, &["bogus"]).0, 2);
}

fn contexere_digest(dir: &Path) -> String {
    contexere::cli::skills::digest_dir(dir).unwrap()
}
