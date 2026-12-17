//! The file side of `vault adopt`: the rewritten config text, the encrypted backup,
//! and the temp-file-and-rename that puts the new text in place.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

use age::x25519::Identity;
use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use toml_edit::{DocumentMut, Item};

use super::adopt::{Change, slug};

pub(super) fn is_toml(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "toml")
}

/// `value` as written, or as JSON and TOML basic strings escape it.
pub(super) fn contains(text: &str, value: &str) -> bool {
    let quoted = serde_json::to_string(value).unwrap_or_default();
    let escaped = quoted
        .strip_prefix('"')
        .and_then(|q| q.strip_suffix('"'))
        .unwrap_or(value);
    text.contains(value) || text.contains(escaped)
}

/// An entry, `(project, server)`, with the `(env, key)` pairs moving out of it.
type Edit<'a> = ((Option<&'a str>, &'a str), Vec<(&'a str, &'a str)>);

/// The entries `edits` name, each grouped with its pairs, in plan order.
fn group<'a>(edits: &[&'a Change]) -> Vec<Edit<'a>> {
    let mut out: Vec<Edit<'a>> = Vec::new();
    for c in edits {
        let at = (c.project.as_deref(), c.server.as_str());
        let pair = (c.env.as_str(), c.key.as_str());
        match out.iter_mut().find(|(a, _)| *a == at) {
            Some((_, pairs)) => pairs.push(pair),
            None => out.push((at, vec![pair])),
        }
    }
    out
}

/// `run --env NAME=vault:<key>... --` ahead of the old command and its args.
fn run_args(pairs: &[(&str, &str)], command: &str) -> Vec<String> {
    let mut args = vec!["run".to_string()];
    for (env, key) in pairs {
        args.push("--env".to_string());
        args.push(format!("{env}=vault:{key}"));
    }
    args.push("--".to_string());
    args.push(command.to_string());
    args
}

pub(super) fn rewrite(
    path: &Path,
    text: &str,
    key: &str,
    edits: &[&Change],
    exe: &str,
) -> Result<String> {
    let gone = || anyhow!("{} no longer holds an entry the plan named", path.display());
    if is_toml(path) {
        return rewrite_toml(path, text, key, edits, exe, gone);
    }
    let mut config: Value = serde_json::from_str(text)
        .map_err(|_| anyhow!("{} is no longer plain JSON", path.display()))?;
    for ((project, server), pairs) in group(edits) {
        let servers = match project {
            Some(p) => config.get_mut("projects").and_then(|v| v.get_mut(p)),
            None => Some(&mut config),
        };
        let entry = servers
            .and_then(|v| v.get_mut(key))
            .and_then(|v| v.get_mut(server))
            .ok_or_else(gone)?;
        let (holder, field) = if entry.get("command").is_some_and(Value::is_object) {
            (&mut entry["command"], "path")
        } else {
            (entry, "command")
        };
        let command = holder.get(field).and_then(Value::as_str).ok_or_else(gone)?;
        let mut args: Vec<Value> = run_args(&pairs, command)
            .into_iter()
            .map(Value::from)
            .collect();
        args.extend(
            holder
                .get("args")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
        );
        holder[field] = json!(exe);
        holder["args"] = Value::Array(args);
        if let Some(env) = holder.get_mut("env").and_then(Value::as_object_mut) {
            for (name, _) in &pairs {
                env.shift_remove(*name);
            }
        }
    }
    let mut out = serde_json::to_string_pretty(&config)?;
    if text.ends_with('\n') {
        out.push('\n');
    }
    Ok(out)
}

/// Through `toml_edit`, so Codex's comments and layout stay.
fn rewrite_toml(
    path: &Path,
    text: &str,
    key: &str,
    edits: &[&Change],
    exe: &str,
    gone: impl Fn() -> anyhow::Error,
) -> Result<String> {
    let mut doc: DocumentMut = text
        .parse()
        .map_err(|_| anyhow!("{} no longer parses as TOML", path.display()))?;
    for ((project, server), pairs) in group(edits) {
        if project.is_some() {
            return Err(gone());
        }
        let entry = doc
            .get_mut(key)
            .and_then(|v| v.get_mut(server))
            .and_then(Item::as_table_like_mut)
            .ok_or_else(&gone)?;
        let command = entry
            .get("command")
            .and_then(Item::as_str)
            .ok_or_else(&gone)?;
        let mut args = toml_edit::Array::new();
        for a in run_args(&pairs, command) {
            args.push(a);
        }
        if let Some(old) = entry.get("args").and_then(Item::as_array) {
            for v in old.iter() {
                let mut v = v.clone();
                v.decor_mut().clear();
                args.push(v);
            }
        }
        entry.insert("command", toml_edit::value(exe));
        entry.insert("args", toml_edit::value(args));
        if let Some(env) = entry.get_mut("env").and_then(Item::as_table_like_mut) {
            for (name, _) in &pairs {
                env.remove(name);
            }
        }
    }
    Ok(doc.to_string())
}

/// `<config home>/backups/<UTC time>`, mode 700.
pub(super) fn backup_dir() -> Result<PathBuf> {
    let root = crate::paths::config_home().join("backups");
    let dir = root.join(chrono::Utc::now().format("%Y%m%dT%H%M%S%.3fZ").to_string());
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    crate::paths::restrict_to_owner(&root)?;
    crate::paths::restrict_to_owner(&dir)?;
    Ok(dir)
}

/// The whole old file, encrypted to the vault identity: a plain copy would itself
/// be a literal key on disk.
pub(super) fn backup(dir: &Path, id: &Identity, host: &str, path: &Path, old: &str) -> Result<()> {
    #[allow(deprecated)]
    let recipient = id.to_public();
    let sealed = age::encrypt(&recipient, old.as_bytes())
        .map_err(|e| anyhow!("encrypting the backup of {}: {e}", path.display()))?;
    let name = path.file_name().context("config path has no file name")?;
    let target = dir.join(format!("{}-{}.age", slug(host, 64), name.to_string_lossy()));
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    opts.open(&target)
        .and_then(|mut f| {
            f.write_all(&sealed)?;
            f.sync_all()
        })
        .with_context(|| format!("writing {}", target.display()))
}

/// A temp file beside the real one (a symlink is followed, so a dotfiles link stays a
/// link), with the old file's permissions, renamed over it.
pub(super) fn replace(path: &Path, text: &str) -> Result<()> {
    let target =
        std::fs::canonicalize(path).with_context(|| format!("resolving {}", path.display()))?;
    let perms = std::fs::metadata(&target)?.permissions();
    let (Some(dir), Some(name)) = (target.parent(), target.file_name()) else {
        bail!("{} has no parent directory", target.display());
    };
    let tmp = dir.join(format!(
        ".{}.adopt.{}",
        name.to_string_lossy(),
        std::process::id()
    ));
    let written = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .and_then(|mut f| {
            f.set_permissions(perms)?;
            f.write_all(text.as_bytes())?;
            f.sync_all()
        })
        .and_then(|()| std::fs::rename(&tmp, &target));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written.with_context(|| format!("writing {}", target.display()))
}
