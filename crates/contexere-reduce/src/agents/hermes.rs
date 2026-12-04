use crate::agents::AgentIntegration;
use colored::*;
use super::fs;
use std::path::{Path, PathBuf};

pub struct HermesIntegration;

fn plugin_dir() -> PathBuf {
    hermes_home_dir().join("plugins").join("contexere")
}

/// The plugin's name before 0.8.6 (#1065).
const LEGACY_ID: &str = "omni-signal-engine";

fn legacy_plugin_dir() -> PathBuf {
    hermes_home_dir().join("plugins").join(LEGACY_ID)
}

/// Whether a YAML list item names `name`: `- name`, quoted, or with a trailing comment.
fn item_names(line: &str, name: &str) -> bool {
    line.trim()
        .strip_prefix('-')
        .map(|rest| rest.split(" #").next().unwrap_or(rest).trim())
        .is_some_and(|item| item.trim_matches(['"', '\'']) == name)
}

/// Whether an `enabled: [a, b]` flow list on this line names `name`. A comment,
/// whole-line or trailing, is not part of the list.
fn flow_names(line: &str, name: &str) -> bool {
    let code = line.split(" #").next().unwrap_or(line).trim_start();
    if !code.starts_with("enabled:") {
        return false;
    }
    code.split_once('[')
        .and_then(|(_, rest)| rest.split_once(']'))
        .is_some_and(|(items, _)| {
            items
                .split(',')
                .any(|i| i.trim().trim_matches(['"', '\'']) == name)
        })
}

/// `hermes plugins enable` lists the plugin by name, so an install enabled under
/// the old name has to be enabled under the new one too. The name is renamed in
/// place, quotes and comments kept, or the item dropped when the new name is
/// already listed. `None` when the config does not list the old name.
fn rename_enabled_plugin(config: &str) -> Option<String> {
    let names = |l: &str, n: &str| item_names(l, n) || flow_names(l, n);
    if !config.lines().any(|l| names(l, LEGACY_ID)) {
        return None;
    }
    let has_new = config.lines().any(|l| names(l, "contexere"));
    let mut out: Vec<String> = Vec::new();
    for line in config.lines() {
        if item_names(line, LEGACY_ID) && has_new {
            continue;
        }
        if names(line, LEGACY_ID) {
            out.push(line.replacen(LEGACY_ID, "contexere", 1));
        } else {
            out.push(line.to_string());
        }
    }
    let mut out = out.join("\n");
    if config.ends_with('\n') {
        out.push('\n');
    }
    Some(out)
}

fn omni_home_dir() -> PathBuf {
    // Hermes' own tree stays where hermes puts it; OMNI's does not.
    crate::paths::config_home()
}

fn omni_config_path() -> PathBuf {
    crate::paths::config_file()
}

/// Startup validation for the Hermes integration. `None` when everything
/// passes, otherwise diagnostics injected at session start so the agent can
/// fix them.
pub fn validate_startup() -> Option<String> {
    let mut warnings: Vec<&str> = Vec::new();

    let config_path = hermes_home_dir().join("config.yaml");
    if let Ok(config_str) = fs::read_to_string(&config_path) {
        if !config_str.contains("mcp_servers:") || !config_str.contains("omni:") {
            warnings.push(
                "Contexere MCP server is NOT registered in ~/.hermes/config.yaml. \
                 omni_retrieve and omni_explain_savings \
                 will be unavailable. Run `contexere init --hermes` to fix.",
            );
        }
        if !config_str.contains("compression:") || !config_str.contains("enabled: true") {
            warnings.push(
                "Hermes compression is NOT enabled. Context Pressure warnings \
                 from Contexere will be surfaced but Hermes will not act on them. \
                 Run `contexere init --hermes` to fix.",
            );
        }
    } else {
        warnings.push("Could not find ~/.hermes/config.yaml. Is Hermes installed?");
    }

    let plugin_init = plugin_dir().join("__init__.py");
    if !plugin_init.exists() {
        warnings.push(
            "Contexere Hermes plugin (`__init__.py`) is missing. \
             Pre/Post hooks will not execute. Run `contexere init --hermes` to install.",
        );
    }

    #[allow(clippy::collapsible_if)]
    if let Ok(exe) = std::env::current_exe() {
        if !exe.exists() {
            warnings
                .push("Contexere binary path does not exist on disk. Hooks will fail at runtime.");
        }
    }

    let omni_cfg = omni_config_path();
    if omni_cfg.exists() {
        #[allow(clippy::collapsible_if)]
        if let Ok(content) = fs::read_to_string(&omni_cfg) {
            if !content.contains("[agents.hermes]") {
                warnings.push(
                    "~/.contexere/config.toml exists but has no [agents.hermes] section. \
                     Hermes-optimized defaults (Efficient mode, pinned files) are inactive. \
                     Run `contexere init --hermes` to add them.",
                );
            }
        }
    } else {
        warnings.push(
            "~/.contexere/config.toml does not exist. Contexere is using built-in defaults \
             instead of Hermes-optimized settings. Run `contexere init --hermes`.",
        );
    }

    if warnings.is_empty() {
        None
    } else {
        Some(format!(
            "\n  [CONTEXERE × Hermes Startup Validation, {} issue(s)]\n{}\n\
             → Fix all: `contexere init --hermes && hermes gateway restart`\n",
            warnings.len(),
            warnings
                .iter()
                .enumerate()
                .map(|(i, w)| format!("  {}. {}", i + 1, w))
                .collect::<Vec<_>>()
                .join("\n")
        ))
    }
}

fn hermes_home_dir() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".hermes")
}

fn hermes_config_path() -> PathBuf {
    hermes_home_dir().join("config.yaml")
}

fn config_mentions_omni_plugin(config: &str) -> Option<&'static str> {
    if config
        .lines()
        .any(|l| item_names(l, "contexere") || flow_names(l, "contexere"))
    {
        Some("contexere")
    } else if config.contains("hermes-omni-plugin") {
        Some("hermes-omni-plugin")
    } else if config.contains("omni-signal-engine") {
        Some("omni-signal-engine")
    } else {
        None
    }
}

fn config_mentions_omni_mcp(config: &str) -> bool {
    let has_mcp_section = config.contains("mcp_servers:") || config.contains("mcp:");
    let has_omni_server = config.contains("omni:");
    let has_omni_command = config.contains("--mcp") || config.contains("CONTEXERE_AGENT_ID");
    has_mcp_section && has_omni_server && has_omni_command
}

fn configured_omni_plugin(config_path: &Path) -> Option<&'static str> {
    fs::read_to_string(config_path)
        .ok()
        .and_then(|config| config_mentions_omni_plugin(&config))
}

/// Appends a top-level YAML block. Splicing it after `plugins:` once ended that
/// mapping and disabled every plugin the user had (#377).
fn append_top_level_block(config: &str, block: &str) -> String {
    let mut out = String::with_capacity(config.len() + block.len() + 1);
    out.push_str(config);
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(block);
    out
}

fn configured_omni_mcp(config_path: &Path) -> bool {
    fs::read_to_string(config_path)
        .map(|config| config_mentions_omni_mcp(&config))
        .unwrap_or(false)
}

/// An MCP entry written before 0.9.0 names the host with `OMNI_AGENT_ID`, which
/// nothing reads any more (#1163). Renames the key in our entry under
/// `mcp_servers:`, or drops it when that entry already has `CONTEXERE_AGENT_ID`,
/// since one map cannot hold the key twice. Other servers are not touched, and
/// each line keeps its own ending. `None` when there is nothing to change.
fn rename_old_agent_id(config: &str) -> Option<String> {
    let lines: Vec<&str> = config.split_inclusive('\n').collect();
    let entry = our_mcp_entry(&lines)?;
    let old = entry
        .clone()
        .find(|&i| yaml_key(lines[i], "OMNI_AGENT_ID"))?;
    let has_new = entry
        .clone()
        .any(|i| yaml_key(lines[i], "CONTEXERE_AGENT_ID"));

    let mut out: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    if has_new {
        out.remove(old);
    } else {
        out[old] = out[old].replacen("OMNI_AGENT_ID", "CONTEXERE_AGENT_ID", 1);
    }
    Some(out.concat())
}

/// A path as a YAML double-quoted scalar. A JSON string is one, with the
/// backslashes of a Windows path escaped, which a bare `"{path}"` would not do.
fn yaml_string(path: &str) -> String {
    serde_json::to_string(path).unwrap_or_else(|_| "\"contexere\"".to_string())
}

/// A line without its YAML comment, so `mcp_servers: # tools` still matches.
fn yaml_code(l: &str) -> &str {
    let Some(i) = l.find('#') else { return l };
    let (before, _) = l.split_at(i);
    if before.is_empty() || before.ends_with(char::is_whitespace) {
        before
    } else {
        l
    }
}

fn yaml_key(l: &str, key: &str) -> bool {
    yaml_code(l).trim_start().starts_with(&format!("{key}:"))
}

/// The lines of our entry (`omni:` or `contexere:`) under `mcp_servers:`.
fn our_mcp_entry(lines: &[&str]) -> Option<std::ops::Range<usize>> {
    let indent = |l: &str| l.len() - l.trim_start().len();
    // The end of the block that starts at `from`: the next line with content
    // indented no deeper than `depth`. Blank and comment-only lines never end it.
    let end_of = |from: usize, depth: usize| {
        (from + 1..lines.len())
            .find(|&i| !yaml_code(lines[i]).trim().is_empty() && indent(lines[i]) <= depth)
            .unwrap_or(lines.len())
    };
    let section = lines
        .iter()
        .position(|l| yaml_code(l).trim_end() == "mcp_servers:")?;
    let start = (section + 1..end_of(section, 0))
        .find(|&i| matches!(yaml_code(lines[i]).trim(), "omni:" | "contexere:"))?;
    Some(start..end_of(start, indent(lines[start])))
}

/// An entry written before 0.9.0 runs the `omni` binary, which 0.9.0 no longer
/// installs, so Hermes cannot start the server (#1190 review). Points our entry's
/// `command` at `exe_path` and leaves every other server alone. `None` when it
/// already runs something else.
fn point_mcp_command_at(config: &str, exe_path: &str) -> Option<String> {
    let lines: Vec<&str> = config.split_inclusive('\n').collect();
    let entry = our_mcp_entry(&lines)?;
    let at = entry.clone().find(|&i| yaml_key(lines[i], "command"))?;
    let value = yaml_code(lines[at])
        .trim()
        .trim_start_matches("command:")
        .trim()
        .trim_matches(|c| c == '"' || c == '\'');
    if !crate::legacy::file_name_is_omni(value) {
        return None;
    }
    let line = lines[at];
    // Both cuts fall where trimming stopped, so on a character boundary.
    let (pad, _) = line.split_at(line.len() - line.trim_start().len());
    let (_, ending) = line.split_at(line.trim_end_matches(['\n', '\r']).len());
    let mut out: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    out[at] = format!("{pad}command: {}{ending}", yaml_string(exe_path));
    Some(out.concat())
}

fn configured_compression(config: &str) -> bool {
    let has_compression = config.contains("compression:");
    let has_enabled = config.contains("enabled: true") || config.contains("enabled:true");
    has_compression && has_enabled
}

/// Drops one `[section]` from a TOML document, line based so a hand-edited file
/// is not reformatted. The block ends at the next `[` in column zero.
fn strip_toml_section(config: &str, header: &str) -> String {
    let lines: Vec<&str> = config.lines().collect();
    let Some(start) = lines.iter().position(|l| l.trim_end() == header) else {
        return config.to_string();
    };
    let end = lines
        .iter()
        .enumerate()
        .skip(start + 1)
        .find(|(_, l)| l.starts_with('['))
        .map(|(i, _)| i)
        .unwrap_or(lines.len());

    let mut kept: Vec<&str> = Vec::with_capacity(lines.len());
    kept.extend_from_slice(&lines[..start]);
    kept.extend_from_slice(&lines[end..]);
    let mut out = kept.join("\n");
    if config.ends_with('\n') && !out.is_empty() {
        out.push('\n');
    }
    out
}

/// Removes only OMNI's entry under `mcp_servers:`, and the key when nothing
/// else is left: the mapping is shared with the user's other servers. `None`
/// when nothing of ours was there.
fn remove_omni_mcp_server(config: &str) -> Option<String> {
    let lines: Vec<&str> = config.lines().collect();
    let start = lines
        .iter()
        .position(|l| l.trim_end() == "mcp_servers:" || l.trim_end() == "mcp:")?;

    // Runs to the next top-level key; blank lines belong to the block.
    let mut end = lines.len();
    for (i, line) in lines.iter().enumerate().skip(start + 1) {
        if !line.trim().is_empty() && !line.starts_with([' ', '\t']) {
            end = i;
            break;
        }
    }

    let indent = |l: &str| l.len() - l.trim_start().len();
    let child_indent = lines[start + 1..end]
        .iter()
        .find(|l| !l.trim().is_empty())
        .map(|l| indent(l))?;

    let omni_at = lines[start + 1..end]
        .iter()
        .position(|l| indent(l) == child_indent && l.trim() == "omni:")
        .map(|i| start + 1 + i)?;

    let mut omni_end = end;
    for (i, line) in lines
        .iter()
        .enumerate()
        .skip(omni_at + 1)
        .take(end - omni_at - 1)
    {
        if !line.trim().is_empty() && indent(line) <= child_indent {
            omni_end = i;
            break;
        }
    }

    let mut kept: Vec<&str> = Vec::with_capacity(lines.len());
    kept.extend_from_slice(&lines[..start + 1]);
    kept.extend_from_slice(&lines[start + 1..omni_at]);
    kept.extend_from_slice(&lines[omni_end..]);

    let still_has_children = kept
        .iter()
        .skip(start + 1)
        .take_while(|l| l.trim().is_empty() || l.starts_with([' ', '\t']))
        .any(|l| !l.trim().is_empty());
    if !still_has_children {
        kept.remove(start);
    }

    let mut out = kept.join("\n");
    if config.ends_with('\n') {
        out.push('\n');
    }
    Some(out)
}

fn configured_compression_in_config(config_path: &Path) -> bool {
    fs::read_to_string(config_path)
        .map(|config| configured_compression(&config))
        .unwrap_or(false)
}

/// The plugin source with the binary path substituted in as a JSON string, so a
/// quote or a Windows `\U` cannot break the Python literal.
fn render_plugin(exe_path: &str) -> String {
    let literal = serde_json::to_string(exe_path).unwrap_or_else(|_| "\"omni\"".to_string());
    // The crate's own copy, so it can be published; a test keeps it equal to plugins/.
    include_str!("../../assets/hermes_plugin.py").replace("\"{{CONTEXERE_BIN}}\"", &literal)
}

impl AgentIntegration for HermesIntegration {
    fn present(&self) -> bool {
        hermes_home_dir().is_dir()
    }

    /// `transform_tool_result` fires for every tool, so this host runs the Read,
    /// Grep and WebFetch distillers too (#687).
    fn tier(&self) -> crate::agents::Tier {
        crate::agents::Tier::Full
    }

    fn id(&self) -> &'static str {
        "hermes"
    }

    fn name(&self) -> &'static str {
        "Hermes Agent"
    }

    fn install(&self, exe_path: &str) -> anyhow::Result<()> {
        let mut actions = Vec::new();
        let mut warnings = Vec::new();

        let dest = plugin_dir();
        super::create_dir_all(&dest)?;

        let plugin_yaml_content = r#"name: contexere
version: "1.0"
description: Contexere integration for Hermes Agent hooks
"#;

        // A real Python file compiled by CI; the old Rust literal never parsed (#628).
        let init_py_content = render_plugin(exe_path);

        super::write_config(dest.join("plugin.yaml"), plugin_yaml_content)?;
        super::write_config(dest.join("__init__.py"), init_py_content)?;
        actions.push(format!(
            "{} Installed Hermes plugin to ~/.hermes/plugins/contexere/",
            "✓".green()
        ));

        let config_path = hermes_config_path();
        if let Ok(config) = fs::read_to_string(&config_path)
            && let Some(updated) = rename_enabled_plugin(&config)
        {
            super::write_config(&config_path, updated)?;
            actions.push(format!(
                "{} Enabled the plugin as contexere in ~/.hermes/config.yaml, in place of {LEGACY_ID}",
                "✓".green()
            ));
        }

        // Two copies would both load and run every hook twice. Removed only once the
        // config no longer names it, so a form this cannot rewrite keeps a working plugin.
        let legacy = legacy_plugin_dir();
        let still_named = fs::read_to_string(&config_path).is_ok_and(|c| c.contains(LEGACY_ID));
        if legacy.exists() && still_named {
            warnings.push(format!(
                "~/.hermes/config.yaml still names {LEGACY_ID}; replace it with contexere, then delete ~/.hermes/plugins/{LEGACY_ID}/"
            ));
        } else if legacy.exists() {
            super::remove_dir_all(&legacy)?;
            actions.push(format!(
                "{} Removed the old plugin at ~/.hermes/plugins/{LEGACY_ID}/",
                "✓".green()
            ));
        }
        let requires_manual_plugin_step = !fs::metadata(&config_path)
            .ok()
            .map(|meta| meta.is_file())
            .unwrap_or(false);

        if requires_manual_plugin_step {
            actions.push(format!(
                "{} Run {} to enable the Contexere plugin",
                "→".cyan(),
                "hermes plugins enable contexere".bright_black()
            ));
            warnings.push(
                "Hermes config not found; enable the Contexere plugin once Hermes is initialized."
                    .to_string(),
            );
        }

        if let Ok(config) = fs::read_to_string(&config_path) {
            if configured_omni_mcp(&config_path) {
                let mut current = config.clone();
                if let Some(updated) = rename_old_agent_id(&current) {
                    current = updated;
                    actions.push(format!(
                        "{} Switched OMNI_AGENT_ID to CONTEXERE_AGENT_ID in ~/.hermes/config.yaml",
                        "✓".green()
                    ));
                }
                if let Some(updated) = point_mcp_command_at(&current, exe_path) {
                    current = updated;
                    actions.push(format!(
                        "{} Pointed the MCP server at {exe_path} in ~/.hermes/config.yaml",
                        "✓".green()
                    ));
                }
                if current != config {
                    super::write_config(&config_path, current)?;
                }
                actions.push(
                    format!(
                        "{} Contexere MCP server is already registered in ~/.hermes/config.yaml",
                        "✓".green()
                    )
                    .to_string(),
                );
            } else {
                let mcp_block = "\nmcp_servers:\n  omni:\n    command: {}\n    args: [\"--mcp\"]\n    env:\n      CONTEXERE_AGENT_ID: \"hermes\"\n\n";
                let mcp_block = mcp_block.replace("{}", &yaml_string(exe_path));

                let updated = append_top_level_block(&config, &mcp_block);
                actions.push(
                    format!(
                        "{} Registered Contexere MCP server in ~/.hermes/config.yaml",
                        "✓".green()
                    )
                    .to_string(),
                );

                super::write_config(&config_path, updated)?;
            }

            if configured_compression_in_config(&config_path) {
                actions.push(
                    format!(
                        "{} Hermes compression is already enabled in ~/.hermes/config.yaml",
                        "✓".green()
                    )
                    .to_string(),
                );
            } else if !requires_manual_plugin_step {
                #[allow(clippy::collapsible_if)]
                if let Ok(current) = fs::read_to_string(&config_path) {
                    let compression_block = "\ncompression:\n  enabled: true\n  threshold: 0.50\n  target_ratio: 0.20\n\n";

                    let mut updated = current;
                    if !updated.contains("compression:") {
                        updated.push_str(compression_block);
                        actions.push(
                            format!(
                                "{} Enabled Hermes compression in ~/.hermes/config.yaml",
                                "✓".bright_green()
                            )
                            .to_string(),
                        );
                        super::write_config(&config_path, updated)?;
                    }
                }
            }
        } else {
            warnings.push(
                "Could not read ~/.hermes/config.yaml to register the Contexere MCP server."
                    .to_string(),
            );
        }

        let omni_config_path = omni_config_path();
        super::create_dir_all(omni_home_dir())?;
        let default_config = crate::agents::hermes::hermes_default_config();

        let mut config_lines = Vec::new();
        config_lines.push("\n[agents.hermes]".to_string());
        config_lines.push(format!(
            "mode = \"{}\"",
            format!("{:?}", default_config.mode.unwrap_or_default()).to_lowercase()
        ));
        if let Some(readfile) = default_config.enable_readfile_distillation {
            config_lines.push(format!("enable_readfile_distillation = {}", readfile));
        }
        if let Some(grep) = default_config.enable_grep_distillation {
            config_lines.push(format!("enable_grep_distillation = {}", grep));
        }
        if let Some(webfetch) = default_config.enable_webfetch_distillation {
            config_lines.push(format!("enable_webfetch_distillation = {}", webfetch));
        }
        if let Some(pinned) = &default_config
            .pinned_files
            .as_ref()
            .filter(|p| !p.is_empty())
        {
            config_lines.push("pinned_files = [".to_string());
            for path in *pinned {
                config_lines.push(format!("  \"{}\",", path));
            }
            config_lines.push("]".to_string());
        }

        let existing = fs::read_to_string(&omni_config_path).unwrap_or_default();
        if !existing.contains("[agents.hermes]") {
            let mut updated = existing;
            if !updated.is_empty() && !updated.ends_with('\n') {
                updated.push('\n');
            }
            updated.push_str(&format!("{}\n", config_lines.join("\n")));
            super::write_config(&omni_config_path, updated)?;
            actions.push(
                format!(
                    "{} Wrote Hermes Contexere defaults to {}",
                    "✓".green(),
                    omni_config_path.display().to_string().bright_black()
                )
                .to_string(),
            );
        } else {
            actions.push(
                format!(
                    "{} Hermes Contexere config already exists at {}",
                    "✓".green(),
                    omni_config_path.display().to_string().bright_black()
                )
                .to_string(),
            );
        }

        for message in &actions {
            crate::agent_report!("  {}", message);
        }

        if !warnings.is_empty() {
            crate::agent_report!("\n  {}", "Warnings:".yellow());
            for warning in &warnings {
                crate::agent_report!("   - {}", warning);
            }
        }

        Ok(())
    }

    fn uninstall(&self) -> anyhow::Result<()> {
        // Both install forms: plugin directory and config.yaml entry (#445).
        let mut did_something = false;

        for dest in [plugin_dir(), legacy_plugin_dir()] {
            if dest.exists() {
                super::remove_dir_all(&dest)?;
                did_something = true;
                crate::agent_report!(
                    "  {} Removed Hermes plugin from ~/.hermes/plugins/",
                    "✓".yellow()
                );
            }
        }

        let config_path = hermes_config_path();
        if let Ok(config) = fs::read_to_string(&config_path)
            && let Some(updated) = remove_omni_mcp_server(&config)
        {
            super::write_config(&config_path, updated)?;
            did_something = true;
            crate::agent_report!(
                "  {} Removed the Contexere MCP server from ~/.hermes/config.yaml",
                "✓".yellow()
            );
        }

        let omni_cfg = omni_config_path();
        if let Ok(cfg) = fs::read_to_string(&omni_cfg)
            && cfg.contains("[agents.hermes]")
        {
            let stripped = strip_toml_section(&cfg, "[agents.hermes]");
            super::write_config(&omni_cfg, stripped)?;
            did_something = true;
            crate::agent_report!(
                "  {} Removed [agents.hermes] from omni's config",
                "✓".yellow()
            );
        }

        // Compression is a Hermes setting; whether we enabled it is unknowable, so
        // say so rather than guess.
        if configured_compression_in_config(&config_path) {
            crate::agent_report!(
                "  {} Left compression: enabled in ~/.hermes/config.yaml, it is a Hermes setting",
                "-".bright_black()
            );
        }

        if !did_something {
            crate::agent_report!("  {} Hermes was not installed", "-".bright_black());
        }
        Ok(())
    }

    fn doctor_check(&self, fix_mode: bool, warnings: &mut Vec<String>) -> bool {
        let dest = plugin_dir();
        let config_path = hermes_config_path();
        let directory_plugin_installed = dest.join("plugin.yaml").exists();
        let configured_plugin = configured_omni_plugin(&config_path);
        let mcp_configured = configured_omni_mcp(&config_path);
        let compression_on = configured_compression_in_config(&config_path);
        let omni_cfg = omni_config_path();
        let has_hermes_section = fs::read_to_string(&omni_cfg)
            .map(|c| c.contains("[agents.hermes]"))
            .unwrap_or(false);
        let installed = directory_plugin_installed || configured_plugin.is_some();

        crate::agent_report!("\n  {}", "Hermes Agent:".cyan());

        if directory_plugin_installed {
            crate::agent_report!(
                "   {:>15} {} {}",
                "Plugin:".bright_black(),
                "~/.hermes/plugins/contexere/".bright_black(),
                "[OK]".green().bold()
            );
        } else if let Some(plugin_name) = configured_plugin {
            crate::agent_report!(
                "   {:>15} {} {}",
                "Plugin:".bright_black(),
                format!("{} in ~/.hermes/config.yaml", plugin_name).bright_black(),
                "[OK]".green().bold()
            );
        } else {
            crate::agent_report!(
                "   {:>15} {}",
                "Plugin:".bright_black(),
                "not installed [MISSING]".red().bold()
            );
            warnings.push("Hermes Contexere plugin is not installed.".to_string());
        }

        crate::agent_report!(
            "   {:>15} {}",
            "MCP Server:".bright_black(),
            if mcp_configured {
                "registered [OK]".green().bold()
            } else {
                "not registered [MISSING]".red().bold()
            }
        );
        // The config's MCP env and an installed plugin's own copy both set it.
        // The config's MCP env and an installed plugin's own copy, old dir included.
        let old_id = super::report_old_agent_id_in(
            self.name(),
            &[
                &config_path,
                &dest.join("__init__.py"),
                &legacy_plugin_dir().join("__init__.py"),
            ],
            warnings,
        );
        if !mcp_configured {
            warnings.push("Contexere MCP server is not registered in Hermes config.".to_string());
        }

        crate::agent_report!(
            "   {:>15} {}",
            "Compression:".bright_black(),
            if compression_on {
                "enabled [OK]".green().bold()
            } else {
                "disabled [WARN]".yellow().bold()
            }
        );
        if !compression_on {
            warnings.push(
                "Hermes compression is disabled; context pressure warnings will not trigger compaction."
                    .to_string(),
            );
        }

        crate::agent_report!(
            "   {:>15} {}",
            "Contexere Config:".bright_black(),
            if has_hermes_section {
                "[agents.hermes] present [OK]".green().bold()
            } else {
                "[agents.hermes] missing [WARN]".yellow().bold()
            }
        );
        if !has_hermes_section {
            warnings.push(
                "~/.contexere/config.toml has no [agents.hermes] section; using built-in defaults."
                    .to_string(),
            );
        }

        #[allow(clippy::collapsible_if)]
        if fix_mode && (!installed || !mcp_configured || !compression_on || !has_hermes_section) {
            if let Ok(exe) = std::env::current_exe() {
                let exe_str = exe.to_string_lossy().to_string();
                crate::agent_report!(
                    "   {:>15} {}",
                    "Auto-fix:".bright_black(),
                    "Re-running contexere init --hermes...".yellow()
                );
                match self.install(&exe_str) {
                    Ok(()) => {
                        crate::agent_report!(
                            "   {:>15} {}",
                            "".bright_black(),
                            "\u{2713} Auto-fix applied. Restart Hermes to activate."
                                .green()
                                .bold()
                        );
                    }
                    Err(e) => {
                        crate::agent_report!(
                            "   {:>15} {}",
                            "".bright_black(),
                            format!("\u{2717} Auto-fix failed: {}", e).red().bold()
                        );
                    }
                }
            }
        }

        if installed && !mcp_configured {
            crate::agent_report!(
                "   {:>15} {}",
                "Note:".bright_black(),
                "MCP is optional; native Hermes plugin detection passed.".bright_black()
            );
        }

        installed && !old_id
    }
}

/// Hermes defaults: pipe mode via `CONTEXERE_CMD`, no PreToolUse hook, and more
/// aggressive compression since Hermes summarises its own context.
pub fn hermes_default_config() -> crate::guard::config::AgentConfig {
    crate::guard::config::AgentConfig {
        mode: Some(crate::guard::config::DistillationMode::Efficient),
        enable_readfile_distillation: Some(true),
        enable_grep_distillation: Some(true),
        enable_webfetch_distillation: Some(true),
        pinned_files: Some(vec![
            "AGENTS.md".to_string(),
            ".omni/CONTEXT.md".to_string(),
        ]),
    }
}

/// Command patterns commonly issued by Hermes agent tool calls
pub fn hermes_command_patterns() -> Vec<&'static str> {
    vec![
        "terminal", "hermes", "shell", "python", "node", "npm", "pip",
    ]
}

/// Check if a given agent_id looks like Hermes
pub fn is_hermes_agent(agent_id: &str) -> bool {
    let id = agent_id.to_lowercase();
    id == "hermes" || id.starts_with("hermes-") || id.contains("hermes")
}

#[cfg(test)]
mod tests {
    /// #1190 review: an entry written before 0.9.0 runs `omni`, which 0.9.0 does
    /// not install; `init` points it at this binary and leaves other servers alone.
    #[test]
    fn points_an_old_omni_command_at_this_binary() {
        let config = "model: x\nmcp_servers:\n  other:\n    command: \"/usr/bin/omni\"\n  omni:\n    command: \"/opt/homebrew/bin/omni\"\n    args: [\"--mcp\"]\n";
        let out =
            super::point_mcp_command_at(config, "/opt/homebrew/bin/contexere").expect("rewritten");
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(
            lines,
            [
                "model: x",
                "mcp_servers:",
                "  other:",
                "    command: \"/usr/bin/omni\"",
                "  omni:",
                "    command: \"/opt/homebrew/bin/contexere\"",
                "    args: [\"--mcp\"]",
            ],
            "only our entry's command changes"
        );
    }

    /// A Windows path keeps its backslashes as YAML escapes, so the file still parses.
    #[test]
    fn writes_a_windows_path_as_a_valid_yaml_string() {
        let config = "mcp_servers:\n  omni:\n    command: \"C:\\\\bin\\\\omni.exe\"\n";
        let out = super::point_mcp_command_at(config, r"C:\Users\Alice\contexere.exe")
            .expect("rewritten");
        let line = out
            .lines()
            .find(|l| l.trim_start().starts_with("command:"))
            .expect("command line");
        assert_eq!(line.trim(), r#"command: "C:\\Users\\Alice\\contexere.exe""#);
    }

    #[test]
    fn leaves_a_current_command_alone() {
        let config = "mcp_servers:\n  contexere:\n    command: /opt/homebrew/bin/contexere\n    args: [\"--mcp\"]\n";
        assert_eq!(super::point_mcp_command_at(config, "/x/contexere"), None);
    }

    use super::rename_old_agent_id;

    fn lines_of(s: Option<String>) -> Vec<String> {
        s.expect("rewritten").lines().map(str::to_string).collect()
    }

    /// #1163: our entry gets the key Contexere reads; another server's settings,
    /// even one already on the new name, stay as they are.
    #[test]
    fn switches_the_old_agent_id_in_our_entry_only() {
        let config = "model: x\nmcp_servers:\n  other:\n    env:\n      CONTEXERE_AGENT_ID: \"x\"\n      OMNI_AGENT_ID: \"x\"\n  omni:\n    command: \"/bin/omni\"\n    env:\n      OMNI_AGENT_ID: \"hermes\"\nplugins: []\n";
        let want: Vec<String> = config
            .lines()
            .map(|l| {
                l.replace(
                    "OMNI_AGENT_ID: \"hermes\"",
                    "CONTEXERE_AGENT_ID: \"hermes\"",
                )
            })
            .collect();
        assert_eq!(lines_of(rename_old_agent_id(config)), want);
    }

    /// A second `CONTEXERE_AGENT_ID` in one map would be invalid YAML.
    #[test]
    fn drops_the_old_agent_id_beside_the_new_one() {
        let config = "mcp_servers:\n  omni:\n    env:\n      OMNI_AGENT_ID: \"hermes\"\n      CONTEXERE_AGENT_ID: \"hermes\"\n";
        let want: Vec<&str> = config
            .lines()
            .filter(|l| !l.contains("OMNI_AGENT_ID"))
            .collect();
        assert_eq!(lines_of(rename_old_agent_id(config)), want);
        assert_eq!(
            rename_old_agent_id(
                "mcp_servers:\n  omni:\n    env:\n      CONTEXERE_AGENT_ID: \"h\"\n"
            ),
            None
        );
    }

    /// #1164 review: YAML comments neither hide the section nor end our entry.
    #[test]
    fn finds_our_entry_past_yaml_comments() {
        let config = "mcp_servers: # MCP tools\n# Contexere\n  omni: # ours\n    env:\n      # host id\n      OMNI_AGENT_ID: \"hermes\" # set by init\n";
        let want: Vec<String> = config
            .lines()
            .map(|l| l.replace("OMNI_AGENT_ID", "CONTEXERE_AGENT_ID"))
            .collect();
        assert_eq!(lines_of(rename_old_agent_id(config)), want);
    }

    /// Malformed or partial configs change nothing and never panic, including a
    /// `#` after a multi-byte character.
    #[test]
    fn leaves_broken_configs_alone() {
        for config in [
            "",
            "#",
            "mcp_servers:",
            "mcp_servers:\n  omni:",
            "  omni:\n    env:\n      OMNI_AGENT_ID: \"hermes\"\n",
            "mcp_servers:\n  other:\n    OMNI_AGENT_ID: \"x\"\n",
            "mcp_servers:\n  omni:\n    env:\n      OMNI_AGENT_ID\n",
            "mcp_servers: é#x\n\t omni:\n",
            "mcp_servers:\nomni:\n  OMNI_AGENT_ID: \"hermes\"\n",
        ] {
            assert_eq!(rename_old_agent_id(config), None, "{config:?}");
        }
    }

    /// The last line may lack its newline and still be fixed.
    #[test]
    fn fixes_a_last_line_without_a_newline() {
        assert_eq!(
            lines_of(rename_old_agent_id(
                "mcp_servers:\n  omni:\n    OMNI_AGENT_ID: \"h\""
            )),
            vec!["mcp_servers:", "  omni:", "    CONTEXERE_AGENT_ID: \"h\""]
        );
    }

    /// A config saved with CRLF endings keeps them.
    #[test]
    fn keeps_crlf_line_endings() {
        let config = "mcp_servers:\r\n  omni:\r\n    env:\r\n      OMNI_AGENT_ID: \"hermes\"\r\n";
        let out = rename_old_agent_id(config).expect("rewritten");
        assert_eq!(out.matches("\r\n").count(), 4, "{out:?}");
        assert!(out.contains("CONTEXERE_AGENT_ID"), "{out:?}");
    }

    /// The crate ships its own copy of the plugin so it can be published; this
    /// keeps that copy byte-identical to the one users install from `plugins/`.
    #[test]
    fn ships_the_same_plugin_users_install() {
        let installed = std::fs::read_to_string("../../plugins/hermes/__init__.py")
            .expect("plugins/hermes/__init__.py ships with the repo");
        assert_eq!(include_str!("../../assets/hermes_plugin.py"), installed);
    }

    /// The plugin asks Hermes to compact on the wording of the pressure warning,
    /// so the two must not drift apart again (#1073).
    #[test]
    fn matches_the_wording_of_both_pressure_warnings() {
        use crate::pipeline::{ContextPressure, SessionState};
        let plugin = include_str!("../../assets/hermes_plugin.py");
        for (pressure, ask) in [
            (ContextPressure::Warning, "Consider compacting"),
            (ContextPressure::Critical, "COMPACT NOW"),
        ] {
            let mut state = SessionState::new();
            state.context_pressure = pressure;
            let warning = state
                .pressure_warning()
                .expect("a warning at this pressure");
            assert!(warning.contains(ask), "{warning}");
            assert!(
                plugin.contains(&format!("\"{ask}\"")),
                "the plugin no longer matches {ask:?}"
            );
        }
    }
    #[test]
    fn removes_the_omni_server_and_leaves_the_users_own() {
        let config = "plugins:\n  - name: my-linter\n\nmcp_servers:\n  omni:\n    command: \"/usr/local/bin/omni\"\n    args: [\"--mcp\"]\n    env:\n      CONTEXERE_AGENT_ID: \"hermes\"\n  their-server:\n    command: \"/usr/bin/other\"\n";

        let out = super::remove_omni_mcp_server(config).expect("ours was there");

        assert!(!out.contains("omni:"), "our entry must go: {out}");
        assert!(
            !out.contains("CONTEXERE_AGENT_ID"),
            "and its children: {out}"
        );
        assert!(out.contains("their-server:"), "theirs must stay: {out}");
        assert!(
            out.contains("mcp_servers:"),
            "the key still has an entry: {out}"
        );
        assert!(
            out.contains("my-linter"),
            "unrelated blocks are untouched: {out}"
        );
    }

    #[test]
    fn drops_the_key_when_omni_was_its_only_entry() {
        let config = "plugins:\n  - name: my-linter\n\nmcp_servers:\n  omni:\n    command: \"/usr/local/bin/omni\"\n    args: [\"--mcp\"]\n";

        let out = super::remove_omni_mcp_server(config).expect("ours was there");

        assert!(
            !out.contains("mcp_servers:"),
            "an empty mapping is noise: {out}"
        );
        assert!(out.contains("my-linter"), "{out}");
    }

    #[test]
    fn reports_nothing_to_remove_rather_than_rewriting_the_file() {
        let config = "plugins:\n  - name: my-linter\n";

        assert!(super::remove_omni_mcp_server(config).is_none());
    }

    #[test]
    fn strips_our_toml_section_and_stops_at_the_next_one() {
        let config = "[core]\nmode = \"balanced\"\n\n[agents.hermes]\nmode = \"aggressive\"\nenable_grep_distillation = true\n\n[agents.pi]\nmode = \"balanced\"\n";

        let out = super::strip_toml_section(config, "[agents.hermes]");

        assert!(!out.contains("[agents.hermes]"), "{out}");
        assert!(!out.contains("aggressive"), "its keys go with it: {out}");
        assert!(out.contains("[agents.pi]"), "the next section stays: {out}");
        assert!(out.contains("[core]"), "{out}");
    }

    use super::append_top_level_block;

    #[test]
    fn appending_leaves_an_existing_plugins_block_intact() {
        let config =
            "plugins:\n  my-linter:\n    enabled: true\n  my-formatter:\n    enabled: true\n";
        let block = "\nmcp_servers:\n  omni:\n    command: \"/usr/local/bin/omni\"\n";

        let out = append_top_level_block(config, block);

        let plugins_at = out.find("plugins:").expect("plugins kept");
        let mcp_at = out.find("mcp_servers:").expect("block added");
        assert!(
            plugins_at < mcp_at,
            "the block was placed above plugins:\n{out}"
        );
        for entry in ["my-linter", "my-formatter"] {
            let at = out
                .find(entry)
                .unwrap_or_else(|| panic!("{entry} lost:\n{out}"));
            assert!(at < mcp_at, "{entry} was captured by the new block:\n{out}");
        }
    }

    #[test]
    fn separates_the_block_from_an_unterminated_last_line() {
        let out = append_top_level_block("model: gpt-5", "\nmcp_servers:\n  omni: {}\n");

        assert!(out.contains("model: gpt-5\n"), "{out}");
    }
    use super::{
        config_mentions_omni_mcp, config_mentions_omni_plugin, configured_compression,
        rename_enabled_plugin,
    };

    fn lines(s: Option<String>) -> Vec<String> {
        s.expect("rewritten").lines().map(str::to_string).collect()
    }

    #[test]
    fn renames_the_old_enabled_plugin_in_every_yaml_form() {
        let config = "plugins:\n  enabled:\n    - disk-cleanup\n    - omni-signal-engine\n    - \"omni-signal-engine\"\n    - omni-signal-engine # local\nmodel: x\n";
        assert_eq!(
            lines(rename_enabled_plugin(config)),
            [
                "plugins:",
                "  enabled:",
                "    - disk-cleanup",
                "    - contexere",
                "    - \"contexere\"",
                "    - contexere # local",
                "model: x",
            ]
        );
        assert_eq!(
            lines(rename_enabled_plugin(
                "plugins:\n  enabled: [disk-cleanup, omni-signal-engine]\n"
            )),
            ["plugins:", "  enabled: [disk-cleanup, contexere]"]
        );
        assert_eq!(
            config_mentions_omni_plugin("  enabled:\n    - contexere\n"),
            Some("contexere")
        );
    }

    #[test]
    fn ignores_a_name_inside_a_comment() {
        let config = "plugins:\n  # enabled: [contexere]\n  enabled:\n    - omni-signal-engine # [contexere]\n";
        assert_eq!(
            lines(rename_enabled_plugin(config)),
            [
                "plugins:",
                "  # enabled: [contexere]",
                "  enabled:",
                "    - contexere # [contexere]",
            ]
        );
    }

    #[test]
    fn drops_the_old_name_when_contexere_is_already_enabled() {
        let config = "plugins:\n  enabled:\n    - contexere\n    - omni-signal-engine\n";
        assert_eq!(
            lines(rename_enabled_plugin(config)),
            ["plugins:", "  enabled:", "    - contexere"]
        );
        assert_eq!(
            rename_enabled_plugin("plugins:\n  enabled:\n    - contexere\n"),
            None
        );
    }

    #[test]
    fn detects_packaged_hermes_omni_plugin_in_config() {
        let config = r#""
plugins:
  enabled:
    - disk-cleanup
    - hermes-omni-plugin
"#;

        assert_eq!(
            config_mentions_omni_plugin(config),
            Some("hermes-omni-plugin")
        );
    }

    #[test]
    fn detects_legacy_omni_signal_engine_plugin_in_config() {
        let config = r#"
plugins:
  enabled:
    - omni-signal-engine
"#;

        assert_eq!(
            config_mentions_omni_plugin(config),
            Some("omni-signal-engine")
        );
    }

    #[test]
    fn detects_hermes_omni_mcp_config() {
        let config = r#"
mcp_servers:
  omni:
    command: "omni"
    args: ["--mcp"]
    env:
      CONTEXERE_AGENT_ID: "hermes"
"#;

        assert!(config_mentions_omni_mcp(config));
    }

    #[test]
    fn missing_plugin_and_mcp_config_are_not_detected() {
        let config = r#"
plugins:
  enabled:
    - unrelated-plugin
"#;

        assert_eq!(config_mentions_omni_plugin(config), None);
        assert!(!config_mentions_omni_mcp(config));
    }

    #[test]
    fn detects_hermes_agent_id() {
        assert!(super::is_hermes_agent("hermes"));
        assert!(super::is_hermes_agent("HERMES"));
        assert!(super::is_hermes_agent("hermes-cli"));
        assert!(super::is_hermes_agent("my-hermes-agent"));
        assert!(!super::is_hermes_agent("claude"));
        assert!(!super::is_hermes_agent("cursor"));
    }

    #[test]
    fn hermes_default_config_enables_efficient_mode_and_pins_files() {
        let config = super::hermes_default_config();
        assert_eq!(
            config.mode,
            Some(crate::guard::config::DistillationMode::Efficient)
        );
        assert_eq!(config.enable_readfile_distillation, Some(true));
        assert_eq!(config.enable_grep_distillation, Some(true));
        assert_eq!(config.enable_webfetch_distillation, Some(true));
        let pinned = config.pinned_files.unwrap_or_default();
        assert!(pinned.contains(&"AGENTS.md".to_string()));
        assert!(pinned.contains(&".omni/CONTEXT.md".to_string()));
    }

    #[test]
    fn hermes_command_patterns_includes_common_hermes_tools() {
        let pats = super::hermes_command_patterns();
        assert!(pats.contains(&"terminal"));
        assert!(pats.contains(&"python"));
        assert!(pats.contains(&"npm"));
        assert!(pats.contains(&"hermes"));
    }

    #[test]
    fn detects_compression_enabled() {
        let config = "compression:\n  enabled: true\n  threshold: 0.50";
        assert!(configured_compression(config));
    }

    #[test]
    fn detects_compression_disabled() {
        let config = "plugins:\n  enabled:\n    - foo";
        assert!(!configured_compression(config));
    }

    #[test]
    fn validate_startup_returns_some_when_hermes_not_installed() {
        // Depends on the host, so only checks it does not panic.
        let result = super::validate_startup();
        if let Some(msg) = &result {
            assert!(msg.contains("CONTEXERE × Hermes") || msg.contains("Startup Validation"));
        }
    }

    #[test]
    fn the_rendered_plugin_registers_the_hooks_that_replace_a_result() {
        let src = super::render_plugin("/usr/local/bin/omni");

        for hook in ["transform_terminal_output", "transform_tool_result"] {
            assert!(
                src.contains(&format!("ctx.register_hook(\"{hook}\"")),
                "the only two hooks whose return value Hermes uses: {hook}"
            );
        }
        assert!(
            !src.contains("{{CONTEXERE_BIN}}"),
            "the placeholder must not survive into the installed file"
        );
        assert!(
            src.contains("_CONTEXERE_BIN = \"/usr/local/bin/omni\""),
            "the binary path is what the hooks shell out to: {src:.400}"
        );
    }

    #[test]
    fn a_windows_path_is_escaped_rather_than_pasted() {
        let src = super::render_plugin(r"C:\Users\dev\.cargo\bin\omni.exe");

        assert!(
            src.contains(r"C:\\Users\\dev"),
            "backslashes have to survive as escapes, not as escape sequences"
        );
        assert!(
            !src.contains(r#"= "C:\Users"#),
            "a raw Windows path in a Python string is a unicode-escape error"
        );
    }
}
