//! `contexere scan`: which secrets the agents already sent to the provider (#1208).

use std::path::PathBuf;

use crate::guard::config::{OmniConfig, ScanConfig};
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
    let session = super::flag_value(args, "--session").map(PathBuf::from);
    if let Some(p) = &session
        && let Err(e) =
            std::fs::File::open(p).and_then(|mut f| std::io::Read::read(&mut f, &mut [0u8; 1]))
    {
        return Err(format!("`--session {}` cannot be read: {e}", p.display()));
    }
    Ok(ScanOptions {
        agents,
        since,
        session,
        home,
        config_dir: std::env::var_os("CLAUDE_CONFIG_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from),
    })
}

/// Unlike the hooks' `load_config`, a broken file is an error: silent defaults would drop the ignores.
fn scan_config_at(path: &std::path::Path) -> Result<ScanConfig, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(ScanConfig::default()),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    let cfg: OmniConfig =
        toml::from_str(&text).map_err(|e| format!("{} is not valid TOML: {e}", path.display()))?;
    match cfg.scan {
        None => Ok(ScanConfig::default()),
        Some(v) => ScanConfig::from_value(v)
            .map_err(|e| format!("the [scan] section of config.toml is invalid: {e}")),
    }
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
    let mut cfg = match scan_config_at(&paths::omni_home().join("config.toml")) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("contexere scan: {e}");
            return 2;
        }
    };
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
    if let Err(e) = &saved {
        eprintln!(
            "contexere scan: could not write the report to {}: {e}",
            path.display()
        );
    }
    let code = result.exit_code();

    if super::has_flag(args, "--json") {
        let mut doc = report::render_json(&result);
        doc["report"] = serde_json::json!(saved.is_ok().then(|| path.display().to_string()));
        println!("{}", serde_json::to_string_pretty(&doc).unwrap_or_default());
    } else {
        print!("{body}");
        if saved.is_ok() {
            println!("\nReport: {}", path.display());
        }
        let unchecked = result.unchecked();
        println!(
            "{}",
            if code == 1 {
                "Exit 1: act on the findings above.".to_string()
            } else if unchecked.is_empty() {
                "Exit 0: nothing to act on.".to_string()
            } else {
                format!(
                    "Exit 0: nothing found, but {} could not be read and was not checked.",
                    unchecked.join(", ")
                )
            }
        );
    }
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broken_config_is_an_error_and_missing_is_default() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.toml");
        assert!(scan_config_at(&p).unwrap().ignore.is_empty());
        std::fs::write(&p, "[scan\nignore = [").unwrap();
        assert!(scan_config_at(&p).is_err());
        std::fs::write(&p, "[scan]\nknown_sources = [\"~/x\"]\n").unwrap();
        assert_eq!(scan_config_at(&p).unwrap().known_sources, ["~/x"]);
    }
}
