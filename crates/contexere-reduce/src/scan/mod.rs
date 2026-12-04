//! `contexere scan`: finds secrets in agent transcripts. Findings carry kinds, fingerprints and
//! route text only, never a value.

pub mod detect;
pub mod known;
pub mod report;
pub mod transcripts;

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use chrono::NaiveDate;

use crate::guard::config::ScanConfig;
use detect::Tier;
use known::{Known, load_known};
use transcripts::{Agent, BLOCKED_ROUTE, Found, agent_files, for_each_event};

pub struct ScanOptions {
    pub agents: Vec<Agent>,
    pub since: Option<NaiveDate>,
    pub session: Option<PathBuf>,
    pub home: PathBuf,
    pub config_dir: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct Finding {
    pub kind: &'static str,
    pub tier: Tier,
    pub fp: String,
    pub routes: BTreeSet<String>,
    pub sessions: usize,
    pub count: usize,
    pub first: Option<NaiveDate>,
    pub last: Option<NaiveDate>,
    pub ignored: bool,
    pub known_source: Option<String>,
}

impl Finding {
    /// Every route was a prompt the user's hook refused, so the value never reached the provider.
    pub fn blocked_only(&self) -> bool {
        !self.routes.is_empty() && self.routes.iter().all(|r| r == BLOCKED_ROUTE)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coverage {
    Sessions(usize),
    NotFound,
    Unreadable,
}

#[derive(Debug)]
pub struct ScanResult {
    pub coverage: Vec<(Agent, Coverage)>,
    pub findings: Vec<Finding>,
    pub unreadable_lines: usize,
    pub since: Option<NaiveDate>,
}

impl ScanResult {
    /// Agents whose transcripts exist but could not be read, so they are not checked.
    pub fn unchecked(&self) -> Vec<&'static str> {
        self.coverage
            .iter()
            .filter(|(_, c)| *c == Coverage::Unreadable)
            .map(|(a, _)| a.label())
            .collect()
    }

    /// Public-tier keys, ignored fingerprints and values only ever blocked do not fail a scan.
    pub fn exit_code(&self) -> i32 {
        i32::from(
            self.findings
                .iter()
                .any(|f| !f.ignored && f.tier != Tier::Public && !f.blocked_only()),
        )
    }
}

fn merge(into: &mut HashMap<String, Finding>, from: HashMap<String, Finding>) {
    for (fp, f) in from {
        match into.get_mut(&fp) {
            None => {
                into.insert(fp, f);
            }
            Some(a) => {
                if f.tier.rank() < a.tier.rank() {
                    a.tier = f.tier;
                }
                a.routes.extend(f.routes);
                a.sessions += f.sessions;
                a.count += f.count;
                a.first = [a.first, f.first].into_iter().flatten().min();
                a.last = [a.last, f.last].into_iter().flatten().max();
            }
        }
    }
}

fn scan_file(
    agent: Agent,
    path: &std::path::Path,
    since: Option<NaiveDate>,
    known: &Known,
    ignored: &BTreeSet<&str>,
) -> (HashMap<String, Finding>, usize) {
    let mut map: HashMap<String, Finding> = HashMap::new();
    let bad = for_each_event(agent, path, |ev| {
        if let Some(s) = since
            && ev.day.is_some_and(|d| d < s)
        {
            return;
        }
        let hits = detect::find(&ev.text, known);
        if hits.is_empty() {
            return;
        }
        let route = ev.route.describe(known);
        for h in hits {
            let f = map.entry(h.fp.clone()).or_insert_with(|| Finding {
                kind: h.kind,
                tier: h.tier,
                ignored: ignored.contains(h.fp.as_str()),
                known_source: ev
                    .text
                    .get(h.start..h.end)
                    .and_then(|v| known.contains(v))
                    .map(Into::into),
                fp: h.fp.clone(),
                routes: BTreeSet::new(),
                sessions: 1,
                count: 0,
                first: None,
                last: None,
            });
            // The strongest tier wins, so a public hit seen first cannot hide a secret one.
            if h.tier.rank() < f.tier.rank() {
                f.tier = h.tier;
            }
            f.count += 1;
            f.routes.insert(route.clone());
            f.first = [f.first, ev.day].into_iter().flatten().min();
            f.last = [f.last, ev.day].into_iter().flatten().max();
        }
    });
    (map, bad)
}

#[cfg(unix)]
fn lower_priority() {
    // SAFETY: nice only changes this process's scheduling priority.
    unsafe {
        libc::nice(10);
    }
}
#[cfg(not(unix))]
fn lower_priority() {}

pub fn run_scan(opts: &ScanOptions, cfg: &ScanConfig) -> ScanResult {
    let known = load_known(cfg, &opts.home);
    let ignored: BTreeSet<&str> = cfg.ignore.iter().map(|e| e.fp.as_str()).collect();
    let mut coverage = Vec::new();
    let mut work: Vec<(Agent, PathBuf)> = Vec::new();
    if let Some(p) = &opts.session {
        // The file is parsed once, by the first requested agent.
        let agent = opts.agents.first().copied().unwrap_or(Agent::Claude);
        if !p.exists() {
            coverage.push((agent, Coverage::NotFound));
        } else if std::fs::File::open(p)
            .and_then(|mut f| std::io::Read::read(&mut f, &mut [0u8; 1]))
            .is_err()
        {
            coverage.push((agent, Coverage::Unreadable));
        } else {
            coverage.push((agent, Coverage::Sessions(1)));
            work.push((agent, p.clone()));
        }
    } else {
        for &agent in &opts.agents {
            match agent_files(agent, &opts.home, opts.config_dir.as_deref()) {
                Found::Files(fs) => {
                    coverage.push((agent, Coverage::Sessions(fs.len())));
                    work.extend(fs.into_iter().map(|p| (agent, p)));
                }
                Found::NotFound => coverage.push((agent, Coverage::NotFound)),
                Found::Unreadable => coverage.push((agent, Coverage::Unreadable)),
            }
        }
    }

    let workers = (std::thread::available_parallelism().map_or(1, |n| n.get()) / 2).max(1);
    let next = AtomicUsize::new(0);
    let merged = Mutex::new((HashMap::new(), 0usize));
    lower_priority();
    std::thread::scope(|s| {
        for _ in 0..workers.min(work.len().max(1)) {
            s.spawn(|| {
                let mut local = HashMap::new();
                let mut bad = 0;
                while let Some((agent, path)) = work.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let (m, b) = scan_file(*agent, path, opts.since, &known, &ignored);
                    merge(&mut local, m);
                    bad += b;
                }
                let mut g = merged.lock().unwrap();
                merge(&mut g.0, local);
                g.1 += bad;
            });
        }
    });
    let (map, unreadable_lines) = merged.into_inner().unwrap();
    let mut findings: Vec<Finding> = map.into_values().collect();
    findings.sort_by(|a, b| (a.kind, &a.fp).cmp(&(b.kind, &b.fp)));
    ScanResult {
        coverage,
        findings,
        unreadable_lines,
        since: opts.since,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guard::config::IgnoreEntry;
    use std::fs;
    use std::path::Path;

    // Built at runtime so no key literal sits in the source.
    fn fake(prefix: &str, tag: char) -> String {
        format!(
            "{prefix}k{}7",
            std::iter::repeat_n(tag, 34).collect::<String>()
        )
    }

    fn session(home: &Path, name: &str, day: &str, secret: &str) -> PathBuf {
        let p = home.join(".claude/projects/p").join(name);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        let line = serde_json::json!({
            "type": "user",
            "timestamp": format!("{day}T10:00:00Z"),
            "message": {"content": format!("here is {secret} ok")},
        });
        fs::write(&p, format!("{line}\n")).unwrap();
        p
    }

    fn opts(home: &Path) -> ScanOptions {
        ScanOptions {
            agents: vec![Agent::Claude],
            since: None,
            session: None,
            home: home.into(),
            config_dir: None,
        }
    }

    fn cfg() -> ScanConfig {
        ScanConfig::default()
    }

    #[test]
    fn aggregates_by_fingerprint() {
        let d = tempfile::tempdir().unwrap();
        let key = fake("ghp_", 'a');
        session(d.path(), "a.jsonl", "2026-12-01", &key);
        session(d.path(), "b.jsonl", "2026-12-03", &key);
        session(d.path(), "c.jsonl", "2026-12-02", &key);
        let r = run_scan(&opts(d.path()), &cfg());
        assert_eq!(r.findings.len(), 1);
        let f = &r.findings[0];
        assert_eq!(f.sessions, 3);
        assert_eq!(f.count, 3);
        assert_eq!(f.first, NaiveDate::from_ymd_opt(2026, 12, 1));
        assert_eq!(f.last, NaiveDate::from_ymd_opt(2026, 12, 3));
        assert_eq!(r.exit_code(), 1);
        assert_eq!(r.coverage, vec![(Agent::Claude, Coverage::Sessions(3))]);
    }

    #[test]
    fn ignored_finding_is_kept_but_marked() {
        let d = tempfile::tempdir().unwrap();
        session(d.path(), "a.jsonl", "2026-12-01", &fake("ghp_", 'a'));
        let first = run_scan(&opts(d.path()), &cfg());
        let mut c = cfg();
        c.ignore.push(IgnoreEntry {
            fp: first.findings[0].fp.clone(),
            date: None,
            note: None,
        });
        let r = run_scan(&opts(d.path()), &c);
        assert_eq!(r.findings.len(), 1);
        assert!(r.findings[0].ignored);
        assert_eq!(r.exit_code(), 0);
    }

    #[test]
    fn since_filters_by_day() {
        let d = tempfile::tempdir().unwrap();
        session(d.path(), "old.jsonl", "2026-11-01", &fake("ghp_", 'a'));
        session(d.path(), "new.jsonl", "2026-12-02", &fake("ghp_", 'b'));
        let mut o = opts(d.path());
        o.since = NaiveDate::from_ymd_opt(2026, 12, 1);
        let r = run_scan(&o, &cfg());
        assert_eq!(r.findings.len(), 1);
        assert_eq!(r.findings[0].first, NaiveDate::from_ymd_opt(2026, 12, 2));
        assert_eq!(r.since, o.since);
    }

    #[test]
    fn since_keeps_events_without_a_day() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join(".claude/projects/p/u.jsonl");
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        let line = serde_json::json!({
            "type": "user",
            "message": {"content": format!("here is {} ok", fake("ghp_", 'a'))},
        });
        fs::write(&p, format!("{line}\n")).unwrap();
        let mut o = opts(d.path());
        o.since = NaiveDate::from_ymd_opt(2026, 12, 1);
        let r = run_scan(&o, &cfg());
        assert_eq!(r.findings.len(), 1);
        assert_eq!(r.findings[0].first, None);
    }

    #[test]
    fn session_limits_to_one_file() {
        let d = tempfile::tempdir().unwrap();
        session(d.path(), "a.jsonl", "2026-12-01", &fake("ghp_", 'a'));
        let b = session(d.path(), "b.jsonl", "2026-12-01", &fake("ghp_", 'b'));
        let mut o = opts(d.path());
        o.session = Some(b);
        let r = run_scan(&o, &cfg());
        assert_eq!(r.findings.len(), 1);
        assert_eq!(r.findings[0].sessions, 1);
    }

    #[test]
    fn session_file_missing_is_not_found() {
        let d = tempfile::tempdir().unwrap();
        let mut o = opts(d.path());
        o.session = Some(d.path().join("nope.jsonl"));
        let r = run_scan(&o, &cfg());
        assert_eq!(r.coverage, vec![(Agent::Claude, Coverage::NotFound)]);
        assert!(r.findings.is_empty());
    }

    #[test]
    fn session_path_that_is_a_directory_is_unreadable() {
        let d = tempfile::tempdir().unwrap();
        let mut o = opts(d.path());
        o.session = Some(d.path().to_path_buf());
        let r = run_scan(&o, &cfg());
        assert_eq!(r.coverage, vec![(Agent::Claude, Coverage::Unreadable)]);
        assert_eq!(r.unchecked(), ["Claude Code"]);
    }

    #[test]
    fn not_found_agent_is_not_clean() {
        let d = tempfile::tempdir().unwrap();
        let mut o = opts(d.path());
        o.agents = vec![Agent::Claude, Agent::Codex, Agent::Gemini];
        let r = run_scan(&o, &cfg());
        assert!(r.findings.is_empty());
        assert_eq!(r.exit_code(), 0);
        assert!(r.coverage.iter().all(|(_, c)| *c == Coverage::NotFound));
        assert_eq!(r.coverage.len(), 3);
    }

    #[test]
    fn public_tier_is_reported_apart() {
        let d = tempfile::tempdir().unwrap();
        session(d.path(), "a.jsonl", "2026-12-01", &fake("pk_live_", 'a'));
        let r = run_scan(&opts(d.path()), &cfg());
        assert_eq!(r.findings.len(), 1);
        assert_eq!(r.findings[0].tier, Tier::Public);
        assert_eq!(r.exit_code(), 0);
    }

    fn tiered(tier: Tier, route: &str) -> Finding {
        Finding {
            kind: "github",
            tier,
            fp: "aaaa1111".into(),
            routes: BTreeSet::from([route.to_string()]),
            sessions: 1,
            count: 1,
            first: None,
            last: None,
            ignored: false,
            known_source: None,
        }
    }

    #[test]
    fn merge_keeps_the_strongest_tier() {
        let mut into = HashMap::from([("f".to_string(), tiered(Tier::Public, "a"))]);
        merge(
            &mut into,
            HashMap::from([("f".to_string(), tiered(Tier::Certain, "b"))]),
        );
        assert_eq!(into["f"].tier, Tier::Certain);
    }

    #[test]
    fn blocked_only_does_not_fail_the_scan() {
        let mut r = ScanResult {
            coverage: vec![(Agent::Claude, Coverage::Sessions(1))],
            findings: vec![tiered(Tier::Certain, BLOCKED_ROUTE)],
            unreadable_lines: 0,
            since: None,
        };
        assert_eq!(r.exit_code(), 0);
        let text = report::render_text(&r);
        assert!(text.contains("Blocked before sending"));
        assert!(text.contains("No secrets reached"));
        assert_eq!(report::render_json(&r)["findings"][0]["blocked_only"], true);
        r.findings[0].routes.insert("you pasted it".into());
        assert_eq!(r.exit_code(), 1);
    }
}
