use super::fs;
use crate::agents::AgentIntegration;
use colored::*;
use serde_json::{Value, json};
use std::path::PathBuf;

/// Which tool results Claude Code hands to the PostToolUse hook, as a regex.
/// One constant so the installer and the tests agree (#172).
const POST_TOOL_MATCHER: &str = "Bash|Read|Grep|WebFetch";
/// Write and Edit only to refuse writes into the vault (#1300).
const PRE_TOOL_MATCHER: &str = "Bash|Write|Edit|MultiEdit";

pub struct ClaudeIntegration;

impl AgentIntegration for ClaudeIntegration {
    fn present(&self) -> bool {
        get_settings_path().parent().is_some_and(|p| p.is_dir())
    }

    fn tier(&self) -> crate::agents::Tier {
        crate::agents::Tier::Full
    }

    fn id(&self) -> &'static str {
        "claude"
    }

    fn name(&self) -> &'static str {
        "Claude Code"
    }

    fn mcp_config(&self) -> Option<(std::path::PathBuf, &'static str)> {
        Some((get_claude_json_path(), "mcpServers"))
    }

    fn install(&self, exe_path: &str) -> anyhow::Result<()> {
        install_hooks(exe_path)?;
        install_mcp_server(exe_path)?;
        crate::agent_report!(
            "  {} {} registered in .claude.json",
            "✓".green(),
            "MCP Server".bold()
        );
        Ok(())
    }

    fn uninstall(&self) -> anyhow::Result<()> {
        let settings_path = get_settings_path();
        if settings_path.exists() {
            let content = fs::read_to_string(&settings_path)?;
            if let Ok(mut val) = serde_json::from_str::<Value>(&content) {
                remove_omni_hooks(&mut val);
                super::write_config(&settings_path, serde_json::to_string_pretty(&val)?)?;
                crate::agent_report!("  {} Removed Hooks from Claude settings", "✓".yellow());
            }
        }

        let mcp_path = get_claude_json_path();
        if mcp_path.exists() {
            let content = fs::read_to_string(&mcp_path)?;
            if let Ok(mut val) = serde_json::from_str::<Value>(&content) {
                let mut changed = false;

                if let Some(obj) = val.as_object_mut() {
                    if let Some(servers) = obj.get_mut("mcpServers").and_then(|v| v.as_object_mut())
                        && super::drop_server(servers)
                    {
                        changed = true;
                    }

                    if let Some(projects) = obj.get_mut("projects").and_then(|p| p.as_object_mut())
                    {
                        for (_, p_val) in projects.iter_mut() {
                            if let Some(ps) =
                                p_val.get_mut("mcpServers").and_then(|s| s.as_object_mut())
                                && super::drop_server(ps)
                            {
                                changed = true;
                            }
                        }
                    }

                    let top_level_keys: Vec<String> = obj.keys().cloned().collect();
                    for key in top_level_keys {
                        if key != "mcpServers"
                            && key != "projects"
                            && let Some(inner_obj) =
                                obj.get_mut(&key).and_then(|v| v.as_object_mut())
                            && let Some(ps) = inner_obj
                                .get_mut("mcpServers")
                                .and_then(|s| s.as_object_mut())
                            && super::drop_server(ps)
                        {
                            changed = true;
                        }
                    }
                }

                if changed {
                    super::write_config(&mcp_path, serde_json::to_string_pretty(&val)?)?;
                    crate::agent_report!("  {} Removed MCP Server from .claude.json", "✓".yellow());
                }
            }
        }

        Ok(())
    }

    fn doctor_check(&self, fix_mode: bool, warnings: &mut Vec<String>) -> bool {
        let mut all_ok = true;

        crate::agent_report!("  {}", "Claude Code:".cyan());
        let path = get_settings_path();
        if path.exists() {
            // Counts OMNI hooks, not presence: a double install ran twice per call (#454).
            if let Ok(content) = fs::read_to_string(&path)
                && let Ok(val) = serde_json::from_str::<Value>(&content)
            {
                for (event, count) in crate::agents::duplicate_omni_hooks(&val) {
                    all_ok = false;
                    crate::agent_report!(
                        "   {:<15} {} {}",
                        "Duplicate:".bright_black(),
                        format!("{event} runs Contexere {count} times per call"),
                        "[WARNING]".yellow().bold()
                    );
                    warnings.push(format!(
                        "{event} has {count} Contexere hooks. Re-run `contexere init --claude` to collapse them."
                    ));
                }
            }
            if let Ok(content) = fs::read_to_string(&path) {
                if content.contains("--hook")
                    || content.contains("--post-hook")
                    || content.contains("--pre-hook")
                    || content.contains("--session-start")
                    || content.contains("--pre-compact")
                {
                    let fmt_hook = |name: &str, tag: &str| {
                        if content.contains(tag) {
                            crate::agent_report!(
                                "   {:<15} {}",
                                name.bright_black(),
                                "[OK] installed".green()
                            );
                            true
                        } else {
                            crate::agent_report!(
                                "   {:<15} {}",
                                name.bright_black(),
                                "[WARNING] missing".yellow()
                            );
                            false
                        }
                    };

                    if !fmt_hook("PreToolUse", "PreToolUse") {
                        all_ok = false;
                    }
                    if !fmt_hook("PostToolUse", "PostToolUse") {
                        all_ok = false;
                        warnings.push(
                            "PostToolUse hook is not installed. Run `contexere init`.".to_string(),
                        );
                    }
                    if !fmt_hook("SessionStart", "SessionStart") {
                        all_ok = false;
                    }
                    if !fmt_hook("PreCompact", "PreCompact") {
                        all_ok = false;
                    }

                    if fix_mode && !all_ok {
                        if let Ok(exe_path) = std::env::current_exe() {
                            crate::agents::report_fix(
                                "Hooks:",
                                "missing hooks installed",
                                self.install(&exe_path.to_string_lossy()),
                                warnings,
                            );
                        }
                        all_ok = true;
                        warnings.retain(|w| {
                            !w.contains("hook") && !w.contains("Claude settings not found")
                        });
                    }

                    // After any repair, so a reinstall cannot clear a probe it never re-ran.
                    if let Ok(fresh) = fs::read_to_string(&path)
                        && let Ok(val) = serde_json::from_str::<Value>(&fresh)
                        && let Some(hook) =
                            crate::agents::probe::registered_post_hook(&val, "PostToolUse")
                        && !crate::agents::probe::report(&hook, true, warnings)
                    {
                        all_ok = false;
                    }
                } else if fix_mode {
                    if let Ok(exe_path) = std::env::current_exe() {
                        crate::agents::report_fix(
                            "Hooks:",
                            "installed",
                            self.install(&exe_path.to_string_lossy()),
                            warnings,
                        );
                    }
                } else {
                    crate::agent_report!(
                        "   {:<15} {}",
                        "Hooks:".bright_black(),
                        "[WARNING] no hooks found".yellow().bold()
                    );
                    warnings.push(
                        "Contexere hooks are not configured. Run `contexere init`.".to_string(),
                    );
                    all_ok = false;
                }
            }
        } else if fix_mode {
            if let Ok(exe_path) = std::env::current_exe() {
                crate::agents::report_fix(
                    "Hooks:",
                    "installed",
                    self.install(&exe_path.to_string_lossy()),
                    warnings,
                );
            }
        } else {
            crate::agent_report!(
                "   {:<15} {}",
                "Hooks:".bright_black(),
                "[ERROR] settings.json missing".red()
            );
            warnings.push("Claude settings not found. Have you installed Claude Code?".to_string());
            all_ok = false;
        }

        let mcp_path = dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Library/Application Support/Claude/claude_desktop_config.json");
        let mcpa_path = get_claude_json_path();

        let mut mcp_found = false;
        for p in &[&mcp_path, &mcpa_path] {
            if p.exists()
                && let Ok(c) = fs::read_to_string(p)
                && (c.contains("contexere --mcp")
                    || c.contains("\"contexere\":")
                    || c.contains("omni --mcp")
                    || c.contains("\"omni\":"))
            {
                mcp_found = true;
                crate::agent_report!(
                    "   {:<15} {} {}",
                    "MCP Server:".bright_black(),
                    p.display().to_string().bright_black(),
                    "[OK]".green().bold()
                );
                super::report_server_name(server_on_old_name(&c));
                break;
            }
        }
        // Every file, not only the one the loop above stopped at (#1165).
        if super::report_old_agent_id_in(self.name(), &[&mcp_path, &mcpa_path], warnings) {
            all_ok = false;
        }
        if !mcp_found {
            // Absence is a state, not a fault (#757). The hooks do the shortening; the
            // MCP server costs prefix bytes and a cache reset on connect, so leaving it
            // out is a choice that `--fix` must not undo.
            let _ = fix_mode;
            crate::agent_report!(
                "   {:<15} {}  {}",
                "MCP Server:".bright_black(),
                "[not registered]".bright_black(),
                "optional here, `contexere init --mcp` adds it".bright_black()
            );
        }

        all_ok
    }
}

pub fn get_settings_path() -> PathBuf {
    config_paths().0
}

pub fn get_claude_json_path() -> PathBuf {
    config_paths().1
}

/// `settings.json` and `.claude.json` where Claude Code reads them. With
/// `CLAUDE_CONFIG_DIR` set both live in that directory, so writing under `~`
/// installs into files the host never opens (#1193). Empty counts as unset.
fn config_paths() -> (PathBuf, PathBuf) {
    paths_for(
        std::env::var_os("CLAUDE_CONFIG_DIR")
            .filter(|d| !d.is_empty())
            .map(PathBuf::from),
        dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")),
    )
}

fn paths_for(config_dir: Option<PathBuf>, home: PathBuf) -> (PathBuf, PathBuf) {
    match config_dir {
        Some(dir) => (dir.join("settings.json"), dir.join(".claude.json")),
        None => (
            home.join(".claude/settings.json"),
            home.join(".claude.json"),
        ),
    }
}

pub fn initialize_settings() -> anyhow::Result<(PathBuf, Value)> {
    let path = get_settings_path();

    if let Some(parent) = path.parent() {
        super::create_dir_all(parent)?;
    }

    let mut val = super::read_json_config(&path)?;

    install_omni_hooks(&mut val, ""); // Temp to ensure object exists
    Ok((path, val))
}

pub fn check_status(val: &Value, exe_path: &str) -> (bool, bool, bool) {
    let hooks = match val.get("hooks").and_then(|v| v.as_object()) {
        Some(h) => h,
        None => return (false, false, false),
    };

    let check = |event: &str| -> bool {
        if let Some(arr) = hooks.get(event).and_then(|v| v.as_array()) {
            for v in arr {
                if let Some(inner_arr) = v.get("hooks").and_then(|v2| v2.as_array()) {
                    for hook_def in inner_arr {
                        if let Some(cmd) = hook_def.get("command").and_then(|c| c.as_str())
                            // Quoted when the path needs it, escapes and all (#1002).
                            && (cmd.contains(exe_path)
                                || cmd.contains(super::hook_command(exe_path, "").trim_end()))
                            && (cmd.contains("--hook")
                                || cmd.contains("--post-hook")
                                || cmd.contains("--pre-hook")
                                || cmd.contains("--session-start")
                                || cmd.contains("--pre-compact"))
                        {
                            return true;
                        }
                    }
                }
            }
        }
        false
    };

    (
        check("PostToolUse"),
        check("SessionStart"),
        check("PreCompact"),
    )
}

/// `Some("omni")` when `.claude.json` holds our server on the old name, at the top
/// level or under any project, the places `install_mcp_server` migrates.
fn server_on_old_name(config: &str) -> Option<&'static str> {
    let val: Value = serde_json::from_str(config).ok()?;
    let projects = val.get("projects").and_then(Value::as_object);
    std::iter::once(&val)
        .chain(projects.into_iter().flat_map(|p| p.values()))
        .filter_map(|holder| crate::agents::server_in(holder.get("mcpServers")?))
        .find(|name| *name == "omni")
}

/// Drops our MCP server, under either name, from the top level, every project
/// and every other section of `.claude.json`.
pub fn remove_mcp_entries(val: &mut Value) {
    let Some(obj) = val.as_object_mut() else {
        return;
    };
    if let Some(servers) = obj.get_mut("mcpServers").and_then(|v| v.as_object_mut()) {
        super::drop_server(servers);
    }
    for (key, section) in obj.iter_mut().filter(|(k, _)| *k != "mcpServers") {
        let holders = if key == "projects" {
            section
                .as_object_mut()
                .map(|p| p.values_mut().collect())
                .unwrap_or_default()
        } else {
            vec![section]
        };
        for holder in holders {
            if let Some(servers) = holder.get_mut("mcpServers").and_then(|s| s.as_object_mut()) {
                super::drop_server(servers);
            }
        }
    }
}

pub fn remove_omni_hooks(val: &mut Value) {
    if let Some(obj) = val.as_object_mut()
        && let Some(hooks) = obj.get_mut("hooks").and_then(|h| h.as_object_mut())
    {
        for (_key, arr_val) in hooks.iter_mut() {
            if let Some(arr) = arr_val.as_array_mut() {
                arr.retain(|v| {
                    if let Some(inner) = v.get("hooks").and_then(|h| h.as_array()) {
                        !inner.iter().any(|h| {
                            h.get("command").and_then(|c| c.as_str()).is_some_and(|c| {
                                super::names_us(c)
                                    && (c.contains("--hook")
                                        || c.contains("--post-hook")
                                        || c.contains("--pre-hook")
                                        || c.contains("--session-start")
                                        || c.contains("--pre-compact"))
                            })
                        })
                    } else {
                        true
                    }
                });
            }
        }
    }
}

pub fn install_omni_hooks(val: &mut Value, exe_path: &str) {
    let obj = match val.as_object_mut() {
        Some(o) => o,
        None => {
            *val = json!({});
            val.as_object_mut().unwrap()
        }
    };

    let hooks = obj
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .unwrap();

    if exe_path.is_empty() {
        return;
    }

    let ensure_hook = |arr_val: &mut serde_json::Value, matcher: &str, hook_cmd: &str| {
        let arr = arr_val.as_array_mut().unwrap();
        for v in arr.iter_mut() {
            let installed = v
                .get("hooks")
                .and_then(|h| h.as_array())
                .is_some_and(|inner| {
                    inner.iter().any(|h| {
                        crate::agents::is_our_hook(
                            h.get("command").and_then(|c| c.as_str()),
                            hook_cmd,
                        )
                    })
                });
            if installed {
                // Update the path too, or a reinstall from another binary appends (#454).
                if let Some(inner) = v
                    .get_mut("hooks")
                    .and_then(|h| h.as_array_mut())
                    .and_then(|inner| {
                        inner.iter_mut().find(|h| {
                            crate::agents::is_our_hook(
                                h.get("command").and_then(|c| c.as_str()),
                                hook_cmd,
                            )
                        })
                    })
                    .and_then(|h| h.as_object_mut())
                {
                    let existing = inner.get("command").and_then(|c| c.as_str()).unwrap_or("");
                    let kept = crate::agents::retargeted_hook(existing, hook_cmd);
                    inner.insert("command".to_string(), json!(kept));
                }
                // Already installed, but an old matcher still has to be widened (#172).
                if let Some(obj) = v.as_object_mut() {
                    obj.insert("matcher".to_string(), json!(matcher));
                }
                return;
            }
        }

        arr.push(json!({
            "matcher": matcher,
            "hooks": [
                {
                    "type": "command",
                    "command": hook_cmd
                }
            ]
        }));
    };

    let ensure_async_hook = |arr_val: &mut serde_json::Value, hook_cmd: &str| {
        let arr = arr_val.as_array_mut().unwrap();
        for v in arr.iter_mut() {
            if let Some(inner) = v.get_mut("hooks").and_then(|h| h.as_array_mut()) {
                for h in inner.iter_mut() {
                    let existing = h.get("command").and_then(|c| c.as_str());
                    if crate::agents::is_our_hook(existing, hook_cmd) {
                        let kept = crate::agents::retargeted_hook(existing.unwrap_or(""), hook_cmd);
                        if let Some(obj) = h.as_object_mut() {
                            obj.insert("command".to_string(), json!(kept));
                        }
                        return;
                    }
                }
            }
        }
        arr.push(json!({
            "matcher": "",
            "hooks": [{
                "type": "command",
                "command": hook_cmd,
                "async": true
            }]
        }));
    };

    let pre_cmd = super::hook_command(exe_path, "--pre-hook");
    let post_cmd = super::hook_command(exe_path, "--post-hook");
    let session_cmd = super::hook_command(exe_path, "--session-start");
    let compact_cmd = super::hook_command(exe_path, "--pre-compact");
    let hook_cmd = super::hook_command(exe_path, "--hook");

    ensure_hook(
        hooks.entry("PreToolUse").or_insert_with(|| json!([])),
        PRE_TOOL_MATCHER,
        &pre_cmd,
    );
    // `Bash|Read|Grep|WebFetch` (#172). Not free: the 7.6% of `Read` calls over
    // `MIN_DISTILL_TOKENS` hold 44% of `Read` bytes, so this changes the reads
    // that matter. Taken knowingly; everything cut is archived (#273). Source code
    // passes through since #1116.
    ensure_hook(
        hooks.entry("PostToolUse").or_insert_with(|| json!([])),
        POST_TOOL_MATCHER,
        &post_cmd,
    );
    ensure_hook(
        hooks.entry("SessionStart").or_insert_with(|| json!([])),
        "",
        &session_cmd,
    );
    ensure_hook(
        hooks.entry("PreCompact").or_insert_with(|| json!([])),
        "",
        &compact_cmd,
    );

    // Async hooks; no output needed.
    ensure_async_hook(
        hooks.entry("SessionEnd").or_insert_with(|| json!([])),
        &hook_cmd,
    );
    ensure_async_hook(
        hooks
            .entry("PostToolUseFailure")
            .or_insert_with(|| json!([])),
        &hook_cmd,
    );
    ensure_hook(
        hooks.entry("SubagentStart").or_insert_with(|| json!([])),
        "",
        &session_cmd,
    );
    ensure_async_hook(
        hooks.entry("FileChanged").or_insert_with(|| json!([])),
        &hook_cmd,
    );
}

/// The half of the install that does the work. Separate from MCP registration
/// so `omni init --hook` installs only hooks, as it always promised (#757).
pub fn install_hooks(exe_path: &str) -> anyhow::Result<()> {
    let (path, mut val) = initialize_settings()?;

    install_omni_hooks(&mut val, exe_path);
    super::write_config(&path, serde_json::to_string_pretty(&val)?)?;
    crate::agent_report!(
        "  {} {} installed in Claude settings",
        "✓".green(),
        "Hooks".bold()
    );
    Ok(())
}

pub fn install_mcp_server(exe_path: &str) -> anyhow::Result<()> {
    install_mcp_server_at(get_claude_json_path(), exe_path)
}

pub(crate) fn install_mcp_server_at(path: PathBuf, exe_path: &str) -> anyhow::Result<()> {
    // `CLAUDE_CONFIG_DIR` may name a directory the host has not created yet (#1193).
    if let Some(parent) = path.parent() {
        super::create_dir_all(parent)?;
    }
    let mut val = super::read_json_config(&path)?;

    let obj = val
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("Invalid .claude.json format"))?;

    let servers = obj
        .entry("mcpServers")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("mcpServers is not an object"))?;

    super::drop_omni_server(servers);
    servers.insert(
        super::SERVER_KEY.to_string(),
        json!({
            "type": "stdio",
            "command": exe_path,
            "args": ["--mcp"],
            "env": {
                "CONTEXERE_AGENT_ID": "claude_code"
            },
        }),
    );

    if let Some(projects) = obj.get_mut("projects").and_then(|p| p.as_object_mut()) {
        for (_path, p_val) in projects.iter_mut() {
            if let Some(ps) = p_val.get_mut("mcpServers").and_then(|s| s.as_object_mut())
                && (super::drop_omni_server(ps) | ps.contains_key(super::SERVER_KEY))
            {
                ps.insert(
                    super::SERVER_KEY.to_string(),
                    json!({
                        "type": "stdio",
                        "command": exe_path,
                        "args": ["--mcp"],
                        "env": {
                            "CONTEXERE_AGENT_ID": "claude_code"
                        },
                    }),
                );
            }
        }
    }

    let top_level_keys: Vec<String> = obj.keys().cloned().collect();
    for key in top_level_keys {
        if key != "mcpServers"
            && key != "projects"
            && let Some(inner_obj) = obj.get_mut(&key).and_then(|v| v.as_object_mut())
            && let Some(ps) = inner_obj
                .get_mut("mcpServers")
                .and_then(|s| s.as_object_mut())
            && (super::drop_omni_server(ps) | ps.contains_key(super::SERVER_KEY))
        {
            ps.insert(
                super::SERVER_KEY.to_string(),
                json!({
                    "type": "stdio",
                    "command": exe_path,
                    "args": ["--mcp"],
                    "env": {
                        "CONTEXERE_AGENT_ID": "claude_code"
                    },
                }),
            );
        }
    }

    super::write_config(&path, serde_json::to_string_pretty(&val)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    /// The MCP-only install creates the config dir too (#1193 review).
    #[test]
    fn registers_the_mcp_server_in_a_config_dir_not_created_yet() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("profile").join(".claude.json");
        super::install_mcp_server_at(path.clone(), "/x/contexere").expect("install");
        let written = std::fs::read_to_string(&path).expect("written");
        assert!(written.contains("--mcp"), "{written}");
    }

    /// Both files follow `CLAUDE_CONFIG_DIR`, and nothing moves without it (#1193).
    #[test]
    fn resolves_config_files_from_claude_config_dir() {
        use std::path::PathBuf;
        let (home, cfg) = (PathBuf::from("h"), PathBuf::from("cfg"));
        assert_eq!(
            super::paths_for(Some(cfg.clone()), home.clone()),
            (cfg.join("settings.json"), cfg.join(".claude.json"))
        );
        assert_eq!(
            super::paths_for(None, home.clone()),
            (
                home.join(".claude").join("settings.json"),
                home.join(".claude.json")
            )
        );
    }

    /// #876: `init --uninstall` takes our server under both names, wherever it is.
    #[test]
    fn uninstall_removes_both_server_names_everywhere() {
        let ours = json!({"command": "/x/contexere"});
        let old = json!({"command": "/x/omni"});
        let mut val = json!({
            "mcpServers": {"contexere": ours, "omni": old, "keep": {"command": "k"}},
            "projects": {"/p": {"mcpServers": {"contexere": ours}}},
            "other": {"mcpServers": {"omni": old}}
        });
        remove_mcp_entries(&mut val);
        let text = val.to_string();
        assert!(
            !text.contains("contexere") && !text.contains("/x/omni"),
            "{text}"
        );
        assert!(text.contains("keep"), "{text}");
    }

    /// #876: `contexere init` on a machine set up by omni replaces omni's hooks
    /// in place. Left beside ours, both would distil every call.
    #[test]
    fn installing_over_an_omni_install_replaces_its_hooks() {
        let mut val = json!({});
        install_omni_hooks(&mut val, "/opt/homebrew/bin/omni");
        install_omni_hooks(&mut val, "/opt/homebrew/bin/contexere");
        let text = val.to_string();
        assert!(!text.contains("bin/omni"), "{text}");
        assert!(text.contains("bin/contexere"), "{text}");
        assert!(
            crate::agents::duplicate_omni_hooks(&val).is_empty(),
            "{text}"
        );

        remove_omni_hooks(&mut val);
        assert!(
            !val.to_string().contains("bin/contexere"),
            "uninstall leaves ours behind"
        );
    }

    /// A post-hook another program wraps is rewritten in place, wrapper kept, and no
    /// second post-hook is added (#1123).
    #[test]
    fn keeps_a_wrapped_post_hook_and_rewrites_only_its_path() {
        let wrapped = "python3 ~/filter.py --after '/opt/homebrew/bin/omni --post-hook'";
        let mut val = json!({ "hooks": { "PostToolUse": [
            { "matcher": "Bash|Read|Grep|WebFetch", "hooks": [{ "type": "command", "command": wrapped }] }
        ]}});
        install_omni_hooks(&mut val, "/opt/homebrew/bin/contexere");

        let post: Vec<&str> = val["hooks"]["PostToolUse"]
            .as_array()
            .expect("PostToolUse array")
            .iter()
            .flat_map(|m| m["hooks"].as_array().into_iter().flatten())
            .filter_map(|h| h["command"].as_str())
            .collect();
        assert_eq!(
            post,
            ["python3 ~/filter.py --after '/opt/homebrew/bin/contexere --post-hook'"],
            "{post:?}"
        );
    }

    /// Our own hook on a spaced, quoted path is replaced whole, never split (#1149 review).
    #[test]
    fn replaces_our_hook_on_a_quoted_spaced_path() {
        assert_eq!(
            crate::agents::retargeted_hook(
                "\"/dir sp/contexere\" --post-hook",
                "/new/contexere --post-hook"
            ),
            "/new/contexere --post-hook"
        );
    }

    /// A wrapper whose own path names us keeps its wrapper (#1149 review).
    #[test]
    fn keeps_a_wrapper_whose_directory_names_us() {
        assert_eq!(
            crate::agents::retargeted_hook(
                "/opt/contexere/filter --after '/x/omni --post-hook'",
                "/new/contexere --post-hook"
            ),
            "/opt/contexere/filter --after '/new/contexere --post-hook'"
        );
    }

    #[test]
    fn reinstalling_from_another_path_moves_the_hook_rather_than_adding_one() {
        let mut val = json!({});
        install_omni_hooks(&mut val, "/repo/target/debug/omni");
        install_omni_hooks(&mut val, "/opt/homebrew/bin/omni");

        let hooks = val["hooks"].as_object().expect("hooks written");
        assert!(!hooks.is_empty(), "no hooks were written at all");
        for (event, arr) in hooks {
            let ours: Vec<&str> = arr
                .as_array()
                .expect("event is an array")
                .iter()
                .flat_map(|m| m["hooks"].as_array().cloned().unwrap_or_default())
                .filter_map(|h| h["command"].as_str().map(str::to_string))
                .filter(|c| c.contains("omni"))
                .map(|c| Box::leak(c.into_boxed_str()) as &str)
                .collect();
            assert_eq!(
                ours.len(),
                1,
                "{event} carries {} Contexere hooks, so Contexere would run {} times: {ours:?}",
                ours.len(),
                ours.len()
            );
            assert!(
                ours[0].starts_with("/opt/homebrew/bin/omni"),
                "{event} still points at the old path: {ours:?}"
            );
        }
    }

    #[test]
    fn tells_the_hook_flags_apart_even_when_one_ends_with_another() {
        assert!(crate::agents::is_our_hook(
            Some("/a/omni --pre-hook"),
            "/b/omni --pre-hook"
        ));
        assert!(!crate::agents::is_our_hook(
            Some("/a/omni --pre-hook"),
            "/b/omni --hook"
        ));
        assert!(!crate::agents::is_our_hook(
            Some("/a/omni --post-hook"),
            "/b/omni --hook"
        ));
        assert!(!crate::agents::is_our_hook(
            Some("/usr/bin/other --pre-hook"),
            "/b/omni --pre-hook"
        ));
        assert!(!crate::agents::is_our_hook(None, "/b/omni --pre-hook"));
    }

    use super::*;

    #[test]
    fn server_on_old_name_finds_a_project_entry() {
        let config = r#"{"projects":{"/repo":{"mcpServers":{"omni":{"command":"/x/omni"}}}}}"#;
        assert_eq!(server_on_old_name(config), Some("omni"));
    }

    #[test]
    fn server_on_old_name_is_quiet_when_every_entry_moved() {
        let config = r#"{"mcpServers":{"contexere":{"command":"/x/c"}},
            "projects":{"/repo":{"mcpServers":{"contexere":{"command":"/x/c"}}}}}"#;
        assert_eq!(server_on_old_name(config), None);
    }

    #[test]
    fn test_init_hook_creates_valid_settings_json() {
        let mut val = json!({});
        install_omni_hooks(&mut val, "/usr/bin/omni");

        let hooks = val.get("hooks").unwrap().as_object().unwrap();
        assert!(hooks.contains_key("PostToolUse"));
        assert!(hooks.contains_key("SessionStart"));
        assert!(hooks.contains_key("PreCompact"));
    }

    #[test]
    fn test_init_hook_idempotent_run_2x_not_duplicate() {
        let mut val = json!({});
        install_omni_hooks(&mut val, "/usr/bin/omni");

        let get_count = |v: &Value| -> usize {
            v.get("hooks")
                .unwrap()
                .get("PostToolUse")
                .unwrap()
                .as_array()
                .unwrap()
                .len()
        };

        assert_eq!(get_count(&val), 1);

        install_omni_hooks(&mut val, "/usr/bin/omni");
        assert_eq!(get_count(&val), 1, "Should be idempotent");
    }

    #[test]
    fn registers_post_tool_for_the_tools_it_can_distil() {
        let mut val = json!({});
        install_omni_hooks(&mut val, "/usr/bin/omni");

        let matcher = val["hooks"]["PostToolUse"][0]["matcher"]
            .as_str()
            .expect("a string matcher");

        for tool in ["Bash", "Read", "Grep", "WebFetch"] {
            assert!(
                matcher.contains(tool),
                "{tool} results never reach the hook: matcher is {matcher:?}"
            );
        }
    }

    #[test]
    fn registers_pre_tool_for_writes_into_the_vault() {
        let mut val = json!({});
        install_omni_hooks(&mut val, "/usr/bin/omni");
        let matcher = val["hooks"]["PreToolUse"][0]["matcher"]
            .as_str()
            .expect("a string matcher");
        for tool in ["Bash", "Write", "Edit", "MultiEdit"] {
            assert!(
                matcher.split('|').any(|t| t == tool),
                "{tool} missing: {matcher:?}"
            );
        }
    }

    #[test]
    fn brings_an_existing_narrow_matcher_up_to_date() {
        let mut val = json!({
            "hooks": {
                "PostToolUse": [{
                    "matcher": "Bash",
                    "hooks": [{"type": "command", "command": "/usr/bin/omni --post-hook"}]
                }]
            }
        });

        install_omni_hooks(&mut val, "/usr/bin/omni");

        assert_eq!(
            val["hooks"]["PostToolUse"][0]["matcher"].as_str(),
            Some(POST_TOOL_MATCHER),
            "an existing install must be migrated, not left behind"
        );
        assert_eq!(
            val["hooks"]["PostToolUse"].as_array().unwrap().len(),
            1,
            "migrating must not duplicate the registration"
        );
    }

    #[test]
    fn test_init_status_reports_expected_status() {
        let mut val = json!({});
        let exe = "/usr/bin/omni";
        install_omni_hooks(&mut val, exe);

        let (post, sess, pre) = check_status(&val, exe);
        assert!(post && sess && pre);

        let (post_f, sess_f, pre_f) = check_status(&val, "/different/omni");
        assert!(!post_f && !sess_f && !pre_f);
    }

    /// A quoted path with escapes still reads as installed (review of #1029).
    #[test]
    fn a_quoted_install_reads_as_installed() {
        let mut val = json!({});
        let exe = "/home/a b/$x \"q\"/contexere";
        install_omni_hooks(&mut val, exe);
        assert_eq!(check_status(&val, exe), (true, true, true));
    }

    #[test]
    fn test_init_hook_writes_matcher_for_all_events() {
        let mut val = json!({});
        install_omni_hooks(&mut val, "/usr/bin/omni");

        let hooks = val.get("hooks").unwrap().as_object().unwrap();
        for (event, entries) in hooks {
            for entry in entries.as_array().unwrap() {
                let matcher = entry.get("matcher");
                assert!(
                    matches!(matcher, Some(v) if v.is_string()),
                    "{event} entry missing string matcher: {entry}"
                );
            }
        }
    }

    #[test]
    fn test_init_uninstall_removes_all_entries() {
        let mut val = json!({});
        let exe = "/usr/bin/omni";
        install_omni_hooks(&mut val, exe);

        assert!(check_status(&val, exe).0); // terpasang

        remove_omni_hooks(&mut val);

        assert!(!check_status(&val, exe).0); // hilang

        let arr = val
            .get("hooks")
            .unwrap()
            .get("PostToolUse")
            .unwrap()
            .as_array()
            .unwrap();
        assert_eq!(
            arr.len(),
            0,
            "Array must be empty after retain cleans it out"
        );
    }
}
