//! `contexere run (--env NAME=vault:<key>)+ -- <command> [args...]` (#1094): start a
//! program with vault keys in its environment and nowhere else.
//!
//! Nothing goes to stdout: an MCP host reads the child's stdout as its stdio
//! channel. Errors never quote an argument, since a raw value is easily pasted
//! into `--env` by mistake. Key and program names are validated or not secret.

use std::collections::BTreeSet;
use std::process::Command;

use crate::vault::store;

const USAGE: &str =
    "USAGE:\n  contexere run --env NAME=vault:<key> [--env ...] -- <command> [args...]";

pub fn run(args: &[String]) -> i32 {
    if args
        .get(2)
        .is_some_and(|a| matches!(a.as_str(), "--help" | "-h" | "help"))
    {
        eprintln!(
            "\ncontexere run: start a program with vault keys in its environment only\n\n{USAGE}"
        );
        return 0;
    }
    let (envs, command) = match parse(args.get(2..).unwrap_or_default()) {
        Ok(p) => p,
        Err(msg) => {
            eprintln!("contexere run: {msg}\n{USAGE}");
            return 2;
        }
    };

    // Every key is decrypted before anything starts: a run fails whole or not at all.
    let keys: Vec<&str> = envs.iter().map(|(_, key)| *key).collect();
    let values = match store::get_all(&keys) {
        Ok(values) => values,
        Err(e) => {
            eprintln!("contexere run: {e}");
            return 1;
        }
    };
    let pairs = envs.iter().map(|(name, _)| *name).zip(values);

    let program = &command[0];
    let file_name = std::path::Path::new(program)
        .file_name()
        .map_or_else(|| program.clone(), |f| f.to_string_lossy().into_owned());
    // Recorded before exec, so a program that then fails to start (127) still counts.
    for key in keys.into_iter().collect::<BTreeSet<_>>() {
        store::record_use(key, &file_name);
    }

    let mut cmd = Command::new(program);
    cmd.args(&command[1..]).envs(pairs);
    spawn(cmd, program)
}

#[cfg(unix)]
fn spawn(mut cmd: Command, program: &str) -> i32 {
    use std::os::unix::process::CommandExt;
    let e = cmd.exec();
    eprintln!("contexere run: cannot start {program}: {e}");
    127
}

#[cfg(not(unix))]
fn spawn(mut cmd: Command, program: &str) -> i32 {
    match cmd.status() {
        Ok(status) => status.code().unwrap_or(1),
        Err(e) => {
            eprintln!("contexere run: cannot start {program}: {e}");
            127
        }
    }
}

type Parsed<'a> = (Vec<(&'a str, &'a str)>, &'a [String]);

/// `(NAME, key)` pairs and the command after the first `--`, taken verbatim.
fn parse(rest: &[String]) -> Result<Parsed<'_>, &'static str> {
    // `--` is a separator, not a flag, so it is matched whole.
    let Some(at) = rest.iter().position(|a| matches!(a.as_str(), "--")) else {
        return Err("`--` and a command are required");
    };
    let (flags, command) = (&rest[..at], &rest[at + 1..]);
    if command.is_empty() {
        return Err("no command after `--`");
    }
    let mut envs = Vec::new();
    let mut words = flags.iter().map(String::as_str);
    while let Some(arg) = words.next() {
        let spec = match arg.strip_prefix("--env") {
            Some("") => words.next().ok_or("`--env` needs a value")?,
            Some(s) => s
                .strip_prefix('=')
                .ok_or("unexpected argument before `--`")?,
            None => return Err("unexpected argument before `--`"),
        };
        let (name, key) = env_spec(spec)?;
        if envs.iter().any(|(n, _)| *n == name) {
            return Err("each NAME may be given only once");
        }
        envs.push((name, key));
    }
    if envs.is_empty() {
        return Err("at least one `--env NAME=vault:<key>` is required");
    }
    Ok((envs, command))
}

/// `NAME=vault:<key>`, NAME as `[A-Za-z_][A-Za-z0-9_]*` and `<key>` a valid key name.
fn env_spec(spec: &str) -> Result<(&str, &str), &'static str> {
    const BAD: &str = "`--env` takes NAME=vault:<key>, with NAME of letters, digits and '_' and <key> a vault key name";
    let (name, rhs) = spec.split_once('=').ok_or(BAD)?;
    let key = rhs.strip_prefix("vault:").ok_or(BAD)?;
    let name_ok = name
        .bytes()
        .enumerate()
        .all(|(i, c)| c == b'_' || c.is_ascii_alphabetic() || (i > 0 && c.is_ascii_digit()));
    if name.is_empty() || !name_ok || !store::valid_name(key) {
        return Err(BAD);
    }
    Ok((name, key))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_spec_accepts_only_name_and_vault_key() {
        assert_eq!(env_spec("GH_TOKEN=vault:gh"), Ok(("GH_TOKEN", "gh")));
        assert_eq!(env_spec("_x1=vault:a.b-c"), Ok(("_x1", "a.b-c")));
        for bad in [
            "T",
            "T=gh",
            "=vault:gh",
            "1T=vault:gh",
            "T-X=vault:gh",
            "T=vault:",
            "T=vault:Gh",
            "T=vault:../x",
        ] {
            assert!(env_spec(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn parse_takes_env_flags_then_the_command_verbatim() {
        let a = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let rest = a(&[
            "--env",
            "A=vault:a",
            "--env=B=vault:b",
            "--",
            "x",
            "--env",
            "--",
        ]);
        let (envs, command) = parse(&rest).unwrap();
        assert_eq!(envs, vec![("A", "a"), ("B", "b")]);
        assert_eq!(command, &a(&["x", "--env", "--"])[..]);
        assert!(parse(&a(&["--env", "A=vault:a"])).is_err());
        assert!(parse(&a(&["--envy", "--", "x"])).is_err());
    }
}
