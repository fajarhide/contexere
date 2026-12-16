use crate::store::sqlite::Store;
use colored::*;
use std::fs;

/// Read by both `print_help` and `super::check_flags` (#151).
const FLAGS: super::Flags = &[
    (
        "--fix",
        "Automatically fix configuration and integration issues",
    ),
    ("--json", "Machine-readable JSON output"),
    (
        "--mcp",
        "Start each configured MCP server and check it answers (runs their commands)",
    ),
    (
        "--detail",
        "Print every integration row, not just the ones needing attention",
    ),
];

fn print_help() {
    println!(
        "\n{} {}: Installation diagnostics",
        "contexere".bold().cyan(),
        "doctor".bold().yellow()
    );
    println!("\n{}", "USAGE:".bold().bright_white());
    println!("  contexere doctor {}", "[--fix] [--mcp]".cyan());

    println!("\n{}", "DESCRIPTION:".bold().bright_white());
    println!("  Checks the health of your Contexere installation, including:");
    println!("  • Binary version and accessibility");
    println!("  • Configuration directory and database");
    println!("  • Claude Code hook installation");
    println!("  • MCP server registration");
    println!("  • Filter trust and loading status");
    super::print_flags(FLAGS);
    println!();

    if let Some(latest) = crate::guard::update::check() {
        crate::guard::update::print_notification(&latest);
    }
}

fn format_time_ago(ts: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    if ts >= now {
        return "just now".to_string();
    }
    let diff = now - ts;
    if diff < 60 {
        format!("{} seconds ago", diff)
    } else if diff < 3600 {
        format!("{} minutes ago", diff / 60)
    } else if diff < 86400 {
        format!("{} hours ago", diff / 3600)
    } else {
        format!("{} days ago", diff / 86400)
    }
}

#[derive(serde::Serialize)]
pub struct DoctorJson {
    pub version: String,
    pub healthy: bool,
    pub checks: Vec<DoctorCheck>,
    pub fix_available: bool,
    /// Per-agent findings a check name cannot carry, such as Codex hooks awaiting
    /// review (#367); dropped, `--json` reported them healthy.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// One entry per integration, in `doctor`'s order, so a reader can tell which
    /// host a warning is about and whether that host is installed (#1177).
    pub agents: Vec<DoctorAgent>,
    /// Each host's own credential masking state (#1096).
    pub masking: Vec<super::doctor_masking::HostMasking>,
    /// `.env` files marked dev-only with `CONTEXERE_DEV_ENV` (#1118).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dev_env: Vec<String>,
    /// Only with `--mcp` (#1095).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mcp: Option<Vec<super::doctor_mcp::Probe>>,
    /// `keychain` or `file` (#1094).
    pub vault_backend: &'static str,
    /// Literal MCP env values `vault adopt` would move; `null` when a config or the
    /// vault index could not be read.
    pub plain_mcp_keys: Option<usize>,
    /// Entries holding a literal key adopt leaves alone: JSONC, args, remote headers.
    pub plain_mcp_keys_by_hand: Option<usize>,
}

type McpKeys = Result<
    (
        Vec<crate::vault::adopt::Change>,
        Vec<crate::vault::adopt::Skipped>,
    ),
    String,
>;

/// What `vault adopt` would move and what it leaves for the user. `plan(None)` never
/// loads the identity, so doctor raises no keychain dialog and creates nothing (#1094).
fn plain_mcp_keys() -> McpKeys {
    use crate::vault::adopt::{BROKEN, HAS_COMMENTS, IN_ARGS, REMOTE};
    let (changes, skipped) = crate::vault::adopt::plan(None)
        .map_err(|_| "unknown, the vault index could not be read".to_string())?;
    if let Some(broken) = skipped.iter().find(|s| s.reason == BROKEN) {
        return Err(format!(
            "unknown, a host config could not be read ({})",
            broken.host
        ));
    }
    let by_hand = skipped
        .into_iter()
        .filter(|s| [HAS_COMMENTS, IN_ARGS, REMOTE].contains(&s.reason.as_str()))
        .collect();
    Ok((changes, by_hand))
}

pub(crate) fn vault_line(backend: crate::vault::Backend) -> &'static str {
    match backend {
        crate::vault::Backend::Keychain => "vault: keychain",
        crate::vault::Backend::File => {
            "vault: file (mode 600, weaker: an agent running as you can reach it by a route the guard does not know)"
        }
    }
}

/// `host: a, b; host2: c`, each name once, hosts in the order found.
fn grouped<'a>(pairs: impl Iterator<Item = (&'a str, &'a str)>) -> String {
    let mut hosts: Vec<(&str, Vec<&str>)> = Vec::new();
    for (host, name) in pairs {
        let at = match hosts.iter().position(|(h, _)| *h == host) {
            Some(at) => at,
            None => {
                hosts.push((host, Vec::new()));
                hosts.len() - 1
            }
        };
        if !hosts[at].1.contains(&name) {
            hosts[at].1.push(name);
        }
    }
    hosts
        .iter()
        .map(|(h, names)| format!("{h}: {}", names.join(", ")))
        .collect::<Vec<_>>()
        .join("; ")
}

/// Env and server names only, never a value.
pub(crate) fn mcp_keys_line(keys: &McpKeys) -> String {
    let (changes, by_hand) = match keys {
        Ok(found) => found,
        Err(unknown) => return format!("mcp keys: {unknown}"),
    };
    let mut parts = Vec::new();
    if !changes.is_empty() {
        parts.push(format!(
            "{} left as plain text in host configs ({}), run contexere vault adopt",
            changes.len(),
            grouped(changes.iter().map(|c| (c.host.as_str(), c.env.as_str())))
        ));
    }
    if !by_hand.is_empty() {
        parts.push(format!(
            "{} {}need{} adopting by hand ({})",
            by_hand.len(),
            if changes.is_empty() { "" } else { "more " },
            if by_hand.len() == 1 { "s" } else { "" },
            grouped(by_hand.iter().map(|s| (s.host.as_str(), s.server.as_str())))
        ));
    }
    if parts.is_empty() {
        return "mcp keys: none".to_string();
    }
    format!("mcp keys: {}", parts.join("; "))
}

#[derive(serde::Serialize)]
pub struct DoctorAgent {
    pub id: &'static str,
    pub name: &'static str,
    pub tier: &'static str,
    pub present: bool,
    pub ok: bool,
    pub warnings: Vec<String>,
}

#[derive(serde::Serialize)]
pub struct DoctorCheck {
    pub name: String,
    pub ok: bool,
    pub message: String,
}

/// Changelog entries this build carries that no release contains (#137),
/// counted by `build.rs`. Unparseable means nothing to report.
fn unreleased_entries() -> usize {
    option_env!("CONTEXERE_UNRELEASED_ENTRIES")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}

/// The MCP line, naming the resolved id (often `terminal`) and offering the
/// override only when it is not already on.
pub(crate) fn mcp_tool_line(agent_id: &str, keep_everything: bool) -> String {
    let total = crate::mcp::policy::ALL_TOOL_COUNT;
    let (active, note) = if keep_everything {
        (total, "CONTEXERE_MCP_TOOLS=all is set")
    } else {
        (
            crate::mcp::policy::active_tools(agent_id).len(),
            "CONTEXERE_MCP_TOOLS=all restores the rest",
        )
    };
    format!("  MCP tools:      {active} of {total} advertised to {agent_id} ({note})")
}

fn run_json(args: &[String]) -> anyhow::Result<()> {
    let fix_mode = super::has_flag(args, "--fix");
    let mut checks = Vec::new();
    let mut all_ok = true;
    let mut fix_available = false;

    checks.push(DoctorCheck {
        name: "binary".to_string(),
        ok: true,
        message: format!("contexere v{}", env!("CARGO_PKG_VERSION")),
    });

    let conf_dir = crate::paths::config_home();
    if conf_dir.exists() {
        let test_file = conf_dir.join(".write_test");
        if fs::write(&test_file, "ok").is_ok() {
            let _ = fs::remove_file(&test_file);
            checks.push(DoctorCheck {
                name: "config".to_string(),
                ok: true,
                message: "config valid".to_string(),
            });
        } else {
            checks.push(DoctorCheck {
                name: "config".to_string(),
                ok: false,
                message: format!("Cannot write to {}/. Sandbox issue?", conf_dir.display()),
            });
            all_ok = false;
        }
    } else {
        if fix_mode && fs::create_dir_all(&conf_dir).is_ok() {
            checks.push(DoctorCheck {
                name: "config".to_string(),
                ok: true,
                message: "config directory created".to_string(),
            });
        } else {
            checks.push(DoctorCheck {
                name: "config".to_string(),
                ok: false,
                message: format!("missing {}/", conf_dir.display()),
            });
            all_ok = false;
            fix_available = true;
        }
    }

    match Store::open() {
        Ok(store) => {
            let (sessions, _) = store.stats().unwrap_or_default();
            checks.push(DoctorCheck {
                name: "sqlite".to_string(),
                ok: true,
                message: format!("database healthy, {} events", sessions),
            });

            if !store.check_fts5() {
                checks.push(DoctorCheck {
                    name: "sqlite_fts5".to_string(),
                    ok: false,
                    message: "FTS5 missing".to_string(),
                });
                all_ok = false;
            }
            if !store.test_write() {
                checks.push(DoctorCheck {
                    name: "sqlite_write".to_string(),
                    ok: false,
                    message: "database read-only".to_string(),
                });
                all_ok = false;
            }
        }
        Err(_) => {
            checks.push(DoctorCheck {
                name: "sqlite".to_string(),
                ok: false,
                message: "database inaccessible".to_string(),
            });
            all_ok = false;
        }
    }

    let integrations = crate::agents::all_integrations();
    let mut any_agent_ok = false;
    let mut warnings = Vec::new();
    let mut agents = Vec::new();
    for agent in integrations {
        // Asked before the check, which with `--fix` would create the host's home (#1252).
        let present = agent.present();
        // Captured: stdout owes one JSON document; findings travel in `warnings` (#353).
        let mut own = Vec::new();
        let ok =
            present && crate::agents::output::capture(|| agent.doctor_check(fix_mode, &mut own)).0;
        if ok {
            any_agent_ok = true;
        }
        warnings.extend(own.iter().cloned());
        agents.push(DoctorAgent {
            id: agent.id(),
            name: agent.name(),
            tier: agent.tier().name(),
            present,
            ok,
            warnings: own,
        });
    }
    if any_agent_ok {
        checks.push(DoctorCheck {
            name: "hooks".to_string(),
            ok: true,
            message: "hooks installed".to_string(),
        });
    } else {
        checks.push(DoctorCheck {
            name: "hooks".to_string(),
            ok: false,
            message: "no agents configured".to_string(),
        });
        all_ok = false;
        fix_available = true;
    }

    let mcp_keys = plain_mcp_keys();
    let output = DoctorJson {
        version: "1".to_string(),
        healthy: all_ok,
        checks,
        fix_available,
        warnings,
        agents,
        masking: super::doctor_masking::collect(),
        dev_env: crate::guard::secret_source::dev_env_paths(),
        mcp: super::has_flag(args, "--mcp")
            .then(|| super::doctor_mcp::probe_all(crate::guard::limits::MCP_PROBE_TIMEOUT)),
        vault_backend: match crate::vault::backend() {
            crate::vault::Backend::Keychain => "keychain",
            crate::vault::Backend::File => "file",
        },
        plain_mcp_keys: mcp_keys.as_ref().ok().map(|(c, _)| c.len()),
        plain_mcp_keys_by_hand: mcp_keys.as_ref().ok().map(|(_, h)| h.len()),
    };

    println!("{}", serde_json::to_string_pretty(&output)?);
    Ok(())
}

/// Columns for the host list. `Antigravity IDE` (15) and `Handoff-first` (13)
/// are the widest; 16 left those two reading as one token.
const HOST_NAME_W: usize = 17;
const HOST_TIER_W: usize = 15;

/// One host's report: one line when nothing is wrong, plus every row that is not
/// `[OK]`; `--detail` keeps all (#426). Fixed columns, named from
/// `AgentIntegration::name()` since the heading carries escapes (#685).
/// Returns the block and how many `[OK]` rows it hid.
fn condense_agent_report(name: &str, tier: &str, report: &str, detail: bool) -> (String, usize) {
    if detail {
        // Not aligned in this mode, so left exactly as written.
        let tier_row = format!("   {:<15} {}\n", "Distill tier:", tier);
        return (format!("{report}{tier_row}"), 0);
    }

    let body: Vec<&str> = report
        .lines()
        .skip_while(|l| l.trim().is_empty())
        .skip(1)
        .collect();
    let hidden = body.iter().filter(|l| l.contains("[OK]")).count();
    let kept = body
        .iter()
        .filter(|l| !l.contains("[OK]") && !l.trim().is_empty());

    // "0 checks [OK]" reads like a failure, so no count.
    let count = if hidden == 0 {
        String::new()
    } else {
        let checks = if hidden == 1 { "check" } else { "checks" };
        format!("{:<9}{}", format!("{hidden} {checks}"), "[OK]".green())
    };

    // Padded before colouring, or escape bytes count as width.
    let padded = format!("{name:<HOST_NAME_W$}");
    let row = format!("  {}{tier:<HOST_TIER_W$}{count}", padded.cyan());
    let mut out = format!("{}\n", row.trim_end());
    // Shifted, not re-indented, so nested rows stay nested.
    for line in kept {
        out.push_str(&format!(" {line}\n"));
    }
    (out, hidden)
}

pub fn run(args: &[String]) -> anyhow::Result<()> {
    if super::wants_help(args) {
        print_help();
        return Ok(());
    }
    super::check_flags("doctor", args, FLAGS)?;

    if super::has_flag(args, "--json") {
        return run_json(args);
    }

    let fix_mode = super::has_flag(args, "--fix");
    let detail = super::has_flag(args, "--detail");

    let mut all_ok = true;
    let mut warnings: Vec<String> = Vec::new();
    println!();
    super::print_rule();
    println!(
        " {}: Installation Diagnostics",
        "Contexere Doctor".bold().cyan()
    );
    super::print_rule();

    let status = crate::guard::update::get_status();
    let version_info = match status {
        crate::guard::update::Status::Latest => {
            format!(
                "contexere v{} {}",
                env!("CARGO_PKG_VERSION"),
                "[LATEST]".green()
            )
        }
        crate::guard::update::Status::UpdateAvailable(v) => format!(
            "contexere v{} {} (Latest: {})",
            env!("CARGO_PKG_VERSION"),
            "[UPDATE]".yellow().bold(),
            v.green()
        ),
        crate::guard::update::Status::Ahead => format!(
            "contexere v{} {}",
            env!("CARGO_PKG_VERSION"),
            "[AHEAD/RC]".blue().bold()
        ),
    };

    println!("  {:<15} {}", "Binary:".bright_black(), version_info);

    // Settings on the old name are ignored since 0.9.0; listed so none is lost quietly (#1067).
    let old = crate::legacy::settings_on_old_name(std::env::vars_os());
    if !old.is_empty() {
        println!(
            "  {:<15} {} {}",
            "Settings:".bright_black(),
            old.join(", "),
            "are ignored since 0.9.0; rename them to CONTEXERE_*".bright_black()
        );
    }

    // `[LATEST]` cannot see merged but unreleased fixes (#127); this reads them
    // from the tree the binary was built from (#137).
    if unreleased_entries() > 0 {
        println!(
            "  {} {}",
            format!("[{} UNRELEASED]", unreleased_entries())
                .yellow()
                .bold(),
            "built into this binary, in no release. Cut a tag".bright_black()
        );
    }

    let conf_dir = crate::paths::config_home();
    if conf_dir.exists() {
        // A real write catches sandbox restrictions.
        let test_file = conf_dir.join(".write_test");
        match fs::write(&test_file, "ok") {
            Ok(_) => {
                let _ = fs::remove_file(&test_file);
                println!(
                    "  {:<15} {}/ {}",
                    "Config dir:".bright_black(),
                    conf_dir.display(),
                    "[OK]".green().bold()
                );
            }
            Err(_) => {
                println!(
                    "  {:<15} {}/ {}",
                    "Config dir:".bright_black(),
                    conf_dir.display(),
                    "[ERROR]".red().bold()
                );
                warnings.push(
                    format!("Cannot write to {d}/. If using Claude Code, add {d} to sandbox.filesystem.allowWrite in ~/.claude/settings.json", d = conf_dir.display()),
                );
                all_ok = false;
            }
        }
    } else if fix_mode && fs::create_dir_all(&conf_dir).is_ok() {
        println!(
            "  {:<15} {}/ {}",
            "Config dir:".bright_black(),
            conf_dir.display(),
            "[FIXED]".green().bold()
        );
    } else {
        println!(
            "  {:<15} {}/ {}",
            "Config dir:".bright_black(),
            conf_dir.display(),
            "[ERROR]".red().bold()
        );
        warnings.push(format!(
            "Config directory {}/ is missing or not writable. Run `contexere init`.",
            conf_dir.display()
        ));
        all_ok = false;
    }

    match Store::open() {
        Ok(store) => {
            let (sessions, rewinds) = store.stats().unwrap_or_default();
            // Both numbers: "records" once meant sessions (#118).
            println!(
                "  {:<15} {} ({} distillations, {} sessions) {}",
                "Database:".bright_black(),
                crate::store::sqlite::default_db_path().display(),
                store.distillation_count().to_string().yellow(),
                sessions.to_string().yellow(),
                "[OK]".green().bold()
            );

            if store.test_write() {
                println!(
                    "  {:<15} writable {}",
                    "DB Write:".bright_black(),
                    "[OK]".green().bold()
                );
            } else {
                println!(
                    "  {:<15} read-only {}",
                    "DB Write:".bright_black(),
                    "[ERROR]".red().bold()
                );
                warnings.push(
                    format!("Database is read-only. Claude Code sandbox may be blocking writes to {}. Add its directory to sandbox.filesystem.allowWrite in ~/.claude/settings.json", crate::store::sqlite::default_db_path().display()),
                );
                all_ok = false;
            }

            // Freelist pages: pruning does not shrink the file (#393). Reported always,
            // reclaimed only on request, since `VACUUM` rewrites the file.
            if let Some((pages, free)) = store.page_stats() {
                let share = 100 * free / pages.max(1);
                if share < 40 {
                    println!(
                        "  {:<15} {share}% of {pages} pages free {}",
                        "DB Space:".bright_black(),
                        "[OK]".green().bold()
                    );
                } else if fix_mode {
                    match store.vacuum() {
                        Ok(()) => {
                            let reclaimed = store.page_stats().map_or(free, |(_, f)| free - f);
                            println!(
                                "  {:<15} reclaimed {reclaimed} of {pages} pages {}",
                                "DB Space:".bright_black(),
                                "[FIXED]".green().bold()
                            );
                        }
                        Err(e) => {
                            println!(
                                "  {:<15} vacuum failed: {e} {}",
                                "DB Space:".bright_black(),
                                "[WARNING]".yellow().bold()
                            );
                            warnings.push(format!("Could not reclaim database space: {e}"));
                        }
                    }
                } else {
                    println!(
                        "  {:<15} {share}% of {pages} pages free {}",
                        "DB Space:".bright_black(),
                        "[WARNING]".yellow().bold()
                    );
                    warnings.push(
                        "Most of the database file is dead space. Run `contexere doctor --fix` to reclaim it."
                            .to_string(),
                    );
                }
            }

            if store.check_fts5() {
                println!(
                    "  {:<15} available {}",
                    "FTS5:".bright_black(),
                    "[OK]".green().bold()
                );
            } else {
                println!(
                    "  {:<15} missing {}",
                    "FTS5:".bright_black(),
                    "[WARNING]".yellow().bold()
                );
                warnings.push(
                    "SQLite FTS5 extension is not enabled. Search capabilities will be degraded."
                        .to_string(),
                );
                all_ok = false;
            }

            println!(
                "  {:<15} {} items tracked",
                "RewindStore:".bright_black(),
                rewinds.to_string().magenta()
            );

            let (_s_ts, d_ts) = store.latest_activity_timestamps().unwrap_or_default();

            // Warn when nothing was distilled in the last 10 minutes.
            if let Some(rt) = d_ts {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs();
                if now.saturating_sub(rt) > 600 {
                    println!(
                        "  {:<15} {} {} (run a noisy command to verify)",
                        "Last distill:".bright_black(),
                        format_time_ago(rt).bright_black(),
                        "[IDLE]".yellow()
                    );
                } else {
                    println!(
                        "  {:<15} {} {}",
                        "Last distill:".bright_black(),
                        format_time_ago(rt).bright_black(),
                        "[ACTIVE]".green().bold()
                    );
                }
            } else {
                println!(
                    "  {:<15} {} {}",
                    "Last distill:".bright_black(),
                    "never".bright_black(),
                    "[IDLE]".yellow()
                );
            }
        }
        Err(_) => {
            println!(
                "  {:<15} {} (missing) {}",
                "Database:".bright_black(),
                crate::store::sqlite::default_db_path().display(),
                "[ERROR]".red().bold()
            );
            println!(
                "  {:<15} unknown {}",
                "FTS5:".bright_black(),
                "[ERROR]".red().bold()
            );
            warnings.push("Database is totally inaccessible.".to_string());
            all_ok = false;
        }
    }

    println!("\n {}", "Agent Integrations:".bold().bright_white());
    let integrations = crate::agents::all_integrations();
    let mut any_agent_ok = false;
    let mut hidden_total = 0usize;
    for agent in integrations {
        // A host that is not on the machine is named, never checked or installed
        // into: `--fix` created its home, after which it counted as present (#1252).
        if !agent.present() {
            let padded = format!("{:<HOST_NAME_W$}", agent.name());
            println!(
                "  {}{}",
                padded.cyan(),
                format!("{:<HOST_TIER_W$}not installed", agent.tier().name()).bright_black()
            );
            continue;
        }
        let (ok, report) =
            crate::agents::output::capture(|| agent.doctor_check(fix_mode, &mut warnings));
        if ok {
            any_agent_ok = true;
        }
        // The tier always prints: hooks installed is not the model reading less (#351).
        let (block, hidden) =
            condense_agent_report(agent.name(), agent.tier().name(), &report, detail);
        print!("{block}");
        hidden_total += hidden;
        // Integrations are optional; "not configured" does not fail doctor.
    }
    // Once under the list, not per host (#685).
    if hidden_total > 0 && !detail {
        println!(
            "   {}",
            format!("contexere doctor --detail also prints the {hidden_total} checks that passed")
                .bright_black()
        );
    }
    // The tier legend, once, from `Tier` (#426, #685).
    for tier in [
        crate::agents::Tier::Full,
        crate::agents::Tier::HandoffFirst,
        crate::agents::Tier::McpOnly,
    ] {
        println!(
            "   {}",
            format!("{:<HOST_TIER_W$}{}", tier.name(), tier.label()).bright_black()
        );
    }

    println!("\n {}", "Credential masking:".bold().bright_white());
    for m in super::doctor_masking::collect() {
        println!(
            "  {:<15} {}",
            format!("{}:", m.host).bright_black(),
            m.line()
        );
    }

    println!("  {}", vault_line(crate::vault::backend()));
    println!("  {}", mcp_keys_line(&plain_mcp_keys()));

    for path in crate::guard::secret_source::dev_env_paths() {
        println!(
            "  {:<15} {path} (listed; printable only inside a git work tree)",
            "Dev-only env:".bright_black()
        );
    }

    if super::has_flag(args, "--mcp") {
        println!("\n {}", "MCP servers:".bold().bright_white());
        print!(
            "{}",
            super::doctor_mcp::render(&super::doctor_mcp::probe_all(
                crate::guard::limits::MCP_PROBE_TIMEOUT
            ))
        );
    }

    // The advertised tools, naming the setting that undoes the cut (#577).
    println!(
        "{}",
        mcp_tool_line(
            &crate::agents::multiagent::detect_agent_id(),
            crate::mcp::policy::override_is_on(),
        )
    );

    if !any_agent_ok {
        warnings.push(
            "No agent integrations are configured. Run `contexere init` to set up hooks + MCP for your agent."
                .to_string(),
        );
        all_ok = false;
    }

    if let Some(latest) = crate::guard::update::check() {
        crate::guard::update::print_notification(&latest);
    }

    println!("\n {}", "Status:".bold().bright_white());
    let status_msg = if all_ok {
        "ALL OK".green().bold()
    } else {
        "ATTENTION NEEDED".yellow().bold()
    };
    let status_icon = if all_ok {
        "✓".green()
    } else {
        "⚠".yellow()
    };
    println!("  {} {}", status_icon, status_msg);

    if !warnings.is_empty() {
        println!("\n {}", "Suggestions:".bold().bright_white());
        for w in warnings {
            println!("  {} {}", "•".yellow(), w);
        }
    }
    println!();
    super::print_rule();
    println!();

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::condense_agent_report;

    const REPORT: &str = "  Claude Code:\n   PreToolUse      [OK] installed\n   MCP Server:     ~/.claude.json [OK]\n";

    /// Asserts on text with escapes stripped, since colour depends on the terminal.
    fn plain(s: &str) -> String {
        let mut out = String::new();
        let mut chars = s.chars();
        while let Some(c) = chars.next() {
            if c == '\u{1b}' {
                for c in chars.by_ref() {
                    if c == 'm' {
                        break;
                    }
                }
            } else {
                out.push(c);
            }
        }
        out
    }

    #[test]
    fn collapses_a_healthy_host_to_one_line() {
        let (out, hidden) = condense_agent_report("Claude Code", "Full", REPORT, false);

        assert_eq!(
            plain(&out),
            "  Claude Code      Full           2 checks [OK]\n"
        );
        assert_eq!(hidden, 2);
    }

    /// The longest and a short name agree on columns (#685).
    #[test]
    fn every_name_puts_the_tier_at_the_same_column() {
        let short = plain(&condense_agent_report("Pi Agent", "MCP-only", REPORT, false).0);
        let long = plain(&condense_agent_report("Antigravity IDE", "MCP-only", REPORT, false).0);

        assert_eq!(
            short.find("MCP-only"),
            long.find("MCP-only"),
            "{short}{long}"
        );
        assert_eq!(
            short.find("2 checks"),
            long.find("2 checks"),
            "{short}{long}"
        );
    }

    /// Nested rows stay nested.
    #[test]
    fn a_nested_row_stays_under_the_row_it_belongs_to() {
        let report = "  Pi Agent:\n   Duplicates:     2 Contexere sources detected [WARNING]\n     • ~/a\n     • ~/b\n";

        let (out, _) = condense_agent_report("Pi Agent", "MCP-only", report, false);

        let rendered = plain(&out);
        let lines: Vec<&str> = rendered.lines().map(|l| l.trim_end()).collect();
        let indent = |l: &str| l.len() - l.trim_start().len();
        assert!(
            indent(lines[2]) > indent(lines[1]),
            "the source lost its parent: {out}"
        );
    }

    #[test]
    fn a_host_with_nothing_to_count_says_nothing() {
        let report = "  Pi Agent:\n   Config:         not configured\n";

        let (out, hidden) = condense_agent_report("Pi Agent", "MCP-only", report, false);

        assert_eq!(hidden, 0);
        assert!(!out.contains("0 check"), "{out}");
        assert!(
            plain(&out)
                .lines()
                .next()
                .unwrap()
                .trim_end()
                .ends_with("MCP-only"),
            "{out}"
        );
    }

    #[test]
    fn keeps_every_row_that_is_not_ok() {
        let report = format!("{REPORT}   Plugin:         not installed\n");

        let (out, hidden) = condense_agent_report("Claude Code", "MCP-only", &report, false);

        assert!(out.contains("Plugin:         not installed"), "{out}");
        assert_eq!(hidden, 2);
        assert!(!out.contains("--detail"), "{out}");
        assert!(!out.contains("Distill tier:"), "{out}");
    }

    #[test]
    fn detail_returns_the_whole_report() {
        let (out, hidden) = condense_agent_report("Claude Code", "Full", REPORT, true);

        assert!(out.contains("PreToolUse"), "{out}");
        assert!(out.contains("MCP Server:"), "{out}");
        assert!(out.contains("Distill tier:"), "{out}");
        assert_eq!(hidden, 0);
    }

    /// The cut is named, with its undo, on one line.
    #[test]
    fn doctor_says_how_many_tools_are_advertised_and_how_to_restore_them() {
        let line = super::mcp_tool_line("claude_code", false);
        assert_eq!(
            line,
            "  MCP tools:      2 of 25 advertised to claude_code \
             (CONTEXERE_MCP_TOOLS=all restores the rest)"
        );
    }

    /// With the override on, it is not offered as a remedy.
    #[test]
    fn doctor_reports_the_override_instead_of_offering_it() {
        let line = super::mcp_tool_line("claude_code", true);
        assert_eq!(
            line,
            "  MCP tools:      25 of 25 advertised to claude_code \
             (CONTEXERE_MCP_TOOLS=all is set)"
        );
    }

    /// Names grouped by host, each env once, counted per entry (#1094).
    #[test]
    fn mcp_keys_line_names_hosts_and_envs_only() {
        let change = |host: &str, env: &str| crate::vault::adopt::Change {
            host: host.to_string(),
            file: std::path::PathBuf::from("/x"),
            project: None,
            server: "s".to_string(),
            env: env.to_string(),
            key: String::new(),
        };
        let changes = [
            change("Claude Code", "GITHUB_TOKEN"),
            change("Claude Code", "GITHUB_TOKEN"),
            change("Codex", "API_KEY"),
        ];
        assert_eq!(
            super::mcp_keys_line(&Ok((changes.to_vec(), Vec::new()))),
            "mcp keys: 3 left as plain text in host configs \
             (Claude Code: GITHUB_TOKEN; Codex: API_KEY), run contexere vault adopt"
        );
        assert_eq!(
            super::mcp_keys_line(&Ok((Vec::new(), Vec::new()))),
            "mcp keys: none"
        );
    }

    /// Keys adopt leaves alone are still named, so doctor never says `none` over them.
    #[test]
    fn mcp_keys_line_names_what_needs_adopting_by_hand() {
        let skipped = |host: &str, server: &str| crate::vault::adopt::Skipped {
            host: host.to_string(),
            server: server.to_string(),
            reason: crate::vault::adopt::HAS_COMMENTS.to_string(),
        };
        let change = crate::vault::adopt::Change {
            host: "Claude Code".to_string(),
            file: std::path::PathBuf::from("/x"),
            project: None,
            server: "github".to_string(),
            env: "GITHUB_TOKEN".to_string(),
            key: String::new(),
        };
        assert_eq!(
            super::mcp_keys_line(&Ok((Vec::new(), vec![skipped("Zed Editor", "github")]))),
            "mcp keys: 1 needs adopting by hand (Zed Editor: github)"
        );
        assert_eq!(
            super::mcp_keys_line(&Ok((
                vec![change],
                vec![skipped("Zed Editor", "github"), skipped("VS Code", "s")]
            ))),
            "mcp keys: 1 left as plain text in host configs (Claude Code: GITHUB_TOKEN), \
             run contexere vault adopt; 2 more need adopting by hand (Zed Editor: github; VS Code: s)"
        );
    }
}
