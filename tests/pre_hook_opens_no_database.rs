//! The pre-hook keeps no state, so it must not create or open the database (#1216).

#![cfg(unix)]

use std::io::Write;
use std::process::{Command, Stdio};

#[test]
fn leaves_the_database_file_uncreated() {
    let home = tempfile::tempdir().expect("a temp home for the hook");
    let db = home.path().join("data").join("c.db");
    let payload =
        r#"{"session_id":"s1","tool_name":"Bash","tool_input":{"command":"cat notes.txt"}}"#;

    let mut child = Command::new(env!("CARGO_BIN_EXE_contexere"))
        .arg("--pre-hook")
        .current_dir(home.path())
        .env("HOME", home.path())
        .env("CONTEXERE_HOME", home.path().join(".contexere"))
        .env("CONTEXERE_DB_PATH", &db)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the binary should start");
    child
        .stdin
        .take()
        .expect("the hook's stdin is piped")
        .write_all(payload.as_bytes())
        .expect("the payload reaches the hook");
    let out = child
        .wait_with_output()
        .expect("the hook exits and its output is read");

    assert!(out.status.success(), "{out:?}");
    assert!(
        !db.exists() && !db.parent().is_some_and(|dir| dir.exists()),
        "the pre-hook created the database at {}",
        db.display()
    );
}
