//! The pre-hook refuses an agent's Write or Edit into the vault, also through the real
//! path of a linked config dir (#1300).

#![cfg(unix)]

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

fn pre_hook(home: &Path, tool: &str, file: &Path) -> String {
    let payload = serde_json::json!({"tool_name": tool, "tool_input": {"file_path": file}});
    let mut child = Command::new(env!("CARGO_BIN_EXE_contexere"))
        .arg("--pre-hook")
        .current_dir(home)
        .env("HOME", home)
        .env("CONTEXERE_CONFIG_HOME", home.join(".contexere"))
        .env("CONTEXERE_DATA_HOME", home.join("data"))
        .env_remove("CONTEXERE_PASSTHROUGH")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the binary should start");
    child
        .stdin
        .take()
        .expect("piped stdin")
        .write_all(payload.to_string().as_bytes())
        .expect("the payload reaches the hook");
    let out = child.wait_with_output().expect("the hook exits");
    assert!(out.status.success(), "{out:?}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn refuses_writes_into_a_linked_vault_by_its_real_path() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let real = dir.path().join("disk/contexere");
    std::fs::create_dir_all(real.join("vault")).expect("the real vault dir");
    let home = dir.path().join("home");
    std::fs::create_dir_all(&home).expect("a home");
    std::os::unix::fs::symlink(&real, home.join(".contexere")).expect("the link");

    for tool in ["Write", "Edit", "MultiEdit"] {
        let by_link = pre_hook(&home, tool, &home.join(".contexere/vault/identity"));
        let by_real = pre_hook(&home, tool, &real.join("vault/identity"));
        let elsewhere = pre_hook(&home, tool, &real.join("notes/identity"));
        assert!(by_link.contains("\"deny\""), "{tool} by link: {by_link}");
        assert!(
            by_real.contains("\"deny\""),
            "{tool} by real path: {by_real}"
        );
        assert!(
            elsewhere.is_empty(),
            "{tool} outside the vault: {elsewhere}"
        );
    }
}
