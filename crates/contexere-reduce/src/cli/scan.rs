//! `contexere scan`: which secrets the agents already sent to the provider (#1208).

use std::path::PathBuf;

use crate::guard::config::load_config;
use crate::paths;
use crate::scan::known::no_leaky_ignores;
use crate::scan::transcripts::Agent;
use crate::scan::{ScanOptions, report, run_scan};

const FLAGS: super::Flags = &[
    (
        "--agent <name>",
        "claude, codex, gemini or all (default all)",
    ),
    ("--since <date>", "Only sessions on or after YYYY-MM-DD"),
    ("--session <file>", "Scan one transcript file"),
    (
        "--report <file>",
        "Where to write the report (default ~/.contexere/scan/<date>.md)",
    ),
    ("--json", "Machine-readable JSON output"),
];

fn usage() -> &'static str {
    "USAGE:\n  contexere scan [--agent claude|codex|gemini|all] [--since <date>] [--session <file>] [--report <file>] [--json]"
}

fn parse(args: &[String]) -> Result<ScanOptions, String> {
    super::check_flags("scan", args, FLAGS).map_err(|e| e.to_string())?;
    for f in ["--agent", "--since", "--session", "--report"] {
        // A value that is missing or is itself a flag would be taken as the value.
        if super::has_flag(args, f)
            && super::flag_value(args, f).is_none_or(|v| v.starts_with("--"))
        {
            return Err(format!("`{f}` needs a value"));
        }
    }
    let agents = match super::flag_value(args, "--agent") {
        None | Some("all") => vec![Agent::Claude, Agent::Codex, Agent::Gemini],
        Some("claude") => vec![Agent::Claude],
        Some("codex") => vec![Agent::Codex],
        Some("gemini") => vec![Agent::Gemini],
        Some(v) => return Err(format!("unknown agent `{v}`, use claude, codex or gemini")),
    };
    let since = match super::flag_value(args, "--since") {
        None => None,
        Some(v) => Some(
            chrono::NaiveDate::parse_from_str(v, "%Y-%m-%d")
                .map_err(|_| format!("`--since {v}` is not a YYYY-MM-DD date"))?,
        ),
    };
    let home = dirs::home_dir().ok_or("cannot find the home directory")?;
    Ok(ScanOptions {
        agents,
        since,
        session: super::flag_value(args, "--session").map(PathBuf::from),
        home,
        config_dir: std::env::var_os("CLAUDE_CONFIG_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from),
    })
}

pub fn run(args: &[String]) -> i32 {
    if super::wants_help(args) {
        println!(
            "\ncontexere scan: find keys your agents already sent to the provider\n\n{}",
            usage()
        );
        super::print_flags(FLAGS);
        return 0;
    }
    let opts = match parse(args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("contexere scan: {e}\n{}", usage());
            return 2;
        }
    };
    let mut cfg = load_config().scan.unwrap_or_default();
    // In memory only: one ignore list serves no-leaky and this command.
    for e in no_leaky_ignores(&opts.home) {
        if !cfg.ignore.iter().any(|x| x.fp == e.fp) {
            cfg.ignore.push(e);
        }
    }
    let result = run_scan(&opts, &cfg);
    let body = report::render_text(&result);

    let path = super::flag_value(args, "--report")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            paths::omni_home()
                .join("scan")
                .join(format!("{}.md", chrono::Local::now().format("%Y-%m-%d")))
        });
    let saved = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&path, &body));
    let code = result.exit_code();

    if super::has_flag(args, "--json") {
        println!(
            "{}",
            serde_json::to_string_pretty(&report::render_json(&result)).unwrap_or_default()
        );
    } else {
        print!("{body}");
        match saved {
            Ok(()) => println!("\nReport: {}", path.display()),
            Err(e) => eprintln!(
                "\ncontexere scan: could not write the report to {}: {e}",
                path.display()
            ),
        }
        println!(
            "{}",
            if code == 1 {
                "Exit 1: act on the findings above."
            } else {
                "Exit 0: nothing to act on."
            }
        );
    }
    code
}
