// The modules live in crates/contexere-reduce since #948; this binary is a thin
// dispatcher over that library, compiled once instead of twice.
use contexere::{cli, hooks, legacy, mcp};

use colored::*;
use std::env;
use std::io::{self, IsTerminal};
use std::sync::{Arc, Mutex};

use contexere::pipeline::SessionState;
use contexere::store::sqlite::Store;

#[derive(Debug, PartialEq)]
enum Mode {
    PostHook,
    Mcp,
    SessionStart,
    PreCompact,
    PreHook,
    Upkeep,
    Cli,
}

/// The hidden hook flags. Everything else is dispatched by name, parsed once
/// in its own module (#506). First argument only, where every host puts them:
/// later on, `init --mcp` or `exec cmd --upkeep` belongs to the subcommand (#1194).
fn detect_mode(args: &[String]) -> Mode {
    match args.get(1).map(String::as_str) {
        Some("--hook" | "--post-hook") => Mode::PostHook,
        Some("--mcp") => Mode::Mcp,
        Some("--session-start" | "--before-agent-start") => Mode::SessionStart,
        Some("--pre-compact") => Mode::PreCompact,
        Some("--pre-hook") => Mode::PreHook,
        Some("--upkeep") => Mode::Upkeep,
        _ => Mode::Cli,
    }
}

fn detect_pipe_command() -> Option<String> {
    env::var("CONTEXERE_CMD")
        .ok()
        .or_else(|| env::var("CMD").ok())
}

const SESSION_RETENTION_DAYS: u32 = 30;

/// Hands a due prune to a detached `--upkeep` process, so no hook waits on it:
/// hosts wait for the hook process to exit, and a thread dies with it (#1004).
fn prune_if_due(store: &Store) {
    if !store.prune_due() {
        return;
    }
    if let Ok(exe) = env::current_exe() {
        let mut cmd = std::process::Command::new(exe);
        cmd.arg("--upkeep")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        // CREATE_NO_WINDOW: a hook run without a console would otherwise open one.
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000);
        let _ = cmd.spawn();
    }
}

fn init_globals() -> (Option<Arc<Store>>, Option<Arc<Mutex<SessionState>>>) {
    match Store::open() {
        Ok(store) => {
            // This project's session for this agent, never the newest of any (#1005).
            let cwd = env::current_dir()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|_| ".".to_string());
            let session = contexere::agents::multiagent::session_for_project(&store, &cwd);
            let store_arc = Arc::new(store);
            let session_arc = Arc::new(Mutex::new(session));
            (Some(store_arc), Some(session_arc))
        }
        Err(_) => (None, None),
    }
}

/// The only command list: `omni help`, bare `omni` and `--help` all render it
/// (#152). `lists_every_subcommand` keeps it complete.
const COMMANDS: &[(&str, &str, &str)] = &[
    (
        "SET UP",
        "init",
        "Install Contexere into your agent (hooks + MCP)",
    ),
    (
        "SET UP",
        "doctor",
        "Check the install is healthy, and fix what isn't",
    ),
    (
        "SET UP",
        "scan",
        "Find keys your agents already sent to the provider",
    ),
    (
        "SET UP",
        "vault",
        "Keep keys encrypted on this machine: set, rm, list, adopt",
    ),
    (
        "SET UP",
        "run",
        "Start a program with vault keys in its environment only",
    ),
    (
        "SET UP",
        "carry",
        "List the MCP servers your agents use, without secrets",
    ),
    (
        "SET UP",
        "skills",
        "Show which agents' skill copies drifted from your source folder",
    ),
    (
        "SET UP",
        "update",
        "Upgrade Contexere to the latest release",
    ),
    (
        "SET UP",
        "reset",
        "Uninstall cleanly, keeping a backup of your config",
    ),
    (
        "SEE WHAT IT SAVED",
        "stats",
        "How many tokens Contexere cut, and from which commands",
    ),
    (
        "SEE WHAT IT SAVED",
        "retrieve",
        "Print the content a marker archived, by its handle",
    ),
    (
        "SEE WHAT IT SAVED",
        "dashboard",
        "The same numbers in a browser, on 127.0.0.1",
    ),
    (
        "SEE WHAT IT SAVED",
        "app",
        "Open the desktop app (Apple silicon Macs)",
    ),
    (
        "SEE WHAT IT SAVED",
        "diff",
        "The last command's output, before vs after",
    ),
    (
        "SEE WHAT IT SAVED",
        "session",
        "What this session has spent, and on what",
    ),
    (
        "TUNE IT",
        "exec",
        "Run one command through Contexere, to see what it would do",
    ),
    ("TUNE IT", "query", "Search past distillations (OmniQL)"),
    ("TUNE IT", "patterns", "Errors that keep coming back"),
    (
        "TUNE IT",
        "context",
        "Which files import this one, and which it imports",
    ),
    ("MEMORY", "remember", "Save a fact for future sessions"),
    ("MEMORY", "engram", "Digests of finished subtasks"),
    (
        "MEMORY",
        "goal",
        "Pin a north-star goal so scoring favours it",
    ),
    ("MEMORY", "version", "Version and environment details"),
];

/// The order groups render in. A group not listed here would silently vanish
/// from help, so `lists_every_subcommand` rejects one.
const GROUPS: &[&str] = &["SET UP", "SEE WHAT IT SAVED", "TUNE IT", "MEMORY"];

fn print_help() {
    let version = env!("CARGO_PKG_VERSION");

    println!(
        "\n{} {}: Less noise. More signal. Right signal.",
        "contexere".bold().cyan(),
        version.bright_black()
    );

    println!("\n{}", "USAGE:".bold().bright_white());
    println!(
        "  contexere {} {}",
        "<COMMAND>".cyan(),
        "[FLAGS]".bright_black()
    );
    println!(
        "  {} | contexere  {}",
        "cmd".bright_black(),
        "# distill any command's output".bright_black()
    );

    let width = COMMANDS.iter().map(|(_, n, _)| n.len()).max().unwrap_or(0);
    for group in GROUPS {
        println!("\n{}", format!("{group}:").bold().bright_white());
        for (_, name, payoff) in COMMANDS.iter().filter(|(g, _, _)| g == group) {
            println!("  {} {}", format!("{name:<width$}").cyan(), payoff);
        }
    }

    println!("\n{}", "EXAMPLES:".bold().bright_white());
    println!(
        "  contexere stats       {}",
        "# what did Contexere save me?".bright_black()
    );
    println!(
        "  contexere stats -d    {}",
        "# ...just today".bright_black()
    );
    println!(
        "  contexere init        {}",
        "# set up your agent (interactive)".bright_black()
    );
    println!(
        "  ls -R | contexere     {}",
        "# distill a long output by hand".bright_black()
    );
    println!(
        "\n  {}",
        "contexere <command> --help for that command's flags".bright_black()
    );
    println!();

    if let Some(latest) = contexere::guard::update::check() {
        contexere::guard::update::print_notification(&latest);
    }
}

/// Restore the default `SIGPIPE` disposition so `omni ... | head` exits quietly
/// instead of panicking on `EPIPE` (#155). Done once here because every writer
/// hits it.
#[cfg(unix)]
fn restore_default_sigpipe() {
    // SAFETY: before any thread is spawned, and it restores the OS default.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
}

#[cfg(not(unix))]
fn restore_default_sigpipe() {}

fn main() {
    restore_default_sigpipe();

    let args: Vec<String> = env::args().collect();
    if let Some(argv0) = args.first()
        && let Some(notice) =
            legacy::old_name_notice(std::path::Path::new(argv0), io::stderr().is_terminal())
    {
        eprintln!("{}", notice.bright_black());
    }

    if args.len() == 1 && !io::stdin().is_terminal() {
        let store_arc = Store::open().map(Arc::new).ok();
        let session_arc = store_arc.as_ref().map(|s| {
            let session = s.find_latest_session().unwrap_or_else(SessionState::new);
            Arc::new(Mutex::new(session))
        });
        let cmd_name = detect_pipe_command();
        if let Err(e) = hooks::pipe::run(store_arc, session_arc, cmd_name.as_deref()) {
            eprintln!("[contexere] Pipe engine error: {}", e);
            std::process::exit(1);
        }
        return;
    }

    // Intercepted before dispatch so every help route renders the same text
    // (#152). `len() == 2`: a subcommand's own `--help` is left alone.
    if args.len() == 2 && matches!(args[1].as_str(), "--help" | "-h" | "help") {
        print_help();
        return;
    }

    // Answered here: routed into `cli::version`, the flag was rejected as
    // unknown (#506).
    if args.len() == 2 && matches!(args[1].as_str(), "--version" | "-v") {
        println!("contexere {}", env!("CARGO_PKG_VERSION"));
        return;
    }

    let mode = detect_mode(&args);

    match mode {
        Mode::PostHook => {
            let (store, session) = init_globals();
            if let (Some(s), Some(ss)) = (store, session) {
                let _ = hooks::dispatcher::run(Arc::clone(&s), ss);
                prune_if_due(&s);
            }
        }

        Mode::PreHook => {
            // No `init_globals()`: the pre-hook keeps no state, and opening SQLite here
            // spent the hook's time budget on every Bash call (#270, #1216).
            if let Err(e) = hooks::pre_tool::run() {
                eprintln!("[contexere] Pre-Hook error: {}", e);
                std::process::exit(1);
            }
        }

        Mode::SessionStart => {
            let (store, session) = init_globals();
            if let (Some(s), Some(ss)) = (store, session) {
                let _ = hooks::dispatcher::run(Arc::clone(&s), ss);
                prune_if_due(&s);
            }
        }

        Mode::PreCompact => {
            let (store, session) = init_globals();
            if let (Some(s), Some(ss)) = (store, session) {
                let _ = hooks::dispatcher::run(s, ss);
            }
        }

        Mode::Upkeep => {
            if let Ok(store) = Store::open() {
                store.prune_if_due(SESSION_RETENTION_DAYS);
            }
        }

        Mode::Mcp => {
            let (store, session) = init_globals();
            if let (Some(s), Some(ss)) = (store, session) {
                // The server outlives the prune, so a thread is enough here.
                let upkeep = Arc::clone(&s);
                std::thread::spawn(move || upkeep.prune_if_due(SESSION_RETENTION_DAYS));
                let rt = tokio::runtime::Runtime::new().unwrap();
                if let Err(e) = rt.block_on(async { mcp::server::run(s, ss).await }) {
                    eprintln!("[contexere] MCP Server error: {}", e);
                }
            } else {
                eprintln!("[contexere] Failed to open SQLite store for MCP.");
            }
        }

        Mode::Cli => {
            // A person asking what it did gets one line, not a help page (#769).
            if args.len() == 1 && cli::stats::print_glance() {
                return;
            }
            let cmd_name = args.get(1).map(|s| s.as_str()).unwrap_or("help");
            match cmd_name {
                "version" | "-v" | "--version" => cli::version::run_version(&args),
                "help" | "-h" | "--help" => print_help(),
                "diff" => {
                    if let Err(e) = cli::diff::run_diff(&args) {
                        eprintln!("[contexere] Diff error: {}", e);
                        std::process::exit(1);
                    }
                }
                "init" => {
                    // Not `let _ =`: a rejected flag has to reach the user, or a
                    // typo installs nothing and exits 0 (#151).
                    if let Err(e) = cli::init::run_init(&args) {
                        eprintln!("[contexere] Init error: {}", e);
                        std::process::exit(1);
                    }
                }
                "reset" => {
                    if let Err(e) = cli::reset::handle_reset() {
                        eprintln!("[contexere] Reset error: {}", e);
                        std::process::exit(1);
                    }
                }
                "stats" => match Store::open() {
                    Ok(store) => {
                        if let Err(e) = cli::stats::run(&args, &store) {
                            eprintln!("[contexere] Stats error: {}", e);
                            std::process::exit(1);
                        }
                    }
                    Err(e) => {
                        eprintln!("[contexere] Cannot open database for stats: {}", e);
                        std::process::exit(1);
                    }
                },
                "session" | "sessions" => match Store::open() {
                    Ok(store) => {
                        let store_arc = Arc::new(store);
                        if let Err(e) = cli::session::run_session(&args, store_arc) {
                            eprintln!("[contexere] Session error: {}", e);
                            std::process::exit(1);
                        }
                    }
                    Err(e) => {
                        eprintln!("[contexere] Cannot open database for session: {}", e);
                        std::process::exit(1);
                    }
                },
                "engram" | "engrams" => match Store::open() {
                    Ok(store) => {
                        let store_arc = Arc::new(store);
                        if let Err(e) = cli::engram::run_engram(&args, store_arc) {
                            eprintln!("[contexere] Engram error: {}", e);
                            std::process::exit(1);
                        }
                    }
                    Err(e) => {
                        eprintln!("[contexere] Cannot open database for engrams: {}", e);
                        std::process::exit(1);
                    }
                },
                "query" => match Store::open() {
                    Ok(store) => {
                        if let Err(e) = cli::query::run_query(&args, &store) {
                            eprintln!("[contexere] Query error: {}", e);
                            std::process::exit(1);
                        }
                    }
                    Err(e) => {
                        eprintln!("[contexere] Cannot open database for query: {}", e);
                        std::process::exit(1);
                    }
                },
                "retrieve" => match Store::open() {
                    Ok(store) => {
                        if let Err(e) = cli::retrieve::run(&args, &store) {
                            eprintln!("[contexere] {}", e);
                            std::process::exit(1);
                        }
                    }
                    Err(e) => {
                        eprintln!("[contexere] DB error: {}", e);
                        std::process::exit(1);
                    }
                },
                "dashboard" => match Store::open() {
                    Ok(store) => {
                        if let Err(e) = cli::dashboard::run(&args, &store) {
                            eprintln!("[contexere] Dashboard error: {}", e);
                            std::process::exit(1);
                        }
                    }
                    Err(e) => {
                        eprintln!("[contexere] DB error: {}", e);
                        std::process::exit(1);
                    }
                },
                "context" => {
                    // Best effort: the session only decides the "hot in session" line.
                    let session = Store::open().ok().and_then(|s| s.find_latest_session());
                    if let Err(e) = cli::context::run_context(&args, session.as_ref()) {
                        eprintln!("[contexere] Context error: {}", e);
                        std::process::exit(1);
                    }
                }
                "patterns" => match Store::open() {
                    Ok(store) => {
                        if let Err(e) = cli::patterns::run_patterns(&args, &store) {
                            eprintln!("[contexere] Patterns error: {}", e);
                            std::process::exit(1);
                        }
                    }
                    Err(e) => {
                        eprintln!("[contexere] Cannot open database for patterns: {}", e);
                        std::process::exit(1);
                    }
                },
                "exec" => {
                    let store_arc = Store::open().map(Arc::new).ok();
                    let session_arc = store_arc.as_ref().map(|s| {
                        let session = s.find_latest_session().unwrap_or_else(SessionState::new);
                        Arc::new(Mutex::new(session))
                    });
                    if let Err(e) = cli::exec::run_exec(&args, store_arc, session_arc) {
                        eprintln!("[contexere] Exec error: {}", e);
                        std::process::exit(1);
                    }
                }
                // `extra` is argv after the subcommand name.
                "remember" => match Store::open() {
                    Ok(store) => {
                        if let Err(e) = cli::remember::run(&args[2..], Arc::new(store)) {
                            eprintln!("[contexere] Remember error: {}", e);
                            std::process::exit(1);
                        }
                    }
                    Err(e) => {
                        eprintln!("[contexere] Cannot open database for remember: {}", e);
                        std::process::exit(1);
                    }
                },
                "goal" => match Store::open() {
                    Ok(store) => {
                        if let Err(e) = cli::goal::run(&args[2..], &store) {
                            eprintln!("[contexere] Goal error: {}", e);
                            std::process::exit(1);
                        }
                    }
                    Err(e) => {
                        eprintln!("[contexere] Cannot open database for goal: {}", e);
                        std::process::exit(1);
                    }
                },
                "carry" => {
                    if let Err(e) = cli::carry::run(&args) {
                        eprintln!("[contexere] Carry error: {}", e);
                        std::process::exit(1);
                    }
                }
                "scan" => std::process::exit(cli::scan::run(&args)),
                "vault" => std::process::exit(cli::vault::run(&args)),
                "run" => std::process::exit(cli::run::run(&args)),
                "skills" => std::process::exit(cli::skills::run(&args)),
                "app" => {
                    if let Err(e) = cli::app::run(&args) {
                        eprintln!("[contexere] App error: {}", e);
                        std::process::exit(1);
                    }
                }
                "doctor" => {
                    if let Err(e) = cli::doctor::run(&args) {
                        eprintln!("[contexere] Doctor error: {}", e);
                        std::process::exit(1);
                    }
                }
                "update" => {
                    if let Err(e) = cli::update::run(&args) {
                        eprintln!("[contexere] Update error: {}", e);
                        std::process::exit(1);
                    }
                }
                unknown => {
                    eprintln!(
                        "contexere: unknown command '{}'\nRun 'contexere help' for usage.",
                        unknown
                    );
                    std::process::exit(1);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A hook flag selects a mode only as the first argument (#1194).
    #[test]
    fn selects_hook_mode_only_in_first_position() {
        let argv = |a: &[&str]| -> Vec<String> {
            std::iter::once("contexere")
                .chain(a.iter().copied())
                .map(String::from)
                .collect()
        };
        assert_eq!(detect_mode(&argv(&["--mcp"])), Mode::Mcp);
        assert_eq!(detect_mode(&argv(&["--post-hook"])), Mode::PostHook);
        assert_eq!(detect_mode(&argv(&["--upkeep"])), Mode::Upkeep);
        for later in [
            &["init", "--mcp"][..],
            &["exec", "echo", "hello", "--upkeep"],
            &["exec", "grep", "--", "--post-hook", "f"],
        ] {
            assert_eq!(detect_mode(&argv(later)), Mode::Cli, "{later:?}");
        }
    }

    /// Nothing may be advertised under a heading the renderer does not print.
    /// `hook_e2e::every_advertised_command_routes` proves each name routes.
    #[test]
    fn every_listed_command_sits_in_a_group_that_renders() {
        for (group, name, _) in COMMANDS {
            assert!(
                GROUPS.contains(group),
                "`{name}` is in group `{group}`, which GROUPS does not render"
            );
        }
    }
}
