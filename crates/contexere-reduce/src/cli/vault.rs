//! `contexere vault set | rm | list | adopt` (#1094). A value goes in through a prompt or
//! stdin and never comes back out: there is no `get` and no reveal flag.

use std::io::{IsTerminal, Read};

use anyhow::{Result, bail};
use serde_json::{Value, json};

use crate::vault::{self, adopt, store};

const FLAGS: super::Flags = &[
    ("--note <text>", "What the key is for (set)"),
    ("--json", "Machine-readable JSON output (list)"),
    (
        "--plan",
        "Show what adopt would change, write nothing (adopt)",
    ),
];

const USAGE: &str = "USAGE:\n  contexere vault set <name> [--note <text>]   value from a prompt, or piped on stdin\n  contexere vault rm <name>\n  contexere vault list [--json]
  contexere vault adopt [--plan]   move literal keys in MCP configs into the vault";

const DAY: i64 = 86_400;

/// A key is a token or a small file; anything longer is a wrong pipe.
const MAX_VALUE: usize = 64 * 1024;

pub fn run(args: &[String]) -> i32 {
    if super::wants_help(args) {
        println!("\ncontexere vault: keys encrypted on this machine, never printed\n\n{USAGE}");
        super::print_flags(FLAGS);
        return 0;
    }
    let sub = args.get(2).map(String::as_str).unwrap_or_default();
    let (name, note, flag) = match parse(sub, args.get(3..).unwrap_or_default()) {
        Ok(p) => p,
        Err(e) => return usage_error(e),
    };
    let result = match (sub, name) {
        ("list", _) => list(flag),
        ("adopt", _) => adopt(flag),
        ("set" | "rm", None) => return usage_error("a key name is required"),
        ("set" | "rm", Some(n)) if !store::valid_name(n) => {
            // The name is left out: a refused name is often a pasted value.
            return usage_error(
                "invalid key name: use 1 to 64 of a-z, 0-9, '.', '_', '-', starting with a letter or digit",
            );
        }
        ("set", Some(n)) => set(n, note),
        ("rm", Some(n)) => rm(n),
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

/// The name, `--note`, and the one bool flag a subcommand knows (`--json` for
/// list, `--plan` for adopt) after the subcommand. Each flag is allowed only
/// where it means something, and at most one word is taken as the name. Errors
/// never quote an argument: `super::check_flags` names an unknown flag, and a stray
/// word or flag here is often a pasted value.
fn parse<'a>(
    sub: &str,
    rest: &'a [String],
) -> Result<(Option<&'a str>, Option<&'a str>, bool), &'static str> {
    let (mut name, mut note, mut flag) = (None, None, false);
    let mut words = rest.iter().map(String::as_str);
    while let Some(arg) = words.next() {
        match (sub, super::flag_name(arg)) {
            ("set", "--note") => {
                let value = match arg.split_once('=') {
                    Some((_, v)) => Some(v),
                    None => words.next(),
                };
                note = Some(
                    value
                        .filter(|v| !v.starts_with("--"))
                        .ok_or("`--note` needs a value")?,
                );
            }
            ("list", "--json") | ("adopt", "--plan") => flag = true,
            (_, flag) if flag.starts_with('-') => {
                return Err("unknown flag, run `contexere vault --help` for the accepted flags");
            }
            ("set" | "rm", _) if name.is_none() => name = Some(arg),
            _ => return Err("unexpected argument; the value is never given on the command line"),
        }
    }
    Ok((name, note, flag))
}

/// Names only: servers, env names and key names, never a value. The vault is
/// unlocked at most once: for reuse when it already holds keys, else only when
/// there is something to store.
fn adopt(dry: bool) -> Result<()> {
    let identity = match (store::list()?.is_empty(), dry) {
        (true, _) => None,
        // A plan must not create an identity, and a locked vault only loses reuse.
        (false, true) => vault::load().ok().map(|(id, _)| id),
        (false, false) => Some(vault::load_or_create()?.0),
    };
    let (changes, skipped) = adopt::plan(identity.as_ref())?;
    if changes.is_empty() && skipped.is_empty() {
        println!("Nothing to adopt: no MCP config holds a literal key.");
        return Ok(());
    }
    print!("{}", render_adopt(&changes, &skipped, dry));
    if !dry && !changes.is_empty() {
        let identity = match identity {
            Some(id) => id,
            None => vault::load_or_create()?.0,
        };
        adopt::apply(&changes, &identity)?;
        println!(
            "Done. Encrypted backups of the old files are in {}",
            crate::paths::config_home().join("backups").display()
        );
    }
    Ok(())
}

fn render_adopt(changes: &[adopt::Change], skipped: &[adopt::Skipped], dry: bool) -> String {
    let mut out = String::new();
    if !changes.is_empty() {
        out.push_str("Quit every running agent first: a host left running can write its old config back.\n\n");
        out.push_str(if dry {
            "adopt would change:\n"
        } else {
            "Adopting:\n"
        });
    }
    let mut last: Option<(&str, &std::path::Path)> = None;
    for c in changes {
        if last != Some((c.host.as_str(), c.file.as_path())) {
            out.push_str(&format!("  {} ({})\n", c.host, c.file.display()));
            last = Some((c.host.as_str(), c.file.as_path()));
        }
        let place = c
            .project
            .as_deref()
            .map(|p| format!(" in {p}"))
            .unwrap_or_default();
        out.push_str(&format!(
            "    {}{place}: {} -> vault:{}\n",
            c.server, c.env, c.key
        ));
    }
    if !skipped.is_empty() {
        out.push_str("Left as is:\n");
        for s in skipped {
            let server = if s.server.is_empty() {
                String::new()
            } else {
                format!(" {}", s.server)
            };
            out.push_str(&format!("  {}{server}: {}\n", s.host, s.reason));
        }
    }
    out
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
        std::io::stdin()
            .take(MAX_VALUE as u64 + 1)
            .read_to_string(&mut text)?;
        if text.len() > MAX_VALUE {
            bail!("value is longer than 64 KiB, nothing stored");
        }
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

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn parse_takes_one_name_and_only_the_flags_each_command_knows() {
        let ok = |sub: &str, w: &[&str]| {
            let a = args(w);
            parse(sub, &a).map(|(n, t, j)| (n.map(String::from), t.map(String::from), j))
        };
        let own = |n: &str| Some(n.to_string());
        assert_eq!(
            ok("set", &["gh", "--note", "x"]),
            Ok((own("gh"), own("x"), false))
        );
        assert_eq!(
            ok("set", &["gh", "--note=x"]),
            Ok((own("gh"), own("x"), false))
        );
        assert_eq!(ok("list", &["--json"]), Ok((None, None, true)));
        assert!(ok("set", &["gh", "--note"]).is_err());
        assert!(ok("set", &["gh", "--note", "--json"]).is_err());
        assert!(ok("set", &["gh", "extra"]).is_err());
        assert!(ok("rm", &["gh", "--note", "x"]).is_err());
        assert!(ok("list", &["foo"]).is_err());
        assert!(ok("list", &["--note=x"]).is_err());
        assert_eq!(ok("adopt", &["--plan"]), Ok((None, None, true)));
        assert_eq!(ok("adopt", &[]), Ok((None, None, false)));
        assert!(ok("adopt", &["--json"]).is_err());
        assert!(ok("adopt", &["github"]).is_err());
    }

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
