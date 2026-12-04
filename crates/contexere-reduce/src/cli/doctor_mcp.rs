//! `contexere doctor --mcp`: start each MCP server the hosts have configured and ask
//! it `initialize` and `tools/list` (#1095). Prints names and status only, never an
//! env or header value, and never a server's own error text, which can echo a key.

use serde::Serialize;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[derive(Serialize, Debug, PartialEq)]
pub struct Probe {
    pub host: String,
    pub server: String,
    /// `reachable`, `failed`, `skipped` or `not_checked`.
    pub status: &'static str,
    pub detail: String,
}

fn result(status: &'static str, detail: impl Into<String>) -> (&'static str, String) {
    (status, detail.into())
}

/// Probe every configured server, in parallel, so the whole check takes about one
/// timeout however many servers there are.
pub fn probe_all(timeout: Duration) -> Vec<Probe> {
    let mut broken = Vec::new();
    let mut found: Vec<(String, String, Value)> = Vec::new();
    for host in crate::agents::all_integrations() {
        let Some((path, key)) = host.mcp_config() else {
            continue;
        };
        match super::carry::servers(&path, key) {
            Ok(list) => found.extend(
                list.into_iter()
                    .map(|(name, spec)| (host.name().to_string(), name, spec)),
            ),
            Err(what) => broken.push(Probe {
                host: host.name().to_string(),
                server: String::new(),
                status: "failed",
                detail: format!("MCP config {what}"),
            }),
        }
    }
    let mut probes = std::thread::scope(|s| {
        let jobs: Vec<_> = found
            .iter()
            .map(|(_, _, spec)| s.spawn(move || probe_server(spec, timeout)))
            .collect();
        found
            .iter()
            .zip(jobs)
            .map(|((host, server, _), job)| {
                let (status, detail) = job
                    .join()
                    .unwrap_or_else(|_| result("failed", "probe panicked"));
                Probe {
                    host: host.clone(),
                    server: server.clone(),
                    status,
                    detail,
                }
            })
            .collect::<Vec<_>>()
    });
    probes.extend(broken);
    probes
}

pub fn render(probes: &[Probe]) -> String {
    if probes.is_empty() {
        return "  No MCP servers found besides Contexere's own.\n".to_string();
    }
    let host_w = probes.iter().map(|p| p.host.len()).max().unwrap_or(0);
    let name_w = probes.iter().map(|p| p.server.len()).max().unwrap_or(0);
    probes
        .iter()
        .map(|p| {
            format!(
                "  {:<host_w$}  {:<name_w$}  {}: {}\n",
                p.host, p.server, p.status, p.detail
            )
        })
        .collect()
}

/// Names of env vars the server needs but this process does not have: Codex's
/// `env_vars` list, and a `env` entry that is present but empty.
fn missing_env(spec: &Value) -> Vec<String> {
    let mut missing: Vec<String> = spec
        .get("env_vars")
        .and_then(|l| l.as_array())
        .into_iter()
        .flatten()
        .filter_map(|n| n.as_str())
        .filter(|n| {
            let configured = spec
                .pointer(&format!("/env/{n}"))
                .and_then(|v| v.as_str())
                .is_some_and(|v| !v.is_empty());
            !configured && std::env::var_os(n).is_none_or(|v| v.is_empty())
        })
        .map(String::from)
        .collect();
    if let Some(env) = spec.get("env").and_then(|e| e.as_object()) {
        missing.extend(
            env.iter()
                .filter(|(_, v)| v.as_str() == Some(""))
                .map(|(k, _)| k.clone()),
        );
    }
    missing
}

/// shortcut: only the direct child is killed on timeout, not a process tree
/// (an `npx` wrapper may leave its server running); upgrade with a process group.
pub fn probe_server(spec: &Value, timeout: Duration) -> (&'static str, String) {
    if super::carry::url_of(spec).is_some() {
        return result("not_checked", "http servers are not checked");
    }
    let Some(command) = super::carry::command_of(spec) else {
        return result("failed", "no command or url configured");
    };
    let missing = missing_env(spec);
    if !missing.is_empty() {
        return result(
            "skipped",
            format!("needs {} which is not set", missing.join(", ")),
        );
    }
    let mut cmd = Command::new(command);
    cmd.env_clear().envs(crate::guard::env::sanitize_env());
    if let Some(args) = spec.get("args").and_then(|a| a.as_array()) {
        cmd.args(args.iter().filter_map(|a| a.as_str()));
    }
    if let Some(env) = spec.get("env").and_then(|e| e.as_object()) {
        for (k, v) in env {
            if let Some(v) = v.as_str() {
                cmd.env(k, v);
            }
        }
    }
    let mut child = match cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => return result("failed", format!("could not start ({})", e.kind())),
    };
    let outcome = converse(&mut child, timeout);
    let _ = child.kill();
    let _ = child.wait();
    match outcome {
        Ok(n) => result(
            "reachable",
            format!("{n} tool{}", if n == 1 { "" } else { "s" }),
        ),
        Err(Fail::Timeout) => result(
            "failed",
            format!("no answer within {}s", timeout.as_secs().max(1)),
        ),
        Err(Fail::Exited) => result("failed", "exited before answering"),
        Err(Fail::Reply(what)) => result("failed", what),
    }
}

enum Fail {
    Timeout,
    Exited,
    Reply(&'static str),
}

/// The tool count, after `initialize`, `notifications/initialized` and `tools/list`.
fn converse(child: &mut std::process::Child, timeout: Duration) -> Result<usize, Fail> {
    let deadline = Instant::now() + timeout;
    let mut stdin = child.stdin.take().ok_or(Fail::Exited)?;
    let stdout = child.stdout.take().ok_or(Fail::Exited)?;
    let (tx, rx) = mpsc::channel::<Value>();
    // Detached: it ends when the child's stdout closes, which the kill causes.
    std::thread::spawn(move || {
        for line in BufReader::new(stdout.take(crate::guard::limits::MCP_PROBE_MAX_BYTES))
            .lines()
            .map_while(Result::ok)
        {
            if let Ok(v) = serde_json::from_str::<Value>(&line)
                && tx.send(v).is_err()
            {
                break;
            }
        }
    });
    let mut send = |v: Value| writeln!(stdin, "{v}").and_then(|_| stdin.flush());
    let reply = |id: u64| -> Result<Value, Fail> {
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Fail::Timeout);
            }
            match rx.recv_timeout(left) {
                Ok(v) if v.get("id") == Some(&json!(id)) => return Ok(v),
                Ok(_) => continue,
                Err(mpsc::RecvTimeoutError::Timeout) => return Err(Fail::Timeout),
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(Fail::Exited),
            }
        }
    };
    send(
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
        "protocolVersion":"2025-03-26","capabilities":{},
        "clientInfo":{"name":"contexere-doctor","version":env!("CARGO_PKG_VERSION")}}}),
    )
    .map_err(|_| Fail::Exited)?;
    if reply(1)?.get("error").is_some() {
        return Err(Fail::Reply("initialize returned an error"));
    }
    send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
        .map_err(|_| Fail::Exited)?;
    send(json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}))
        .map_err(|_| Fail::Exited)?;
    reply(2)?
        .pointer("/result/tools")
        .and_then(|t| t.as_array())
        .map(|t| t.len())
        .ok_or(Fail::Reply("tools/list returned no tool list"))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    const GOOD: &str = r#"while IFS= read -r line; do
case "$line" in
*'"initialize"'*) echo '{"jsonrpc":"2.0","id":1,"result":{"capabilities":{}}}';;
*'"tools/list"'*) echo '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"a"},{"name":"b"}]}}';;
esac
done"#;

    fn sh(script: &str) -> Value {
        json!({"command":"sh","args":["-c", script]})
    }

    const T: Duration = Duration::from_millis(1500);

    #[test]
    fn a_good_server_reports_its_tool_count() {
        assert_eq!(
            probe_server(&sh(GOOD), T),
            ("reachable", "2 tools".to_string())
        );
    }

    #[test]
    fn a_server_that_exits_is_reported_as_exited() {
        assert_eq!(
            probe_server(&sh("exit 3"), T),
            ("failed", "exited before answering".to_string())
        );
    }

    #[test]
    fn a_hanging_server_times_out_and_returns_in_time() {
        let started = Instant::now();
        let (status, detail) = probe_server(&sh("exec sleep 30"), T);
        assert_eq!(status, "failed");
        assert!(detail.starts_with("no answer within"), "{detail}");
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_server_flooding_unrelated_messages_still_times_out() {
        let started = Instant::now();
        let (status, detail) = probe_server(
            &sh(r#"while true; do echo '{"jsonrpc":"2.0","method":"noise"}'; sleep 0.05; done"#),
            T,
        );
        assert_eq!(status, "failed");
        assert!(detail.starts_with("no answer within"), "{detail}");
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_key_supplied_by_the_servers_own_env_is_not_missing() {
        let mut spec = sh(GOOD);
        spec["env_vars"] = json!(["CONTEXERE_TEST_SURELY_UNSET_VAR"]);
        spec["env"] = json!({"CONTEXERE_TEST_SURELY_UNSET_VAR": "x"});
        assert_eq!(probe_server(&spec, T).0, "reachable");
    }

    #[test]
    fn skips_a_server_whose_required_env_is_unset_and_never_prints_values() {
        let mut spec = sh(GOOD);
        spec["env_vars"] = json!(["CONTEXERE_TEST_SURELY_UNSET_VAR"]);
        let (status, detail) = probe_server(&spec, Duration::from_secs(1));
        assert_eq!(status, "skipped");
        assert!(detail.contains("CONTEXERE_TEST_SURELY_UNSET_VAR"));

        let spec = json!({"command":"sh","env":{"TOKEN_NAME":""}});
        assert_eq!(probe_server(&spec, Duration::from_secs(1)).0, "skipped");
    }

    #[test]
    fn http_and_missing_binaries_are_told_apart() {
        let http = json!({"url":"https://example.com/mcp?k=v"});
        let (status, detail) = probe_server(&http, Duration::from_secs(1));
        assert_eq!(status, "not_checked");
        assert!(!detail.contains("example"));
        let gone = json!({"command":"/nonexistent/contexere-test-binary"});
        assert_eq!(probe_server(&gone, Duration::from_secs(1)).0, "failed");
    }
}
