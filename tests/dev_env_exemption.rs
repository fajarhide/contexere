//! A `.env` file listed in `CONTEXERE_DEV_ENV` may be printed; an unlisted one is
//! still refused before it runs (#1118).

#![cfg(unix)]

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

fn pre_hook(home: &Path, cwd: &Path, command: &str, dev_env: Option<&str>) -> String {
    let payload = format!(
        r#"{{"session_id":"s1","tool_name":"Bash","tool_input":{{"command":"{command}"}}}}"#
    );
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_contexere"));
    cmd.arg("--pre-hook")
        .current_dir(cwd)
        .env("HOME", home)
        .env("CONTEXERE_HOME", home.join(".contexere"))
        .env("CONTEXERE_DB_PATH", home.join("c.db"))
        .env_remove("CONTEXERE_DEV_ENV")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(list) = dev_env {
        cmd.env("CONTEXERE_DEV_ENV", list);
    }
    let mut child = cmd.spawn().expect("the binary should start");
    child
        .stdin
        .take()
        .expect("the hook's stdin is piped")
        .write_all(payload.as_bytes())
        .expect("the payload reaches the hook");
    let out = child.wait_with_output().expect("the hook exits");
    assert!(out.status.success(), "{out:?}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn lets_a_listed_dev_env_through_and_still_refuses_the_rest() {
    let home = tempfile::tempdir().expect("a temp home");
    let repo = home.path().join("proj");
    std::fs::create_dir_all(repo.join(".git")).expect("a git work tree");
    let listed = format!("{}/.env.local", repo.display());

    // Unlisted, the dev file is refused like any other.
    assert!(pre_hook(home.path(), &repo, "cat .env.local", None).contains("deny"));
    // Listed, it runs; the production file beside it is still refused.
    let dev = pre_hook(home.path(), &repo, "cat .env.local", Some(&listed));
    assert!(!dev.contains("deny"), "{dev}");
    assert!(pre_hook(home.path(), &repo, "cat .env", Some(&listed)).contains("deny"));
}
