//! `contexere run` end to end (#1094): vault values reach the child's environment
//! and nothing else. Run's own stdout stays empty, since the child's stdout is an
//! MCP stdio channel; tests compare values in the child and never print them.

#![cfg(unix)]

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

const VALUE: &str = "canary-run-7c1d";

fn contexere(home: &Path, args: &[&str], stdin: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_contexere"))
        .args(args)
        .current_dir(home)
        .env("HOME", home)
        .env("CONTEXERE_CONFIG_HOME", home.join("config"))
        .env("CONTEXERE_DATA_HOME", home.join("data"))
        .env("CONTEXERE_VAULT_BACKEND", "file")
        .env("EXPECTED", VALUE)
        .env_remove("CONTEXERE_HOME")
        .env_remove("CONTEXERE_DB_PATH")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("contexere should start");
    let _ = child
        .stdin
        .take()
        .expect("stdin")
        .write_all(stdin.as_bytes());
    child.wait_with_output().expect("contexere should finish")
}

/// A home with `gh` set to `VALUE`.
fn home_with_gh() -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    let out = contexere(home.path(), &["vault", "set", "gh"], VALUE);
    assert_eq!(out.status.code(), Some(0));
    home
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).to_string()
}

fn assert_quiet(out: &Output) {
    assert!(out.stdout.is_empty(), "run wrote to stdout");
    assert!(!stderr(out).contains(VALUE), "run printed the value");
}

#[test]
fn child_gets_the_value() {
    let home = home_with_gh();
    let out = contexere(
        home.path(),
        &[
            "run",
            "--env",
            "T=vault:gh",
            "--",
            "sh",
            "-c",
            r#"test "$T" = "$EXPECTED""#,
        ],
        "",
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "the child did not see the value"
    );
    assert_quiet(&out);
}

#[test]
fn missing_key_fails_before_child() {
    let home = home_with_gh();
    let out = contexere(
        home.path(),
        &[
            "run",
            "--env",
            "T=vault:gh",
            "--env",
            "U=vault:nope",
            "--",
            "sh",
            "-c",
            "touch ran",
        ],
        "",
    );
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("nope"),
        "stderr does not name the key"
    );
    assert!(!home.path().join("ran").exists(), "the child ran");
    assert!(
        !home.path().join("config/vault/used/gh").exists(),
        "a use was recorded for a run that never started"
    );
    assert_quiet(&out);
}

#[test]
fn locked_vault_fails_before_child() {
    let home = home_with_gh();
    std::fs::remove_file(home.path().join("config/vault/identity")).unwrap();
    let out = contexere(
        home.path(),
        &["run", "--env", "T=vault:gh", "--", "sh", "-c", "touch ran"],
        "",
    );
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("cannot be unlocked on this machine"),
        "stderr does not say the vault is locked"
    );
    assert!(!home.path().join("ran").exists(), "the child ran");
    assert_quiet(&out);
}

#[test]
fn missing_key_is_found_before_the_vault_is_unlocked() {
    let home = home_with_gh();
    std::fs::remove_file(home.path().join("config/vault/identity")).unwrap();
    let out = contexere(
        home.path(),
        &[
            "run",
            "--env",
            "T=vault:gh",
            "--env",
            "U=vault:nope",
            "--",
            "sh",
            "-c",
            "touch ran",
        ],
        "",
    );
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("nope"),
        "the identity was touched first"
    );
    assert!(!home.path().join("ran").exists(), "the child ran");
    assert_quiet(&out);
}

#[test]
fn args_after_dashdash_are_verbatim() {
    let home = home_with_gh();
    let out = contexere(
        home.path(),
        &[
            "run",
            "--env",
            "T=vault:gh",
            "--",
            "sh",
            "-c",
            r#"printf "%s|" "$@""#,
            "x",
            "-y",
            "--env",
            "Z",
        ],
        "",
    );
    assert_eq!(out.status.code(), Some(0));
    // All of stdout is the child's: run added nothing.
    assert_eq!(String::from_utf8_lossy(&out.stdout), "-y|--env|Z|");
    assert!(!stderr(&out).contains(VALUE), "run printed the value");
}

#[test]
fn no_dashdash_is_an_error() {
    let home = home_with_gh();
    let pasted = "pasted-raw-value-91ab";
    let env = format!("T={pasted}");
    let bad_name = format!("{pasted}=vault:gh");
    let bad_key = format!("T=vault:{pasted}/x");
    let cases: Vec<Vec<&str>> = vec![
        vec!["run", "--env", "T=vault:gh", "sh", "-c", "touch ran"],
        vec!["run", "--env", "T=vault:gh", "--"],
        vec!["run", "--", "sh", "-c", "touch ran"],
        vec!["run", "--env"],
        vec!["run", "--env", &env, "--", "sh", "-c", "touch ran"],
        vec!["run", "--env", &bad_name, "--", "sh", "-c", "touch ran"],
        vec!["run", "--env", &bad_key, "--", "sh", "-c", "touch ran"],
        vec!["run", pasted, "--", "sh", "-c", "touch ran"],
        vec![
            "run",
            "--env",
            "T=vault:gh",
            "--env",
            "T=vault:gh",
            "--",
            "sh",
            "-c",
            "touch ran",
        ],
    ];
    for args in cases {
        let out = contexere(home.path(), &args, "");
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(
            !stderr(&out).contains(pasted),
            "{args:?} echoed an argument"
        );
        assert!(!home.path().join("ran").exists(), "{args:?} ran the child");
        assert_quiet(&out);
    }
}

#[test]
fn use_is_recorded() {
    let home = home_with_gh();
    let out = contexere(
        home.path(),
        &[
            "run",
            "--env",
            "T=vault:gh",
            "--env",
            "U=vault:gh",
            "--",
            "sh",
            "-c",
            "true",
        ],
        "",
    );
    assert_eq!(out.status.code(), Some(0));
    assert_quiet(&out);
    let used = std::fs::read_to_string(home.path().join("config/vault/used/gh")).unwrap();
    let lines: Vec<&str> = used.lines().collect();
    assert_eq!(lines.len(), 1, "one use per key per run");
    assert!(lines[0].ends_with(" sh"), "the use names the program");
}

#[test]
fn unknown_program_exits_127() {
    let home = home_with_gh();
    let out = contexere(
        home.path(),
        &["run", "--env", "T=vault:gh", "--", "no-such-program-3f9"],
        "",
    );
    assert_eq!(out.status.code(), Some(127));
    assert!(stderr(&out).contains("no-such-program-3f9"));
    assert_quiet(&out);
}
