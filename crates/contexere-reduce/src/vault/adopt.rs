//! `contexere vault adopt` (#1094): literal keys in the hosts' MCP configs move into
//! the vault, and each entry starts through `contexere run` instead. `plan` only
//! reads, so `doctor` can call it; `apply` stores, checks, backs up, then rewrites.
//! Neither unlocks the vault: the caller does it once and hands the identity in.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use age::x25519::Identity;
use anyhow::{Context, Result, anyhow, bail};
use serde_json::Value;

use super::adopt_write as write;
use super::store;
use crate::cli::carry::{command_of, is_ours, url_of};
use crate::distillers::system_ops::is_sensitive_key;

pub const HAS_COMMENTS: &str = "has comments, adopt by hand";
pub const REMOTE: &str = "remote server: Contexere cannot inject into a header yet";
pub const IN_ARGS: &str = "key in args: Contexere cannot inject into an argument yet";
pub const BROKEN: &str = "the file does not parse";

/// One env value to move. `project` is the `projects.<path>` an entry sits under in
/// Claude Code's `.claude.json`, `None` for a host's top-level servers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub host: String,
    pub file: PathBuf,
    pub project: Option<String>,
    pub server: String,
    pub env: String,
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    pub host: String,
    pub server: String,
    pub reason: String,
}

/// A host's MCP config file. Two hosts resolving to one file keep the first.
struct Config {
    host: String,
    path: PathBuf,
    key: &'static str,
}

fn configs() -> Vec<Config> {
    let mut seen = HashSet::new();
    crate::agents::all_integrations()
        .iter()
        .filter_map(|h| {
            let (path, key) = h.mcp_config()?;
            seen.insert(path.clone()).then(|| Config {
                host: h.name().to_string(),
                path,
                key,
            })
        })
        .collect()
}

pub(super) enum Loaded {
    Absent,
    /// Strict JSON, or TOML: a file adopt may rewrite.
    Plain(String, Value),
    /// Parses only once comments or trailing commas are dropped.
    Comments(Value),
    Broken,
}

/// The file as JSON whatever its format. Never quotes the file in an error.
pub(super) fn load(path: &Path) -> Loaded {
    let text = match std::fs::read_to_string(path) {
        Ok(text) if text.trim().is_empty() => return Loaded::Absent,
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Loaded::Absent,
        Err(_) => return Loaded::Broken,
    };
    if write::is_toml(path) {
        return match toml::from_str::<toml::Value>(&text)
            .ok()
            .and_then(|v| serde_json::to_value(v).ok())
        {
            Some(v) => Loaded::Plain(text, v),
            None => Loaded::Broken,
        };
    }
    match serde_json::from_str(&text) {
        Ok(v) => Loaded::Plain(text, v),
        Err(_) => serde_json::from_str(&crate::agents::plain_json(&text))
            .map_or(Loaded::Broken, Loaded::Comments),
    }
}

/// `(project, server, entry)` for every server but Contexere's own, top-level first,
/// then each Claude Code project's.
fn entries<'a>(config: &'a Value, key: &str) -> Vec<(Option<&'a str>, &'a str, &'a Value)> {
    let of = |servers: Option<&'a Value>, project: Option<&'a str>| {
        servers
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter(|(name, entry)| !is_ours(name, entry))
            .map(move |(name, entry)| (project, name.as_str(), entry))
    };
    let projects = config
        .get("projects")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .flat_map(|(p, v)| of(v.get(key), Some(p.as_str())));
    of(config.get(key), None).chain(projects).collect()
}

/// Zed's older form keeps `path`, `args` and `env` inside a `command` object.
fn holder(entry: &Value) -> &Value {
    match entry.get("command") {
        Some(c) if c.is_object() => c,
        _ => entry,
    }
}

/// `$NAME` or `${...}`: the host fills it in, so there is no key to move.
fn is_reference(value: &str) -> bool {
    // VS Code's `Bearer ${input:token}` puts a reference inside a longer value.
    if value.contains("${") {
        return true;
    }
    let Some(rest) = value.strip_prefix('$') else {
        return false;
    };
    (rest.starts_with('{') && rest.ends_with('}'))
        || (!rest.is_empty() && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
}

fn is_literal(value: &str) -> bool {
    !value.is_empty() && !is_reference(value)
}

/// `(env name, value)` for each credential-looking env var holding a literal.
pub(super) fn literal_keys(entry: &Value) -> Vec<(&str, &str)> {
    holder(entry)
        .get("env")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(name, v)| Some((name.as_str(), v.as_str()?)))
        .filter(|(name, v)| is_sensitive_key(name) && is_literal(v))
        .collect()
}

fn args_of(entry: &Value) -> Vec<&str> {
    holder(entry)
        .get("args")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

/// `--api-key v`, `--token=v`, `API_KEY=v`, or an argument the redactor would hide.
fn key_in_args(args: &[&str]) -> bool {
    args.iter().enumerate().any(|(i, arg)| {
        let (flag, inline) = arg
            .split_once('=')
            .map_or((*arg, None), |(f, v)| (f, Some(v)));
        let value = inline.or_else(|| {
            args.get(i + 1)
                .copied()
                .filter(|v| flag.starts_with('-') && !v.starts_with('-'))
        });
        let name = flag.trim_start_matches('-').replace('-', "_");
        (value.is_some_and(is_literal) && is_sensitive_key(&name))
            || crate::distillers::system_ops::redact_in_place(arg).is_some()
    })
}

fn holds_literal_header(entry: &Value) -> bool {
    ["headers", "http_headers"].iter().any(|map| {
        entry
            .get(*map)
            .and_then(Value::as_object)
            .is_some_and(|m| m.values().any(|v| v.as_str().is_some_and(is_literal)))
    })
}

/// Already `contexere run ... -- <old command>`: never wrapped twice.
fn is_adopted(entry: &Value) -> bool {
    command_of(entry).is_some_and(crate::agents::names_us) && args_of(entry).first() == Some(&"run")
}

struct Found {
    change: Change,
    value: String,
}

/// With `reuse`, a value already in the vault keeps its key; `None` (doctor) never
/// touches the identity, and names already taken are avoided either way.
pub fn plan(reuse: Option<&Identity>) -> Result<(Vec<Change>, Vec<Skipped>)> {
    let mut found = Vec::new();
    let mut skipped = Vec::new();
    for c in configs() {
        let skip = |server: &str, reason: &str| Skipped {
            host: c.host.clone(),
            server: server.to_string(),
            reason: reason.to_string(),
        };
        let (config, comments) = match load(&c.path) {
            Loaded::Absent => continue,
            Loaded::Broken => {
                skipped.push(skip("", BROKEN));
                continue;
            }
            Loaded::Plain(_, v) => (v, false),
            Loaded::Comments(v) => (v, true),
        };
        for (project, server, entry) in entries(&config, c.key) {
            if is_adopted(entry) {
                continue;
            }
            let keys = literal_keys(entry);
            if url_of(entry).is_some() {
                if !keys.is_empty() || holds_literal_header(entry) {
                    skipped.push(skip(server, REMOTE));
                }
                continue;
            }
            if key_in_args(&args_of(entry)) {
                skipped.push(skip(server, IN_ARGS));
            }
            if keys.is_empty() {
                continue;
            }
            if comments {
                skipped.push(skip(server, HAS_COMMENTS));
                continue;
            }
            found.extend(keys.into_iter().map(|(env, value)| Found {
                change: Change {
                    host: c.host.clone(),
                    file: c.path.clone(),
                    project: project.map(String::from),
                    server: server.to_string(),
                    env: env.to_string(),
                    key: String::new(),
                },
                value: value.to_string(),
            }));
        }
    }
    if found.is_empty() {
        return Ok((Vec::new(), skipped));
    }
    let names: Vec<String> = store::list()?.into_iter().map(|r| r.name).collect();
    let existing = reuse
        .map(|id| existing_values(id, &names))
        .unwrap_or_default();
    Ok((name_keys(found, &names, existing), skipped))
}

/// The vault's keys by value. Empty when a key cannot be read.
fn existing_values(id: &Identity, names: &[String]) -> HashMap<String, String> {
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    store::get_all_with(id, &refs)
        .map(|values| values.into_iter().zip(names.iter().cloned()).collect())
        .unwrap_or_default()
}

/// One key per distinct value: an existing vault key holding it, else the env name
/// as a key name, then with `-<server>`, then `-<project folder>`, then a number.
fn name_keys(
    found: Vec<Found>,
    taken: &[String],
    existing: HashMap<String, String>,
) -> Vec<Change> {
    let mut taken: HashSet<String> = taken.iter().cloned().collect();
    let mut by_value = existing;
    found
        .into_iter()
        .map(|Found { mut change, value }| {
            change.key = match by_value.get(&value) {
                Some(key) => key.clone(),
                None => {
                    let base = slug(&change.env, 56);
                    let server = format!("{base}-{}", slug(&change.server, 64));
                    let project = change
                        .project
                        .as_deref()
                        .and_then(|p| Path::new(p).file_name())
                        .map(|f| format!("{server}-{}", slug(&f.to_string_lossy(), 64)));
                    let key = [Some(base.clone()), Some(server), project]
                        .into_iter()
                        .flatten()
                        .chain((2..).map(|n| format!("{base}-{n}")))
                        .map(|n| slug(&n, 64))
                        .find(|n| !taken.contains(n))
                        .unwrap_or(base);
                    taken.insert(key.clone());
                    by_value.insert(value, key.clone());
                    key
                }
            };
            change
        })
        .collect()
}

/// Lowercase `a-z0-9` with `-` between, at most `max` long, never empty.
pub(super) fn slug(text: &str, max: usize) -> String {
    let s: String = text
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_lowercase() || c.is_ascii_digit() {
                c
            } else {
                '-'
            }
        })
        .collect();
    let s: String = s.trim_matches('-').chars().take(max).collect();
    match s.trim_end_matches('-') {
        "" => "key".to_string(),
        s => s.to_string(),
    }
}

/// The first `contexere` on `path` that is this binary, else `current`. On Linux
/// `current_exe` is the resolved file, such as a versioned brew Cellar path that an
/// upgrade deletes; the PATH link survives the upgrade.
fn exe_for_entries(path: Option<&std::ffi::OsStr>, current: &Path) -> PathBuf {
    let name = format!("contexere{}", std::env::consts::EXE_SUFFIX);
    let real = std::fs::canonicalize(current).ok();
    path.into_iter()
        .flat_map(std::env::split_paths)
        // A relative entry would put a bare `contexere` into a host config.
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(&name))
        .find(|c| real.is_some() && std::fs::canonicalize(c).ok() == real)
        .unwrap_or_else(|| current.to_path_buf())
}

/// The plan's values, read again from the files: the plan itself holds none.
pub fn apply(plan: &[Change], identity: &Identity) -> Result<()> {
    if plan.is_empty() {
        return Ok(());
    }
    let keys_of: HashMap<PathBuf, &'static str> =
        configs().into_iter().map(|c| (c.path, c.key)).collect();
    let mut files: BTreeMap<&Path, (&str, String, Value)> = BTreeMap::new();
    let mut values: BTreeMap<&str, String> = BTreeMap::new();
    let mut used_by: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    const MOVED: &str =
        "a config changed since the plan was made; run `contexere vault adopt` again";
    for c in plan {
        if !files.contains_key(c.file.as_path()) {
            let key = keys_of.get(&c.file).context(MOVED)?;
            let Loaded::Plain(text, config) = load(&c.file) else {
                bail!(MOVED);
            };
            files.insert(&c.file, (key, text, config));
        }
        let (key, _, config) = &files[c.file.as_path()];
        let value = entries(config, key)
            .into_iter()
            .find(|(p, s, _)| *p == c.project.as_deref() && *s == c.server)
            .and_then(|(_, _, entry)| {
                literal_keys(entry)
                    .into_iter()
                    .find(|(env, _)| *env == c.env)
                    .map(|(_, v)| v.to_string())
            })
            .context(MOVED)?;
        if values.get(c.key.as_str()).is_some_and(|v| *v != value) {
            bail!(MOVED);
        }
        values.insert(&c.key, value);
        let servers = used_by.entry(&c.key).or_default();
        if !servers.contains(&c.server) {
            servers.push(c.server.clone());
        }
    }

    // Every new file is built and checked before the vault or any config is touched.
    let exe = exe_for_entries(
        std::env::var_os("PATH").as_deref(),
        &std::env::current_exe()?,
    )
    .to_string_lossy()
    .to_string();
    let mut rewrites = Vec::new();
    for (path, (key, text, _)) in &files {
        let edits: Vec<&Change> = plan.iter().filter(|c| c.file == *path).collect();
        let new = write::rewrite(path, text, key, &edits, &exe)?;
        if values.values().any(|v| write::contains(&new, v)) {
            bail!(
                "{} holds a key outside the entries adopt rewrites; adopt that file by hand",
                path.display()
            );
        }
        rewrites.push((*path, text.as_str(), new));
    }

    for (key, value) in &values {
        store::set_with(identity, key, value, None, &used_by[key])?;
    }
    let names: Vec<&str> = values.keys().copied().collect();
    let back = store::get_all_with(identity, &names)?;
    if !back.iter().eq(values.values()) {
        bail!(
            "a key read back from the vault does not match what was stored; no config was changed"
        );
    }

    let host_of = |path: &Path| {
        plan.iter()
            .find(|c| c.file == path)
            .map(|c| c.host.as_str())
    };
    let backups = write::backup_dir()?;
    for (path, old, _) in &rewrites {
        write::backup(
            &backups,
            identity,
            host_of(path).unwrap_or("host"),
            path,
            old,
        )?;
    }
    for (path, _, new) in &rewrites {
        write::replace(path, new)?;
    }
    for (path, _, _) in &rewrites {
        let back = std::fs::read_to_string(path)
            .with_context(|| format!("reading {} back", path.display()))?;
        if values.values().any(|v| write::contains(&back, v)) {
            return Err(anyhow!(
                "{} still holds an adopted key after the rewrite; its backup is in {}",
                path.display(),
                backups.display()
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(env: &str, server: &str, project: Option<&str>, value: &str) -> Found {
        Found {
            change: Change {
                host: "h".into(),
                file: PathBuf::from("f"),
                project: project.map(String::from),
                server: server.into(),
                env: env.into(),
                key: String::new(),
            },
            value: value.into(),
        }
    }

    fn keys(changes: &[Change]) -> Vec<&str> {
        changes.iter().map(|c| c.key.as_str()).collect()
    }

    #[test]
    fn names_follow_value_then_server_then_project() {
        let changes = name_keys(
            vec![
                found("GITHUB_TOKEN", "github", None, "a"),
                found("GITHUB_TOKEN", "github", Some("/w/alpha"), "a"),
                found("GITHUB_TOKEN", "gh", None, "b"),
                found("GITHUB_TOKEN", "gh", Some("/w/My App"), "c"),
                found("GITHUB_TOKEN", "gh", Some("/w/My App"), "d"),
            ],
            &[],
            HashMap::new(),
        );
        assert_eq!(
            keys(&changes),
            [
                "github-token",
                "github-token",
                "github-token-gh",
                "github-token-gh-my-app",
                "github-token-2"
            ]
        );
    }

    #[test]
    fn an_existing_key_is_reused_by_value_and_avoided_by_name() {
        let existing = HashMap::from([("a".to_string(), "mine".to_string())]);
        let changes = name_keys(
            vec![
                found("API_KEY", "x", None, "a"),
                found("GITHUB_TOKEN", "y", None, "b"),
            ],
            &["mine".into(), "github-token".into()],
            existing,
        );
        assert_eq!(keys(&changes), ["mine", "github-token-y"]);
    }

    #[test]
    fn every_name_is_a_valid_key_name() {
        for name in ["__X__", "Ünï", "", &"A_".repeat(80), "-x-"] {
            let key = slug(name, 64);
            assert!(store::valid_name(&key), "{name:?} gave {key:?}");
        }
        let long = name_keys(
            vec![found(&"T".repeat(90), &"s".repeat(90), None, "v")],
            &["t".repeat(56)],
            HashMap::new(),
        );
        assert!(store::valid_name(&long[0].key), "{}", long[0].key);
    }

    /// The PATH link to this binary, not the versioned file it resolves to (#1094).
    #[cfg(unix)]
    #[test]
    fn entries_name_the_path_link_to_this_binary() {
        let root = tempfile::tempdir().expect("tmp");
        let cellar = root.path().join("Cellar/contexere/0.9.5/bin");
        let bin = root.path().join("bin");
        let other = root.path().join("other");
        for dir in [&cellar, &bin, &other] {
            std::fs::create_dir_all(dir).expect("mkdir");
        }
        let real = cellar.join("contexere");
        std::fs::write(&real, "fake").expect("write");
        std::fs::write(other.join("contexere"), "another build").expect("write");
        std::os::unix::fs::symlink(&real, bin.join("contexere")).expect("symlink");

        let path = std::env::join_paths([&other, &bin]).expect("path");
        assert_eq!(exe_for_entries(Some(&path), &real), bin.join("contexere"));
        let without = std::env::join_paths([&other]).expect("path");
        assert_eq!(exe_for_entries(Some(&without), &real), real);
        assert_eq!(exe_for_entries(None, &real), real);
        // The relative entry resolves to a real match from this cwd, yet must be skipped.
        let up = "../".repeat(std::env::current_dir().expect("cwd").components().count());
        let relative = std::env::join_paths([format!(
            "{up}{}",
            bin.to_string_lossy().trim_start_matches('/')
        )])
        .expect("path");
        assert_eq!(exe_for_entries(Some(&relative), &real), real);
    }

    #[test]
    fn references_and_empties_are_not_literals() {
        for v in [
            "${GITHUB_TOKEN}",
            "${env:X}",
            "$T",
            "$A_1",
            "",
            "prefix-${input:x}",
        ] {
            assert!(!is_literal(v), "{v}");
        }
        for v in ["$", "a$b", "v", "$ x"] {
            assert!(is_literal(v), "{v}");
        }
    }

    #[test]
    fn keys_in_args_are_seen() {
        for args in [
            &["--api-key", "v"][..],
            &["--token=v"],
            &["API_KEY=v"],
            &["serve", "--auth-token", "v"],
        ] {
            assert!(key_in_args(args), "{args:?}");
        }
        for args in [
            &["-y", "@modelcontextprotocol/server-github"][..],
            &["--api-key", "--verbose"],
            &["--token=${T}"],
            &["--workspace", "/w"],
        ] {
            assert!(!key_in_args(args), "{args:?}");
        }
    }
}
