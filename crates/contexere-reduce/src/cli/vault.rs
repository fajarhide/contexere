//! `contexere vault set | rm | list` (#1094). A value goes in through a prompt or
//! stdin and never comes back out: there is no `get` and no reveal flag.

use std::io::{IsTerminal, Read};

use anyhow::{Result, bail};
use serde_json::{Value, json};

use crate::vault::{self, store};

const FLAGS: super::Flags = &[
    ("--note <text>", "What the key is for (set)"),
    ("--json", "Machine-readable JSON output (list)"),
];

const USAGE: &str = "USAGE:\n  contexere vault set <name> [--note <text>]   value from a prompt, or piped on stdin\n  contexere vault rm <name>\n  contexere vault list [--json]";

const DAY: i64 = 86_400;

pub fn run(args: &[String]) -> i32 {
    if super::wants_help(args) {
        println!("\ncontexere vault: keys encrypted on this machine, never printed\n\n{USAGE}");
        super::print_flags(FLAGS);
        return 0;
    }
    if let Err(e) = super::check_flags("vault", args, FLAGS) {
        return usage_error(&e.to_string());
    }
    if super::has_flag(args, "--note")
        && super::flag_value(args, "--note").is_none_or(|v| v.starts_with("--"))
    {
        return usage_error("`--note` needs a value");
    }
    let sub = args.get(2).map(String::as_str);
    // The name comes right after the subcommand, as USAGE shows; flags follow it.
    let name = args
        .get(3)
        .map(String::as_str)
        .filter(|a| !a.starts_with('-'));
    let result = match (sub, name) {
        (Some("list"), _) => list(super::has_flag(args, "--json")),
        (Some("set" | "rm"), None) => return usage_error("a key name is required"),
        (Some("set" | "rm"), Some(n)) if !store::valid_name(n) => {
            // The name is left out: a refused name is often a pasted value.
            return usage_error(
                "invalid key name: use 1 to 64 of a-z, 0-9, '.', '_', '-', starting with a letter or digit",
            );
        }
        (Some("set"), Some(n)) => set(n, super::flag_value(args, "--note")),
        (Some("rm"), Some(n)) => rm(n),
        _ => return usage_error("unknown subcommand"),
    };
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("contexere vault: {e}");
            1
        }
    }
}

fn usage_error(msg: &str) -> i32 {
    eprintln!("contexere vault: {msg}\n{USAGE}");
    2
}

fn set(name: &str, note: Option<&str>) -> Result<()> {
    let value = if std::io::stdin().is_terminal() {
        dialoguer::Password::new()
            .with_prompt(format!("Value for {name}"))
            .allow_empty_password(true)
            .interact()?
    } else {
        let mut text = String::new();
        std::io::stdin().read_to_string(&mut text)?;
        trim_one_newline(text)
    };
    if value.is_empty() {
        bail!("empty value, nothing stored");
    }
    store::set(name, &value, note, &[])?;
    println!("stored {name}");
    Ok(())
}

/// `echo` adds one newline; a value may itself end in whitespace, so only that one goes.
fn trim_one_newline(mut text: String) -> String {
    if let Some(t) = text.strip_suffix('\n') {
        text.truncate(t.strip_suffix('\r').unwrap_or(t).len());
    }
    text
}

fn rm(name: &str) -> Result<()> {
    if !store::rm(name)? {
        bail!("no key named {name}");
    }
    println!("removed {name}");
    Ok(())
}

fn list(as_json: bool) -> Result<()> {
    let doc = list_doc(now())?;
    if as_json {
        println!("{}", serde_json::to_string_pretty(&doc)?);
        return Ok(());
    }
    let keys = doc["keys"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if keys.is_empty() {
        println!("No keys in the vault. Add one with `contexere vault set <name>`.");
        return Ok(());
    }
    println!("{:<24} {:<20} {:<17} NOTE", "NAME", "USED BY", "LAST USED");
    for k in keys {
        let used_by = k["used_by"]
            .as_array()
            .map(|v| {
                v.iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(",")
            })
            .unwrap_or_default();
        let last = k["last_use"]["at"]
            .as_i64()
            .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
            .map(|t| {
                t.with_timezone(&chrono::Local)
                    .format("%Y-%m-%d %H:%M")
                    .to_string()
            })
            .unwrap_or_else(|| "never".to_string());
        println!(
            "{:<24} {:<20} {:<17} {}",
            k["name"].as_str().unwrap_or_default(),
            used_by,
            last,
            k["note"].as_str().unwrap_or_default()
        );
    }
    Ok(())
}

/// The document the desktop app reads (`apps/desktop/fixtures/*/vault-list.json`).
/// Names, notes and use times only: no value is ever decrypted here.
fn list_doc(now: i64) -> Result<Value> {
    let here = hostname().unwrap_or_else(|| "this machine".to_string());
    let rows = store::list()?;
    // Once per list, and never `load_or_create`: listing must not make an identity.
    let unlocked = !rows.is_empty() && vault::load().is_ok();
    let keys: Vec<Value> = rows
        .into_iter()
        .map(|row| {
            let all = store::uses(&row.name);
            let uses_7d = all.iter().filter(|(at, _)| *at >= now - 7 * DAY).count();
            let uses: Vec<Value> = all
                .iter()
                .take(20)
                .map(|(at, program)| {
                    json!({
                        "at": at,
                        "agent": {"id": "run", "name": program},
                        "machine": here,
                        "how": "run",
                    })
                })
                .collect();
            json!({
                "name": row.name,
                "note": row.note,
                "used_by": row.used_by,
                "set_at": row.set_at,
                "unlocked": {here.as_str(): unlocked},
                "last_use": uses.first().cloned().unwrap_or(Value::Null),
                "uses_7d": uses_7d,
                "uses": uses,
                "seen": [],
            })
        })
        .collect();
    let (held_30d, last_held) = refusals_since(now - 30 * DAY);
    Ok(json!({
        "version": "1",
        "here": here,
        "keys": keys,
        "guard": {
            "held_30d": held_30d,
            "sessions_30d": sessions_since(now - 30 * DAY),
            "last_held": last_held.map(|(at, what)| json!({"at": at, "what": what})),
        },
    }))
}

/// Refusal rows in `audit.jsonl` at or after `since`, and the newest one.
/// shortcut: reads the live file only, not its rotations; read those if 10 MB of
/// refusals ever fits inside 30 days.
fn refusals_since(since: i64) -> (usize, Option<(i64, String)>) {
    let text = std::fs::read_to_string(crate::guard::audit::path()).unwrap_or_default();
    let mut held = 0;
    let mut last: Option<(i64, String)> = None;
    for row in text
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
    {
        let at = row["time"]
            .as_str()
            .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
            .map(|t| t.timestamp());
        let Some(at) = at.filter(|at| *at >= since) else {
            continue;
        };
        if row["result"] != "refused" {
            continue;
        }
        held += 1;
        if last.as_ref().is_none_or(|(t, _)| at >= *t) {
            last = Some((at, row["source"].as_str().unwrap_or_default().to_string()));
        }
    }
    (held, last)
}

/// The session count `contexere stats` shows, over the window. 0 without a
/// database; opening one that is not there would create it.
fn sessions_since(since: i64) -> u64 {
    if !crate::store::sqlite::default_db_path().exists() {
        return 0;
    }
    crate::store::sqlite::Store::open()
        .map(|s| s.session_lifetime(since).0)
        .unwrap_or(0)
}

#[cfg(unix)]
fn hostname() -> Option<String> {
    let mut buf = [0u8; 256];
    // SAFETY: the buffer is valid for its full length, which is what we pass.
    let rc = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) };
    if rc != 0 {
        return None;
    }
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    let name = String::from_utf8_lossy(&buf[..end]).trim().to_string();
    (!name.is_empty()).then_some(name)
}

#[cfg(not(unix))]
fn hostname() -> Option<String> {
    std::env::var("COMPUTERNAME").ok().filter(|s| !s.is_empty())
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trims_exactly_one_trailing_newline() {
        let t = |s: &str| trim_one_newline(s.to_string());
        assert_eq!(t("abc"), "abc");
        assert_eq!(t("abc\n"), "abc");
        assert_eq!(t("abc\r\n"), "abc");
        assert_eq!(t("abc\n\n"), "abc\n");
        assert_eq!(t("abc \n"), "abc ");
        assert_eq!(t("abc\r"), "abc\r");
    }
}
