//! `contexere vault adopt` end to end (#1094): literal keys leave every host's MCP
//! config for the vault, and each entry starts through `contexere run`. Tests compare
//! values and never print them.

#![cfg(unix)]

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};

const CANARY: &str = "canary-adopt-4b1e";

fn contexere(home: &Path, args: &[&str], stdin: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_contexere"))
        .args(args)
        .current_dir(home)
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("CONTEXERE_CONFIG_HOME", home.join("cx-config"))
        .env("CONTEXERE_DATA_HOME", home.join("cx-data"))
        .env("CONTEXERE_VAULT_BACKEND", "file")
        .env("EXPECTED", CANARY)
        .env_remove("CONTEXERE_HOME")
        .env_remove("CONTEXERE_DB_PATH")
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("CODEX_HOME")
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

fn said(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn holds(bytes: &[u8], needle: &str) -> bool {
    bytes.windows(needle.len()).any(|w| w == needle.as_bytes())
}

/// Every file under `root` with its bytes, and every directory, so a created
/// directory counts as a change.
fn tree(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    walkdir::WalkDir::new(root)
        .min_depth(1)
        .into_iter()
        .flatten()
        .map(|e| {
            let bytes = e
                .file_type()
                .is_file()
                .then(|| std::fs::read(e.path()).expect("read"));
            (e.path().to_path_buf(), bytes)
        })
        .collect()
}

fn vscode_global(home: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Code/User/globalStorage")
    } else {
        home.join(".config/Code/User/globalStorage")
    }
}

fn config_dir(home: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else {
        home.join(".config")
    }
}

/// Where each host with an MCP config reads it under `home`, and the key.
fn host_files(home: &Path) -> Vec<(PathBuf, &'static str)> {
    let g = vscode_global(home);
    vec![
        (home.join(".claude.json"), "mcpServers"),
        (home.join(".cursor/mcp.json"), "mcpServers"),
        (
            g.join("saoudrizwan.claude-dev/settings/cline_mcp_settings.json"),
            "mcpServers",
        ),
        (home.join(".gemini/settings.json"), "mcpServers"),
        (home.join(".codex/config.toml"), "mcp_servers"),
        (
            g.join("rooveterinaryinc.roo-cline/settings/cline_mcp_settings.json"),
            "mcpServers",
        ),
        (home.join(".config/opencode/opencode.json"), "mcpServers"),
        (home.join(".copilot/mcp-config.json"), "mcpServers"),
        (
            home.join(".gemini/antigravity/mcp_config.json"),
            "mcpServers",
        ),
        (
            config_dir(home).join("zed/settings.json"),
            "context_servers",
        ),
        (home.join(".vscode/mcp.json"), "servers"),
    ]
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    std::fs::write(path, text).expect("write");
}

fn github(env: Value) -> Value {
    json!({"command": "npx", "args": ["-y", "@x/github"], "env": env})
}

/// One `github` server holding the canary in every host's config; Claude Code's file
/// also has it under two projects.
fn seed_all(home: &Path) {
    for (path, key) in host_files(home) {
        if path.extension().is_some_and(|e| e == "toml") {
            write(
                &path,
                &format!(
                    "# mine\nmodel = \"x\"\n\n[{key}.github]\ncommand = \"npx\"\nargs = [\"-y\", \"@x/github\"]\n\n[{key}.github.env]\nGITHUB_TOKEN = \"{CANARY}\"\n"
                ),
            );
            continue;
        }
        let server = github(json!({"GITHUB_TOKEN": CANARY}));
        let mut config = json!({"theme": "dark", key: {"github": server}});
        if path.ends_with(".claude.json") {
            config["projects"] = json!({
                "/work/alpha": {"mcpServers": {"github": server}},
                "/work/beta": {"mcpServers": {"github": server}},
            });
        }
        write(&path, &serde_json::to_string_pretty(&config).expect("json"));
    }
}

fn adopt(home: &Path) -> Output {
    let out = contexere(home, &["vault", "adopt"], "");
    assert!(
        !holds(&out.stdout, CANARY) && !holds(&out.stderr, CANARY),
        "adopt printed a value"
    );
    out
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).expect("read")).expect("parse")
}

fn read_any(path: &Path) -> Value {
    let text = std::fs::read_to_string(path).expect("read");
    if path.extension().is_some_and(|e| e == "toml") {
        serde_json::to_value(toml::from_str::<toml::Value>(&text).expect("toml")).expect("json")
    } else {
        serde_json::from_str(&text).expect("parse")
    }
}

/// Every `github` entry in every host file, with where it sits.
fn github_entries(home: &Path) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    for (path, key) in host_files(home) {
        let config = read_any(&path);
        out.push((path.display().to_string(), config[key]["github"].clone()));
        if let Some(projects) = config.get("projects").and_then(|p| p.as_object()) {
            for (name, project) in projects {
                out.push((name.clone(), project["mcpServers"]["github"].clone()));
            }
        }
    }
    out
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array()
        .expect("array")
        .iter()
        .map(|a| a.as_str().expect("string").to_string())
        .collect()
}

fn vault_names(home: &Path) -> Vec<String> {
    let out = contexere(home, &["vault", "list", "--json"], "");
    assert_eq!(out.status.code(), Some(0), "{}", said(&out));
    let doc: Value = serde_json::from_slice(&out.stdout).expect("list json");
    let mut names: Vec<String> = doc["keys"]
        .as_array()
        .expect("keys")
        .iter()
        .map(|k| k["name"].as_str().expect("name").to_string())
        .collect();
    names.sort();
    names
}

#[test]
fn seeded_paths_are_where_the_hosts_look() {
    let home = tempfile::tempdir().unwrap();
    seed_all(home.path());
    let out = contexere(home.path(), &["carry", "list", "--json"], "");
    let rows: Value = serde_json::from_slice(&out.stdout).expect("carry json");
    let github_rows = rows
        .as_array()
        .expect("rows")
        .iter()
        .filter(|r| r["server"] == "github")
        .count();
    assert_eq!(github_rows, host_files(home.path()).len(), "{rows}");
}

#[test]
fn canary_in_zero_files() {
    let home = tempfile::tempdir().unwrap();
    seed_all(home.path());
    let out = adopt(home.path());
    assert_eq!(out.status.code(), Some(0), "{}", said(&out));
    for (path, bytes) in tree(home.path()) {
        if let Some(bytes) = bytes {
            assert!(
                !holds(&bytes, CANARY),
                "the value is still in {}",
                path.display()
            );
        }
    }
    assert_eq!(vault_names(home.path()), ["github-token"]);

    // The rewritten entry, run as written, gives the child the value.
    let entry = &read_json(&home.path().join(".claude.json"))["mcpServers"]["github"];
    let args = strs(&entry["args"]);
    let dashes = args.iter().position(|a| a == "--").expect("--");
    let mut cmd: Vec<&str> = args[..=dashes].iter().map(String::as_str).collect();
    cmd.extend(["sh", "-c", r#"test "$GITHUB_TOKEN" = "$EXPECTED""#]);
    let run = contexere(home.path(), &cmd, "");
    assert_eq!(
        run.status.code(),
        Some(0),
        "the child did not get the value"
    );
}

#[test]
fn servers_keep_command_and_args() {
    let home = tempfile::tempdir().unwrap();
    seed_all(home.path());
    assert_eq!(adopt(home.path()).status.code(), Some(0));
    let exe = std::fs::canonicalize(env!("CARGO_BIN_EXE_contexere")).unwrap();
    let entries = github_entries(home.path());
    assert_eq!(entries.len(), host_files(home.path()).len() + 2);
    for (place, entry) in entries {
        let command = entry["command"].as_str().expect("command");
        assert_eq!(std::fs::canonicalize(command).unwrap(), exe, "{place}");
        let args = strs(&entry["args"]);
        let dashes = args.iter().position(|a| a == "--").expect("--");
        assert_eq!(
            args[..dashes],
            ["run", "--env", "GITHUB_TOKEN=vault:github-token"],
            "{place}"
        );
        assert_eq!(args[dashes + 1..], ["npx", "-y", "@x/github"], "{place}");
        let env = entry.get("env").and_then(|e| e.as_object());
        assert!(
            env.is_none_or(|e| !e.contains_key("GITHUB_TOKEN")),
            "{place}"
        );
    }
}

#[test]
fn codex_toml_keeps_its_comments() {
    let home = tempfile::tempdir().unwrap();
    seed_all(home.path());
    assert_eq!(adopt(home.path()).status.code(), Some(0));
    let text = std::fs::read_to_string(home.path().join(".codex/config.toml")).unwrap();
    assert!(text.starts_with("# mine\nmodel = \"x\"\n"), "{text}");
}

#[test]
fn second_adopt_is_byte_identical() {
    let home = tempfile::tempdir().unwrap();
    seed_all(home.path());
    assert_eq!(adopt(home.path()).status.code(), Some(0));
    let before = tree(home.path());
    let out = adopt(home.path());
    assert_eq!(out.status.code(), Some(0), "{}", said(&out));
    assert!(
        tree(home.path()) == before,
        "the second adopt changed a file"
    );
}

/// A literal added later to an adopted entry is left alone: wrapping again would
/// nest `contexere run` inside `contexere run`.
#[test]
fn an_adopted_entry_is_never_wrapped_twice() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join(".cursor/mcp.json");
    write(
        &path,
        &json!({"mcpServers": {"github": github(json!({"GITHUB_TOKEN": CANARY}))}}).to_string(),
    );
    assert_eq!(adopt(home.path()).status.code(), Some(0));
    let mut config = read_json(&path);
    config["mcpServers"]["github"]["env"]["API_KEY"] = json!("v-later");
    let text = serde_json::to_string_pretty(&config).unwrap();
    write(&path, &text);
    let out = adopt(home.path());
    assert_eq!(out.status.code(), Some(0), "{}", said(&out));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
}

#[test]
fn unreachable_identity_changes_nothing() {
    let home = tempfile::tempdir().unwrap();
    let set = contexere(home.path(), &["vault", "set", "other"], "v-other");
    assert_eq!(set.status.code(), Some(0), "{}", said(&set));
    // A directory where the identity file was: unreadable even for root.
    let identity = home.path().join("cx-config/vault/identity");
    std::fs::remove_file(&identity).expect("identity file");
    std::fs::create_dir(&identity).unwrap();
    seed_all(home.path());
    let before = tree(home.path());
    let out = adopt(home.path());
    assert_ne!(out.status.code(), Some(0), "{}", said(&out));
    assert!(tree(home.path()) == before, "adopt changed a file");
}

#[test]
fn plan_writes_nothing() {
    let home = tempfile::tempdir().unwrap();
    seed_all(home.path());
    let before = tree(home.path());
    let out = contexere(home.path(), &["vault", "adopt", "--plan"], "");
    assert_eq!(out.status.code(), Some(0), "{}", said(&out));
    assert!(
        !holds(&out.stdout, CANARY) && !holds(&out.stderr, CANARY),
        "plan printed a value"
    );
    assert!(said(&out).contains("github-token"), "{}", said(&out));
    assert!(tree(home.path()) == before, "--plan changed a file");
}

#[test]
fn jsonc_config_is_skipped() {
    let home = tempfile::tempdir().unwrap();
    let cursor = home.path().join(".cursor/mcp.json");
    let text = format!(
        "{{\n  // mine\n  \"mcpServers\": {{\"github\": {{\"command\": \"npx\", \"env\": {{\"GITHUB_TOKEN\": \"{CANARY}\"}}}}}},\n}}\n"
    );
    write(&cursor, &text);
    let gemini = home.path().join(".gemini/settings.json");
    write(
        &gemini,
        &json!({"mcpServers": {"github": github(json!({"GITHUB_TOKEN": CANARY}))}}).to_string(),
    );
    let out = adopt(home.path());
    assert_eq!(out.status.code(), Some(0), "{}", said(&out));
    assert!(
        std::fs::read_to_string(&cursor).unwrap() == text,
        "the commented file changed"
    );
    assert!(
        said(&out).contains("has comments, adopt by hand"),
        "{}",
        said(&out)
    );
    assert!(
        !holds(&std::fs::read(&gemini).unwrap(), CANARY),
        "the plain file was not adopted"
    );
}

#[test]
fn references_are_not_adopted() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join(".cursor/mcp.json");
    let text = json!({"mcpServers": {"github": github(json!({
        "GITHUB_TOKEN": "${GITHUB_TOKEN}",
        "API_KEY": "$T",
        "SECRET": "",
    }))}})
    .to_string();
    write(&path, &text);
    let out = adopt(home.path());
    assert_eq!(out.status.code(), Some(0), "{}", said(&out));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    assert!(
        !home.path().join("cx-config/vault").exists(),
        "a vault was made for nothing"
    );
}

#[test]
fn same_value_one_key_two_values_suffixed() {
    let home = tempfile::tempdir().unwrap();
    let other = format!("{CANARY}-other");
    let server = github(json!({"GITHUB_TOKEN": CANARY}));
    write(
        &home.path().join(".claude.json"),
        &json!({
            "mcpServers": {"github": server},
            "projects": {"/work/alpha": {"mcpServers": {"github": server}}},
        })
        .to_string(),
    );
    write(
        &home.path().join(".cursor/mcp.json"),
        &json!({"mcpServers": {
            "github": server,
            "gh-work": github(json!({"GITHUB_TOKEN": other})),
        }})
        .to_string(),
    );
    let out = adopt(home.path());
    assert_eq!(out.status.code(), Some(0), "{}", said(&out));
    assert_eq!(
        vault_names(home.path()),
        ["github-token", "github-token-gh-work"]
    );
    let cursor = read_json(&home.path().join(".cursor/mcp.json"));
    let args = strs(&cursor["mcpServers"]["gh-work"]["args"]);
    assert!(
        args.contains(&"GITHUB_TOKEN=vault:github-token-gh-work".to_string()),
        "{args:?}"
    );
    let args = strs(&cursor["mcpServers"]["github"]["args"]);
    assert!(
        args.contains(&"GITHUB_TOKEN=vault:github-token".to_string()),
        "{args:?}"
    );
}

#[test]
fn runner_vars_are_not_adopted() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join(".cursor/mcp.json");
    write(
        &path,
        &json!({"mcpServers": {"github": github(json!({
            "GITHUB_WORKSPACE": "/w",
            "GITHUB_TOKEN": CANARY,
        }))}})
        .to_string(),
    );
    assert_eq!(adopt(home.path()).status.code(), Some(0));
    let env = &read_json(&path)["mcpServers"]["github"]["env"];
    assert_eq!(env, &json!({"GITHUB_WORKSPACE": "/w"}));
}

#[test]
fn remote_and_args_are_listed_not_changed() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join(".cursor/mcp.json");
    let text = json!({"mcpServers": {
        "remote": {"url": "https://mcp.example.com/mcp", "headers": {"Authorization": "Bearer v-remote"}},
        "cli": {"command": "tool", "args": ["--api-key", "v-args"]},
    }})
    .to_string();
    write(&path, &text);
    let out = adopt(home.path());
    assert_eq!(out.status.code(), Some(0), "{}", said(&out));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    let shown = said(&out);
    assert!(
        shown.contains("remote server: Contexere cannot inject into a header yet"),
        "{shown}"
    );
    assert!(
        shown.contains("key in args: Contexere cannot inject into an argument yet"),
        "{shown}"
    );
    assert!(
        !shown.contains("v-remote") && !shown.contains("v-args"),
        "{shown}"
    );
}
