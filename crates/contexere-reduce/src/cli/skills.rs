//! `contexere skills status`: which agent copies of your skills drifted from the source (#1101).
//!
//! Source: `<config_home>/skills/<skill>/SKILL.md` plus files. Lock: `<config_home>/skills.lock.json`,
//! `{"version":1,"agents":{"claude":{"<skill>":"<digest>"}}}`, the digest each agent got when the
//! skill was installed. An installer (not built yet) calls [`record`]; status only reads.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::paths;

const FLAGS: super::Flags = &[("--json", "Machine-readable JSON output")];
const LOCK_VERSION: u64 = 1;

fn usage() -> &'static str {
    "USAGE:\n  contexere skills status [--json]"
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    InSync,
    EditedInHost,
    MissingInHost,
    NewerInSource,
    NotInstalled,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            State::InSync => "in sync",
            State::EditedInHost => "edited in the host",
            State::MissingInHost => "missing in the host",
            State::NewerInSource => "newer in the source",
            State::NotInstalled => "not installed",
        }
    }
}

/// Stable over file order: sorted relative paths, each hashed with its length-framed content.
pub fn digest_dir(dir: &Path) -> std::io::Result<String> {
    let mut files = BTreeMap::new();
    for entry in walkdir::WalkDir::new(dir).follow_links(false) {
        let entry = entry.map_err(std::io::Error::other)?;
        // Refused, not followed: a skipped link would let an edit behind it read as in sync.
        if entry.path_is_symlink() {
            return Err(std::io::Error::other(format!(
                "{} is a link, which skills status does not follow",
                entry.path().display()
            )));
        }
        if entry.file_type().is_file() {
            let rel = entry.path().strip_prefix(dir).unwrap_or(entry.path());
            let rel = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            files.insert(rel, std::fs::read(entry.path())?);
        }
    }
    let mut h = Sha256::new();
    for (rel, bytes) in files {
        h.update((rel.len() as u64).to_le_bytes());
        h.update(rel.as_bytes());
        h.update((bytes.len() as u64).to_le_bytes());
        h.update(&bytes);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// agent -> skill -> digest. A missing file is an empty lock; a broken one is an error.
pub fn read_lock(path: &Path) -> Result<BTreeMap<String, BTreeMap<String, String>>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    let v: Value = serde_json::from_str(&text)
        .map_err(|e| format!("{} is not valid JSON: {e}", path.display()))?;
    if v.get("version").and_then(Value::as_u64) != Some(LOCK_VERSION) {
        return Err(format!(
            "{} is not a version {LOCK_VERSION} lock file",
            path.display()
        ));
    }
    serde_json::from_value(v.get("agents").cloned().unwrap_or(Value::Null))
        .map_err(|e| format!("{} has a malformed `agents` map: {e}", path.display()))
}

/// For the installer to come: notes that `agent` got `skill` at `digest`.
pub fn record(path: &Path, agent: &str, skill: &str, digest: &str) -> Result<(), String> {
    let mut agents = read_lock(path)?;
    agents
        .entry(agent.to_string())
        .or_default()
        .insert(skill.to_string(), digest.to_string());
    let doc = json!({ "version": LOCK_VERSION, "agents": agents });
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(
        path,
        serde_json::to_string_pretty(&doc).unwrap_or_default() + "\n",
    )
    .map_err(|e| format!("cannot write {}: {e}", path.display()))
}

fn classify(source: &str, locked: Option<&str>, host: Option<&str>) -> State {
    match (locked, host) {
        (_, None) if locked.is_some() => State::MissingInHost,
        (None, _) | (_, None) => State::NotInstalled,
        (Some(l), Some(h)) if h != l => State::EditedInHost,
        (Some(l), _) if l != source => State::NewerInSource,
        _ => State::InSync,
    }
}

pub struct Row {
    pub skill: String,
    pub agent: &'static str,
    pub state: State,
}

/// One row per source skill per host, skills in name order.
pub fn status(
    source_dir: &Path,
    lock_path: &Path,
    hosts: &[(&'static str, PathBuf)],
) -> Result<Vec<Row>, String> {
    let lock = read_lock(lock_path)?;
    let mut skills = Vec::new();
    match std::fs::read_dir(source_dir) {
        Ok(rd) => {
            for e in rd {
                let e = e.map_err(|e| format!("cannot read {}: {e}", source_dir.display()))?;
                if e.path().join("SKILL.md").is_file() {
                    skills.push(e.file_name().to_string_lossy().into_owned());
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("cannot read {}: {e}", source_dir.display())),
    }
    skills.sort();
    let mut rows = Vec::new();
    for skill in skills {
        let source = digest_dir(&source_dir.join(&skill))
            .map_err(|e| format!("cannot read skill `{skill}`: {e}"))?;
        for (agent, dir) in hosts {
            let copy = dir.join(&skill);
            let host = if copy.is_dir() {
                Some(
                    digest_dir(&copy)
                        .map_err(|e| format!("cannot read {}: {e}", copy.display()))?,
                )
            } else {
                None
            };
            let locked = lock
                .get(*agent)
                .and_then(|m| m.get(&skill))
                .map(String::as_str);
            rows.push(Row {
                skill: skill.clone(),
                agent,
                state: classify(&source, locked, host.as_deref()),
            });
        }
    }
    Ok(rows)
}

pub fn run(args: &[String]) -> i32 {
    if super::wants_help(args) {
        println!(
            "\ncontexere skills: show which agents' skill copies drifted from your source folder\n\n{}",
            usage()
        );
        super::print_flags(FLAGS);
        return 0;
    }
    if args.get(2).map(String::as_str) != Some("status")
        || super::check_flags("skills", args, FLAGS).is_err()
    {
        eprintln!("contexere skills: expected `status`\n{}", usage());
        return 2;
    }
    let source = paths::config_home().join("skills");
    let hosts = [
        (
            "claude",
            crate::agents::claude::get_settings_path()
                .parent()
                .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
                .join("skills"),
        ),
        (
            "codex",
            crate::agents::codex::get_codex_dir().join("skills"),
        ),
    ];
    let rows = match status(
        &source,
        &paths::config_home().join("skills.lock.json"),
        &hosts,
    ) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("contexere skills: {e}");
            return 2;
        }
    };
    if super::has_flag(args, "--json") {
        let rows: Vec<_> = rows
            .iter()
            .map(|r| json!({"skill": r.skill, "agent": r.agent, "state": r.state.label()}))
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "rows": rows })).unwrap_or_default()
        );
    } else if rows.is_empty() {
        println!("No skills found in {}", source.display());
    } else {
        let w = rows.iter().map(|r| r.skill.len()).max().unwrap_or(5).max(5);
        println!("{:<w$}  {:<6}  STATE", "SKILL", "AGENT");
        for r in &rows {
            println!("{:<w$}  {:<6}  {}", r.skill, r.agent, r.state.label());
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, rel: &str, body: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }

    #[test]
    fn digests_the_same_content_and_path_alike_and_any_change_differently() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), "a/SKILL.md", "x");
        write(d.path(), "a/sub/f.txt", "y");
        write(d.path(), "b/sub/f.txt", "y");
        write(d.path(), "b/SKILL.md", "x");
        let a = digest_dir(&d.path().join("a")).unwrap();
        assert_eq!(a, digest_dir(&d.path().join("b")).unwrap());
        write(d.path(), "b/sub/f.txt", "z");
        assert_ne!(a, digest_dir(&d.path().join("b")).unwrap());
        write(d.path(), "b/sub/f.txt", "y");
        std::fs::rename(d.path().join("b/sub/f.txt"), d.path().join("b/sub/g.txt")).unwrap();
        assert_ne!(a, digest_dir(&d.path().join("b")).unwrap());
    }

    #[test]
    fn reports_every_state_per_host() {
        let d = tempfile::tempdir().unwrap();
        let (src, lock) = (d.path().join("src"), d.path().join("skills.lock.json"));
        let hosts = [
            ("claude", d.path().join("c")),
            ("codex", d.path().join("x")),
        ];
        for s in ["insync", "edited", "missing", "newer", "fresh"] {
            write(&src, &format!("{s}/SKILL.md"), "v1");
        }
        write(&src, "notaskill/readme.md", "no SKILL.md");
        let v1 = digest_dir(&src.join("insync")).unwrap();
        for s in ["insync", "edited", "missing", "newer"] {
            record(&lock, "claude", s, &v1).unwrap();
        }
        for s in ["insync", "edited", "newer"] {
            write(&hosts[0].1, &format!("{s}/SKILL.md"), "v1");
        }
        write(&hosts[0].1, "edited/SKILL.md", "local change");
        write(&src, "newer/SKILL.md", "v2");
        let rows = status(&src, &lock, &hosts).unwrap();
        let got: Vec<_> = rows
            .iter()
            .map(|r| (r.skill.as_str(), r.agent, r.state))
            .collect();
        use State::*;
        assert_eq!(
            got,
            [
                ("edited", "claude", EditedInHost),
                ("edited", "codex", NotInstalled),
                ("fresh", "claude", NotInstalled),
                ("fresh", "codex", NotInstalled),
                ("insync", "claude", InSync),
                ("insync", "codex", NotInstalled),
                ("missing", "claude", MissingInHost),
                ("missing", "codex", NotInstalled),
                ("newer", "claude", NewerInSource),
                ("newer", "codex", NotInstalled),
            ]
        );
    }

    #[test]
    fn refuses_a_lock_that_is_not_a_version_1_lock() {
        let d = tempfile::tempdir().unwrap();
        let lock = d.path().join("l.json");
        for bad in [
            "[]",
            "{\"version\":1}",
            "{\"agents\":{}}",
            "{\"version\":2,\"agents\":{}}",
        ] {
            std::fs::write(&lock, bad).unwrap();
            assert!(read_lock(&lock).is_err(), "{bad}");
        }
        std::fs::write(&lock, "{\"version\":1,\"agents\":{}}").unwrap();
        assert!(read_lock(&lock).unwrap().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn refuses_a_skill_that_holds_a_link() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), "real.md", "x");
        write(d.path(), "s/SKILL.md", "x");
        std::os::unix::fs::symlink(d.path().join("real.md"), d.path().join("s/extra.md")).unwrap();
        assert!(digest_dir(&d.path().join("s")).is_err());
        let rows = status(d.path(), &d.path().join("none.json"), &[]);
        assert!(rows.is_err());
    }

    #[test]
    fn refuses_a_source_that_cannot_be_listed_but_not_a_missing_one() {
        let d = tempfile::tempdir().unwrap();
        let lock = d.path().join("none.json");
        assert!(
            status(&d.path().join("absent"), &lock, &[])
                .unwrap()
                .is_empty()
        );
        write(d.path(), "afile", "not a folder");
        assert!(status(&d.path().join("afile"), &lock, &[]).is_err());
    }

    #[test]
    fn keeps_other_entries_when_recording_and_refuses_a_broken_lock() {
        let d = tempfile::tempdir().unwrap();
        let lock = d.path().join("l.json");
        record(&lock, "claude", "a", "1").unwrap();
        record(&lock, "codex", "a", "2").unwrap();
        record(&lock, "claude", "b", "3").unwrap();
        let l = read_lock(&lock).unwrap();
        assert_eq!(l["claude"]["a"], "1");
        assert_eq!(l["codex"]["a"], "2");
        assert_eq!(l["claude"]["b"], "3");
        std::fs::write(&lock, "{ nope").unwrap();
        assert!(read_lock(&lock).is_err());
        assert!(status(d.path(), &lock, &[]).is_err());
    }
}
