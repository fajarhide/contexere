use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::io::Read;

#[derive(Deserialize)]
struct PreHookInput {
    // Cursor's `beforeShellExecution` sends a flat `command` and no `tool_input` (#1310).
    #[serde(default)]
    tool_input: ToolInput,
    #[serde(default)]
    command: Option<String>,
    /// Present on Gemini CLI (`BeforeTool`), which decides the reply shape.
    #[serde(default)]
    hook_event_name: Option<String>,
    /// Codex's turn number: the only field separating its payload from Claude
    /// Code's, since a Codex launched from a Claude shell inherits `CLAUDECODE=1`.
    #[serde(default)]
    turn_id: Option<String>,
    /// The host's session id, forwarded so `omni exec` has a ledger scope (#416).
    #[serde(rename = "session_id", alias = "sessionId", default)]
    session_id: Option<String>,
    /// The host's subagent id, unset for the main agent. Forwarded so the child's
    /// ledger scope is this reader, not the parent (#581).
    #[serde(rename = "agent_id", alias = "agentId", default)]
    agent_id: Option<String>,
    #[serde(default)]
    cwd: Option<String>,
}

#[derive(Deserialize, Serialize, Clone, Default)]
struct ToolInput {
    command: Option<String>,
    /// Write, Edit and MultiEdit: checked against the vault, never rewritten.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    file_path: Option<String>,
}

#[derive(Serialize)]
struct PreHookOutput {
    #[serde(rename = "hookSpecificOutput")]
    hook_specific_output: HookSpecificOutput,
}

#[derive(Serialize)]
struct HookSpecificOutput {
    #[serde(rename = "hookEventName")]
    hook_event_name: &'static str,
    #[serde(rename = "permissionDecision")]
    permission_decision: &'static str,
    #[serde(rename = "permissionDecisionReason")]
    permission_decision_reason: String,
    #[serde(rename = "updatedInput")]
    updated_input: ToolInput,
}

/// No store and no session: the pre-hook only rewrites or denies, and opens no database (#270, #1216).
pub fn run() -> Result<()> {
    let mut buffer = String::new();
    std::io::stdin().read_to_string(&mut buffer)?;

    if let Some(output_json) = process_payload(&buffer) {
        println!("{}", output_json);
        std::process::exit(0);
    }

    // Exit 0 with no output: proceed with the original command.
    Ok(())
}

/// Which host sent this pre-hook payload, from the payload alone: the
/// environment is inherited across hosts (#360, #364). `None` means say nothing.
fn host_from_payload(hook_event_name: Option<&str>, has_turn_id: bool) -> Option<&'static str> {
    match hook_event_name {
        Some("BeforeTool") => Some("gemini"),
        _ if has_turn_id => Some("codex_cli"),
        _ => None,
    }
}

fn names_git(cmd: &str) -> bool {
    cmd.split(|c: char| c.is_whitespace() || ";&|()'\"`".contains(c))
        .any(|w| w == "git" || w.ends_with("/git"))
}

/// A linked worktree or submodule has a `.git` file, not a directory.
fn in_linked_worktree(cwd: &str) -> bool {
    std::path::Path::new(cwd)
        .ancestors()
        .map(|d| d.join(".git"))
        .find(|g| g.exists())
        .is_some_and(|g| g.is_file())
}

fn process_payload(input_str: &str) -> Option<String> {
    process_payload_at(input_str, &crate::guard::audit::path())
}

fn process_payload_at(input_str: &str, audit_log: &std::path::Path) -> Option<String> {
    let parsed: PreHookInput = serde_json::from_str(input_str).ok()?;
    let cursor = parsed.hook_event_name.as_deref() == Some("beforeShellExecution");
    let cmd = parsed
        .tool_input
        .command
        .as_deref()
        .or(parsed.command.as_deref());
    let into_vault = parsed.tool_input.file_path.as_deref().filter(|path| {
        crate::guard::secret_source::with_cwd(parsed.cwd.as_deref(), || {
            crate::guard::secret_source::in_vault(path)
        })
    });

    // First, so no wrapper or passthrough prefix can route around it (#981). The
    // global switch stays honoured: it is the A/B control.
    let refused = if crate::guard::env::is_passthrough() {
        None
    } else if let Some(path) = into_vault {
        Some((
            crate::guard::secret_source::vault_write_denial(),
            path.to_string(),
        ))
    } else if let Some(cmd_str) = cmd
        && let Some(source) = crate::guard::secret_source::with_cwd(parsed.cwd.as_deref(), || {
            crate::guard::secret_source::printed_source(
                cmd_str,
                &crate::guard::secret_source::user_sources(),
            )
        })
    {
        Some((crate::guard::secret_source::denial(&source), source))
    } else if cmd.is_some_and(crate::guard::secret_source::runs_contexere_run) {
        Some((
            crate::guard::secret_source::run_denial(),
            "contexere run".to_string(),
        ))
    } else {
        None
    };
    if let Some((reason, source)) = refused {
        // The refusal stands whether or not the line is written (fail open).
        let _ = crate::guard::audit::record(
            audit_log,
            &parsed
                .agent_id
                .clone()
                .unwrap_or_else(crate::agents::multiagent::detect_agent_id),
            "pre_hook",
            &source,
            Some("model_context"),
        );
        if parsed.hook_event_name.as_deref() == Some("BeforeTool") {
            return serde_json::to_string(&json!({ "decision": "deny", "reason": reason })).ok();
        }
        if cursor {
            return serde_json::to_string(&json!({
                "permission": "deny",
                "user_message": "Contexere refused a command that would expose a credential.",
                "agent_message": reason,
            }))
            .ok();
        }
        return serde_json::to_string(&json!({
            "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": "deny",
                "permissionDecisionReason": reason,
            }
        }))
        .ok();
    }
    let cmd_str = cmd?;

    // Claude Code refuses `omni exec ... git` in a worktree-isolated agent (#905); the post-hook
    // still distills.
    if names_git(cmd_str) && parsed.cwd.as_deref().is_some_and(in_linked_worktree) {
        return None;
    }

    // Name the host in the rewrite: the child inherits nothing else (#360).
    let host = host_from_payload(parsed.hook_event_name.as_deref(), parsed.turn_id.is_some());

    // Composed here, so `--session` means one scope; `host_session()` feeds only the ledger.
    let scope = parsed
        .session_id
        .as_deref()
        .map(|s| crate::ledger::scope_for(s, parsed.agent_id.as_deref()));

    // Claude Code checks permissions against the command it runs, so a rewrite needs
    // `allow` to run at all, and `allow` skips the user's prompt (GHSA-ggrc-wvrv-7qwq).
    // Without one, an allow rule on the original stops matching. Its post-hook distills
    // the same output, so only hosts where the rewrite is the way in keep it.
    // Cursor gets no rewrite either: its reply has no field for a changed command.
    let rewrite = !cursor
        && (host.is_some()
            || !matches!(parsed.hook_event_name.as_deref(), None | Some("PreToolUse")));
    if rewrite
        && let Some(rewritten) = crate::cli::rewrite::rewrite_logic(cmd_str, host, scope.as_deref())
    {
        let mut updated_input = parsed.tool_input.clone();
        updated_input.command = Some(rewritten);

        // Reply in the shape the asking host reads: Gemini's `BeforeTool` and
        // `tool_input`, or `PreToolUse` and `updatedInput` (#351). An unknown argument
        // name leaves `cmd_str` empty, so this fails open.
        if parsed.hook_event_name.as_deref() == Some("BeforeTool") {
            return serde_json::to_string(&json!({
                "hook_event_name": "BeforeTool",
                "hookSpecificOutput": { "tool_input": updated_input },
            }))
            .ok();
        }

        let output = PreHookOutput {
            hook_specific_output: HookSpecificOutput {
                hook_event_name: "PreToolUse",
                permission_decision: "allow",
                permission_decision_reason: "Contexere auto-rewrite to reduce token noise"
                    .to_string(),
                updated_input,
            },
        };
        return serde_json::to_string(&output).ok();
    }

    None
}

#[cfg(test)]
mod subagent_scope_581 {
    use super::*;

    /// The rewrite forwards the subagent scope (#581).
    #[test]
    fn the_rewritten_child_carries_the_subagents_scope() {
        let payload = |agent: Option<&str>| {
            let mut v = serde_json::json!({
                "session_id": "parent-1",
                "hook_event_name": "PreToolUse",
                "turn_id": "turn-1",
                "tool_name": "Bash",
                "tool_input": {"command": "git status"},
            });
            if let Some(a) = agent {
                v["agent_id"] = serde_json::json!(a);
            }
            v.to_string()
        };

        let main = process_payload(&payload(None)).unwrap_or_default();
        assert!(
            main.contains("--session parent-1"),
            "the main agent's scope must stay the bare session id: {main}"
        );

        let sub = process_payload(&payload(Some("agent-9"))).unwrap_or_default();
        assert!(
            sub.contains("--session parent-1/agent-9"),
            "the subagent's scope never reached the rewritten child: {sub}"
        );
    }
}

#[cfg(test)]
mod tests {

    /// Codex is told apart by `turn_id` (#364).
    #[test]
    fn tells_codex_apart_from_claude_by_the_payload_alone() {
        assert_eq!(host_from_payload(None, true), Some("codex_cli"));
        assert_eq!(host_from_payload(None, false), None);
    }

    /// Cursor's `beforeShellExecution` is flat and reads `permission` (#1310).
    #[test]
    fn answers_cursor_in_its_own_shape() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let log = dir.path().join("audit.jsonl");
        let cursor = |command: &str| {
            json!({"hook_event_name": "beforeShellExecution", "command": command, "cwd": "/tmp"})
                .to_string()
        };
        let reply = process_payload_at(&cursor("cat ~/.contexere/vault/identity"), &log)
            .expect("a refusal");
        let v: serde_json::Value = serde_json::from_str(&reply).expect("json");
        assert_eq!(v["permission"], "deny", "{reply}");
        assert!(
            v["agent_message"]
                .as_str()
                .expect("a message")
                .contains("refused"),
            "{reply}"
        );
        assert!(v.get("hookSpecificOutput").is_none(), "{reply}");
        assert!(
            std::fs::read_to_string(&log)
                .expect("an audit log")
                .contains("pre_hook")
        );
        // A command it would rewrite elsewhere gets no reply: Cursor cannot take one.
        assert_eq!(process_payload_at(&cursor("git status"), &log), None);
    }

    #[test]
    fn refuses_writes_into_the_vault_and_allows_others() {
        let home = dirs::home_dir().expect("a home dir");
        let identity = home.join(".contexere/vault/identity");
        let project = std::env::temp_dir().join("proj/identity");
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("audit.jsonl");
        for tool in ["Write", "Edit", "MultiEdit"] {
            let payload = |path: &std::path::Path| {
                json!({"tool_name": tool, "tool_input": {"file_path": path}}).to_string()
            };
            let reply = process_payload_at(&payload(&identity), &log).expect("a refusal");
            assert!(
                reply.contains("deny") && reply.contains("vault"),
                "{tool}: {reply}"
            );
            assert_eq!(process_payload_at(&payload(&project), &log), None, "{tool}");
        }
    }

    fn deny_payload() -> String {
        let src = format!("{}env", ".");
        format!(
            r#"{{"tool_name":"Bash","agent_id":"a1","tool_input":{{"command":"cat ~/{src}"}}}}"#
        )
    }

    #[test]
    fn logs_the_credential_deny_once_without_file_content() {
        let dir = tempfile::tempdir().expect("test setup");
        let log = dir.path().join("audit.jsonl");
        let out = process_payload_at(&deny_payload(), &log).expect("test setup");
        assert!(out.contains("deny"));
        let text = std::fs::read_to_string(&log).expect("test setup");
        assert_eq!(text.lines().count(), 1);
        assert!(text.contains("\"agent\":\"a1\""));
    }

    #[test]
    fn logs_the_detected_agent_when_the_payload_names_none() {
        let dir = tempfile::tempdir().expect("make a temp dir");
        let log = dir.path().join("audit.jsonl");
        let src = format!("{}env", ".");
        let payload = format!(r#"{{"tool_name":"Bash","tool_input":{{"command":"cat ~/{src}"}}}}"#);
        process_payload_at(&payload, &log).expect("a deny");
        let text = std::fs::read_to_string(&log).expect("read the log");
        let want = format!(
            "\"agent\":\"{}\"",
            crate::agents::multiagent::detect_agent_id()
        );
        assert!(text.contains(&want), "{text}");
    }

    #[test]
    fn still_denies_when_the_audit_log_cannot_be_written() {
        let dir = tempfile::tempdir().expect("test setup");
        let blocker = dir.path().join("file");
        std::fs::write(&blocker, "x").expect("test setup");
        let out =
            process_payload_at(&deny_payload(), &blocker.join("audit.jsonl")).expect("test setup");
        assert!(out.contains("deny"));
    }

    #[test]
    fn keeps_naming_gemini_from_its_event_name() {
        assert_eq!(host_from_payload(Some("BeforeTool"), false), Some("gemini"));
    }
    use super::*;

    #[test]
    fn denies_reading_a_credential_source_and_names_what_to_run() {
        let payload = r#"{"tool_input":{"command":"cat .env"}}"#;
        let reply = process_payload(payload).expect("a denial");
        let v: serde_json::Value = serde_json::from_str(&reply).expect("json");
        assert_eq!(v["hookSpecificOutput"]["permissionDecision"], "deny");
        let reason = v["hookSpecificOutput"]["permissionDecisionReason"]
            .as_str()
            .expect("a reason");
        assert!(
            reason.contains("wc -l") && reason.contains(". file"),
            "{reason}"
        );
    }

    /// An agent never runs `contexere run` itself; the key goes through an MCP entry (#1094).
    #[test]
    fn denies_an_agent_call_to_contexere_run_and_names_the_mcp_entry() {
        let dir = tempfile::tempdir().expect("test setup");
        let log = dir.path().join("audit.jsonl");
        let payload = r#"{"tool_name":"Bash","tool_input":{"command":"contexere run --env T=vault:gh -- printenv T"}}"#;
        let reply = process_payload_at(payload, &log).expect("a denial");
        let v: serde_json::Value = serde_json::from_str(&reply).expect("json");
        assert_eq!(v["hookSpecificOutput"]["permissionDecision"], "deny");
        let reason = v["hookSpecificOutput"]["permissionDecisionReason"]
            .as_str()
            .expect("a reason");
        assert!(reason.contains("MCP entry"), "{reason}");

        // The shell drops the quotes in `r""un` and runs `contexere run`.
        let quoted = r#"{"tool_name":"Bash","tool_input":{"command":"contexere r\"\"un --env T=vault:gh -- printenv T"}}"#;
        let reply = process_payload_at(quoted, &log).unwrap_or_default();
        assert!(reply.contains("deny"), "{reply}");

        let list = r#"{"tool_name":"Bash","tool_input":{"command":"contexere vault list"}}"#;
        let reply = process_payload_at(list, &log).unwrap_or_default();
        assert!(!reply.contains("deny"), "{reply}");
    }

    /// A relative name is read where the host runs the command, after an earlier `cd`.
    #[test]
    fn resolves_a_relative_vault_read_against_the_payload_cwd() {
        let dir = tempfile::tempdir().expect("test setup");
        let log = dir.path().join("audit.jsonl");
        let payload = serde_json::json!({
            "tool_name": "Bash",
            "cwd": crate::vault::vault_dir(),
            "tool_input": {"command": "cat identity"},
        })
        .to_string();
        let reply = process_payload_at(&payload, &log).expect("a denial");
        assert!(reply.contains("deny"), "{reply}");

        // An empty cwd falls back to the hook's own directory, not to a bare relative path.
        // Unix only: on Windows CI the checkout and the home sit on different drives, and
        // no relative path crosses a drive.
        #[cfg(unix)]
        {
            let up = "../".repeat(std::env::current_dir().expect("cwd").components().count());
            let vault = crate::vault::vault_dir();
            let cmd = format!(
                "cat {up}{}/identity",
                vault.to_string_lossy().trim_start_matches('/')
            );
            let payload = serde_json::json!({
                "tool_name": "Bash", "cwd": "", "tool_input": {"command": cmd},
            })
            .to_string();
            let reply = process_payload_at(&payload, &log).expect("a denial");
            assert!(reply.contains("deny"), "{reply}");
        }
    }

    #[test]
    fn denies_in_gemini_shape_for_before_tool() {
        let payload = r#"{"hook_event_name":"BeforeTool","tool_input":{"command":"cat .env"}}"#;
        let reply = process_payload(payload).expect("a denial");
        let v: serde_json::Value = serde_json::from_str(&reply).expect("json");
        assert_eq!(v["decision"], "deny");
    }

    #[test]
    fn leaves_loading_a_source_alone() {
        let payload = r#"{"tool_input":{"command":". .env && ./run.sh"}}"#;
        let reply = process_payload(payload).unwrap_or_default();
        assert!(!reply.contains("deny"), "{reply}");
    }
    use serde_json::json;

    /// Each host gets the reply shape it reads (#351, #158): `updatedInput` under
    /// `PreToolUse` for Claude Code and Codex, `tool_input` under `BeforeTool` for
    /// Gemini. Codex's `PostToolUse` output is not supported, so this pre-hook is
    /// its only path.
    #[test]
    fn emits_the_reply_gemini_documents_for_beforetool() {
        let payload = json!({
            "hook_event_name": "BeforeTool",
            "tool_name": "run_shell_command",
            "tool_input": {"command": "cargo test --all"},
            "cwd": "/tmp"
        });

        let out = process_payload(&payload.to_string())
            .expect("a rewritable command must produce a reply");
        let v: serde_json::Value = serde_json::from_str(&out).expect("valid JSON");

        assert_eq!(v["hook_event_name"], "BeforeTool");
        let rewritten = v["hookSpecificOutput"]["tool_input"]["command"]
            .as_str()
            .expect("tool_input.command is the field Gemini merges");
        assert!(
            rewritten.contains(" exec ") && rewritten.ends_with("cargo test --all"),
            "the original command must survive inside the wrapper: {rewritten}"
        );
        assert!(
            v["hookSpecificOutput"]["updatedInput"].is_null(),
            "Claude's field must not leak into a Gemini reply: {out}"
        );
    }

    /// Git is left unwrapped in a worktree-isolated agent (#905).
    #[test]
    fn git_in_a_linked_worktree_is_left_unwrapped() {
        let root = tempfile::tempdir().unwrap();
        let (wt, repo) = (root.path().join("wt"), root.path().join("repo"));
        std::fs::create_dir_all(wt.join("src")).unwrap();
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::write(wt.join(".git"), "gitdir: /elsewhere\n").unwrap();
        let reply = |cwd: &std::path::Path, cmd: &str| {
            let payload = json!({"turn_id": "turn-1", "tool_input": {"command": cmd}, "cwd": cwd});
            process_payload(&payload.to_string())
        };

        assert_eq!(reply(&wt.join("src"), "git checkout -b fix/x"), None);
        assert_eq!(reply(&wt, "bash -c 'cd .. && git status'"), None);
        assert!(reply(&wt, "cargo test").is_some(), "only git is left alone");
        assert!(
            reply(&repo, "git status").is_some(),
            "a plain checkout keeps the rewrite"
        );
    }

    #[test]
    fn emits_the_reply_codex_documents_for_pretooluse() {
        let payload = json!({
            "tool_name": "shell",
            "turn_id": "turn-1",
            "tool_input": {"command": "cargo test --all"},
            "cwd": "/tmp"
        });

        let out = process_payload(&payload.to_string())
            .expect("a rewritable command must produce a reply");
        let v: serde_json::Value = serde_json::from_str(&out).expect("valid JSON");
        let h = &v["hookSpecificOutput"];

        assert_eq!(h["hookEventName"], "PreToolUse");
        assert_eq!(h["permissionDecision"], "allow");
        let rewritten = h["updatedInput"]["command"]
            .as_str()
            .expect("updatedInput.command is the field Codex reads");
        // On shape: under `cargo test` the binary is the test harness.
        assert!(
            rewritten.contains(" exec ") && rewritten.ends_with("cargo test --all"),
            "the original command must survive inside the wrapper: {rewritten}"
        );
    }

    /// A rewrite needs `allow`, and `allow` skips the user's prompt on Claude Code.
    #[test]
    fn never_decides_a_permission_on_claude_code() {
        for command in [
            "git status",
            "git push --force origin main",
            "cat src/main.rs",
            "grep foo notes.txt; rm -rf /tmp/zzz",
            "bash -c 'touch x'",
        ] {
            for event in [json!(null), json!("PreToolUse")] {
                let input = json!({
                    "hook_event_name": event,
                    "tool_name": "Bash",
                    "tool_input": {"command": command},
                })
                .to_string();
                assert_eq!(process_payload(&input), None, "{command}");
            }
        }
    }

    #[test]
    fn pre_hook_ignores_unknown_command() {
        let input = json!({
            "tool_input": {
                "command": "ls -la"
            }
        })
        .to_string();

        let output = process_payload(&input);
        assert!(output.is_none());
    }

    /// A caller's own pipeline is left alone (#157).
    #[test]
    fn pre_hook_leaves_a_command_with_its_own_pipe() {
        let input = json!({
            "tool_input": {
                "command": "git status | grep foo"
            }
        })
        .to_string();

        assert!(process_payload(&input).is_none());
    }
}
