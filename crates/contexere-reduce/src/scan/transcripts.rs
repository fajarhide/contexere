//! Reads Claude Code, Codex and Gemini transcripts into events: text plus the route it travelled.

use super::detect;
use super::known::Known;
use chrono::NaiveDate;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Agent {
    Claude,
    Codex,
    Gemini,
}

impl Agent {
    pub fn label(self) -> &'static str {
        match self {
            Agent::Claude => "Claude Code",
            Agent::Codex => "Codex",
            Agent::Gemini => "Gemini",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Route {
    ToolOutput {
        tool: String,
        command: Option<String>,
    },
    Pasted,
    /// A prompt the user's own hook refused, so it stayed on this machine.
    Blocked,
    Assistant,
    Metadata,
}

/// The route text of a prompt that never left the machine; the report groups on it.
pub const BLOCKED_ROUTE: &str = "you pasted it, blocked before sending (local copy only)";

impl Route {
    /// The command is masked before it is cut, so no key value reaches a report.
    pub fn describe(&self, known: &Known) -> String {
        match self {
            Route::ToolOutput {
                tool,
                command: Some(c),
            } => {
                // Controls go before the cut so an escape sequence cannot reach the terminal.
                let clean: String = mask(c, known)
                    .chars()
                    .map(|ch| if ch.is_control() { ' ' } else { ch })
                    .collect();
                format!("tool output ({tool}: {})", cut(&clean, 40))
            }
            Route::ToolOutput {
                tool,
                command: None,
            } if tool == "!" => "you ran it with !".into(),
            Route::ToolOutput {
                tool,
                command: None,
            } => format!("tool output ({tool})"),
            Route::Pasted => "you pasted it".into(),
            Route::Blocked => BLOCKED_ROUTE.into(),
            Route::Assistant => "the agent wrote it".into(),
            Route::Metadata => "transcript metadata".into(),
        }
    }
}

/// Byte ranges to hide: detector hits, plus every known value, which the detector may tokenize
/// differently (a password with `?` or `!`).
fn mask_ranges(text: &str, known: &Known) -> Vec<(usize, usize, String)> {
    let mut out: Vec<(usize, usize, String)> = detect::find(text, known)
        .into_iter()
        .map(|h| (h.start, h.end, h.kind.to_string()))
        .collect();
    if known.is_empty() {
        return out;
    }
    let sep = |c: char| matches!(c, '"' | '\'' | '=' | ':' | '@');
    for tok in text.split_whitespace() {
        // A token is a subslice of `text`, so its offset is the pointer difference.
        let t0 = tok.as_ptr() as usize - text.as_ptr() as usize;
        // Every cut between separators, so a value holding `:` or `@` still matches whole.
        let mut cuts: Vec<usize> = vec![0, tok.len()];
        for (i, c) in tok.char_indices().filter(|&(_, c)| sep(c)) {
            cuts.extend([i, i + c.len_utf8()]);
        }
        cuts.sort_unstable();
        cuts.dedup();
        cuts.truncate(48);
        for (n, &a) in cuts.iter().enumerate() {
            for &b in &cuts[n + 1..] {
                if b > a && tok.get(a..b).is_some_and(|p| known.contains(p).is_some()) {
                    out.push((t0 + a, t0 + b, "known".into()));
                }
            }
        }
    }
    out
}

fn mask(text: &str, known: &Known) -> String {
    let mut hits = mask_ranges(text, known);
    // Longest first at a start, so a wider range wins over one inside it.
    hits.sort_by_key(|h| (h.0, std::cmp::Reverse(h.1)));
    let (mut out, mut at) = (String::new(), 0);
    for (start, end, kind) in hits {
        if start < at {
            continue;
        }
        out.push_str(text.get(at..start).unwrap_or_default());
        out.push_str(&format!("[{kind}]"));
        at = end;
    }
    out.push_str(text.get(at..).unwrap_or_default());
    out
}

/// Cuts on a character boundary, never inside a UTF-8 sequence.
fn cut(s: &str, max: usize) -> &str {
    s.char_indices()
        .nth(max)
        .map_or(s, |(i, _)| s.get(..i).unwrap_or(s))
}

pub struct Event {
    pub route: Route,
    pub text: String,
    pub day: Option<NaiveDate>,
}

// `text` may hold a secret, so Debug leaves it out.
impl fmt::Debug for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Event")
            .field("route", &self.route)
            .field("day", &self.day)
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
pub enum Found {
    Files(Vec<PathBuf>),
    NotFound,
    Unreadable,
}

fn glob(bases: &[PathBuf], exts: &[&str]) -> Found {
    let mut files = BTreeSet::new();
    let (mut exists, mut unreadable) = (false, false);
    for base in bases {
        if !base.is_dir() {
            continue;
        }
        exists = true;
        for entry in WalkDir::new(base) {
            match entry {
                Ok(e) => {
                    let ext = e.path().extension().and_then(|x| x.to_str()).unwrap_or("");
                    if e.path().is_file() && exts.contains(&ext) {
                        files.insert(e.path().canonicalize().unwrap_or_else(|_| e.into_path()));
                    }
                }
                // Only a failure on the root means the directory cannot be listed at all.
                Err(e) if e.depth() == 0 => unreadable = true,
                Err(_) => {}
            }
        }
    }
    match (exists, unreadable && files.is_empty()) {
        (false, _) => Found::NotFound,
        (true, true) => Found::Unreadable,
        _ => Found::Files(files.into_iter().collect()),
    }
}

pub fn agent_files(agent: Agent, home: &Path, config_dir: Option<&Path>) -> Found {
    match agent {
        Agent::Claude => {
            // Both trees are read, and a symlink to one tree must not list its files twice.
            let bases: Vec<PathBuf> = config_dir
                .into_iter()
                .chain(std::iter::once(home.join(".claude").as_path()))
                .map(|d| d.join("projects"))
                .collect();
            glob(&bases, &["jsonl"])
        }
        Agent::Codex => glob(&[home.join(".codex").join("sessions")], &["jsonl"]),
        Agent::Gemini => glob(&[home.join(".gemini").join("tmp")], &["json", "jsonl"]),
    }
}

fn day_of(v: &Value) -> Option<NaiveDate> {
    ["timestamp", "createTime", "time"]
        .iter()
        .find_map(|k| NaiveDate::parse_from_str(v.get(k)?.as_str()?.get(..10)?, "%Y-%m-%d").ok())
}

fn blocks(content: &Value) -> Vec<&Value> {
    match content {
        Value::Array(a) => a.iter().collect(),
        v => vec![v],
    }
}

fn dump(v: &Value) -> String {
    v.to_string()
}

fn claude_line(
    e: &Value,
    tools: &mut HashMap<String, (String, Option<String>)>,
    f: &mut impl FnMut(Event),
) {
    let day = day_of(e);
    let mut emit = |route, text| f(Event { route, text, day });
    let null = Value::Null;
    let content = e
        .get("message")
        .and_then(|m| m.get("content"))
        .unwrap_or(&null);
    match e.get("type").and_then(Value::as_str) {
        Some("assistant") => {
            for b in blocks(content) {
                if b.get("type").and_then(Value::as_str) != Some("tool_use") {
                    continue;
                }
                let name = b.get("name").and_then(Value::as_str).unwrap_or("tool");
                let cmd = b.get("input").and_then(|i| {
                    ["command", "file_path", "pattern", "url"]
                        .iter()
                        .find_map(|k| i.get(k)?.as_str().filter(|s| !s.is_empty()))
                });
                if let Some(id) = b.get("id").and_then(Value::as_str) {
                    tools.insert(id.into(), (name.into(), cmd.map(Into::into)));
                }
            }
            emit(Route::Assistant, dump(content));
        }
        Some("user") => {
            let results: Vec<&Value> = blocks(content)
                .into_iter()
                .filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_result"))
                .collect();
            if results.is_empty() {
                let text = dump(content);
                let route = if e.get("isMeta").and_then(Value::as_bool) == Some(true) {
                    Route::ToolOutput {
                        tool: "hook".into(),
                        command: None,
                    }
                } else if text.contains("<bash-stdout>") {
                    Route::ToolOutput {
                        tool: "!".into(),
                        command: None,
                    }
                } else {
                    Route::Pasted
                };
                emit(route, text);
            }
            for b in results {
                let (tool, command) = b
                    .get("tool_use_id")
                    .and_then(Value::as_str)
                    .and_then(|id| tools.get(id).cloned())
                    .unwrap_or_else(|| ("tool call".into(), None));
                emit(
                    Route::ToolOutput { tool, command },
                    dump(b.get("content").unwrap_or(&null)),
                );
            }
        }
        // Request copies of messages already scanned; they are a quarter of the bytes.
        Some("api-request" | "api-request-blob" | "api-request-shape" | "last-prompt") => {}
        Some("system")
            if e.get("content")
                .is_some_and(|c| c.to_string().contains("blocked by hook")) =>
        {
            emit(Route::Blocked, dump(e.get("content").unwrap_or(&null)));
        }
        _ => emit(Route::Metadata, dump(e)),
    }
}

/// Every string in a nested document: output-like keys are tool output, the rest the agent's text.
fn generic_walk(key: &str, v: &Value, day: Option<NaiveDate>, f: &mut impl FnMut(Event)) {
    // A message object carries its own date, which beats the one inherited from outside.
    let day = day_of(v).or(day);
    match v {
        Value::String(_) => {
            let route = if matches!(
                key,
                "output" | "stdout" | "stderr" | "result" | "tool_output"
            ) {
                Route::ToolOutput {
                    tool: "unknown".into(),
                    command: None,
                }
            } else {
                Route::Assistant
            };
            f(Event {
                route,
                // JSON-escaped like the Claude path, so one multi-line key has one fingerprint everywhere.
                text: dump(v),
                day,
            });
        }
        Value::Array(a) => a.iter().for_each(|x| generic_walk(key, x, day, f)),
        Value::Object(o) => o.iter().for_each(|(k, x)| generic_walk(k, x, day, f)),
        _ => {}
    }
}

/// Streams one transcript. Returns how many lines or files could not be read.
pub fn for_each_event(agent: Agent, path: &Path, mut f: impl FnMut(Event)) -> usize {
    let Ok(file) = std::fs::File::open(path) else {
        return 1;
    };
    let mut reader = BufReader::new(file);
    let jsonl = path.extension().and_then(|x| x.to_str()) == Some("jsonl");
    let mut bad = 0;
    let mut tools = HashMap::new();
    let mut buf = Vec::new();
    // Gemini's .json files are one document, so they are read whole.
    if !jsonl {
        if reader.read_to_end(&mut buf).is_err() {
            return 1;
        }
        let text = String::from_utf8_lossy(&buf);
        match serde_json::from_str::<Value>(&text) {
            Ok(v) => generic_walk("", &v, None, &mut f),
            Err(_) => f(Event {
                route: Route::Assistant,
                text: text.into_owned(),
                day: None,
            }),
        }
        return 0;
    }
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => return bad + 1,
        }
        let line = String::from_utf8_lossy(&buf);
        if line.trim().is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            bad += 1;
            continue;
        };
        if agent == Agent::Claude {
            claude_line(&v, &mut tools, &mut f);
        } else {
            generic_walk("", &v, day_of(&v), &mut f);
        }
    }
    bad
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn events(agent: Agent, path: &Path) -> (Vec<Event>, usize) {
        let mut v = Vec::new();
        let bad = for_each_event(agent, path, |e| v.push(e));
        (v, bad)
    }

    fn write(dir: &Path, name: &str, body: &[u8]) -> PathBuf {
        let p = dir.join(name);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, body).unwrap();
        p
    }

    const BASH_CALL: &str = r#"{"type":"assistant","timestamp":"2026-12-01T10:00:00Z","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"cat .env"}}]}}"#;
    const BASH_RESULT: &str = r#"{"type":"user","timestamp":"2026-12-01T10:00:01Z","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"hello"}]}}"#;

    #[test]
    fn claude_tool_output_route() {
        let d = tempfile::tempdir().unwrap();
        let p = write(
            d.path(),
            "s.jsonl",
            format!("{BASH_CALL}\n{BASH_RESULT}\n").as_bytes(),
        );
        let (ev, bad) = events(Agent::Claude, &p);
        assert_eq!(bad, 0);
        let out = ev.last().unwrap();
        assert_eq!(
            out.route,
            Route::ToolOutput {
                tool: "Bash".into(),
                command: Some("cat .env".into())
            }
        );
        assert_eq!(
            out.route.describe(&Known::empty()),
            "tool output (Bash: cat .env)"
        );
        assert_eq!(out.day, NaiveDate::from_ymd_opt(2026, 12, 1));
    }

    #[test]
    fn claude_pasted_prompt_route() {
        let d = tempfile::tempdir().unwrap();
        let line = r#"{"type":"user","message":{"content":"please look at this"}}"#;
        let p = write(d.path(), "s.jsonl", line.as_bytes());
        let (ev, _) = events(Agent::Claude, &p);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].route, Route::Pasted);
    }

    #[test]
    fn claude_metadata_and_blocked_routes() {
        let d = tempfile::tempdir().unwrap();
        let body = concat!(
            r#"{"type":"summary","summary":"x"}"#,
            "\n",
            r#"{"type":"system","content":"Stop hook: prompt blocked by hook"}"#,
            "\n",
            r#"{"type":"system","content":"compacted"}"#,
            "\n",
        );
        let p = write(d.path(), "s.jsonl", body.as_bytes());
        let (ev, _) = events(Agent::Claude, &p);
        let routes: Vec<_> = ev.iter().map(|e| e.route.clone()).collect();
        assert_eq!(routes, [Route::Metadata, Route::Blocked, Route::Metadata]);
        assert_eq!(
            Route::Blocked.describe(&Known::empty()),
            "you pasted it, blocked before sending (local copy only)"
        );
        assert_eq!(
            Route::Metadata.describe(&Known::empty()),
            "transcript metadata"
        );
    }

    #[test]
    #[cfg(unix)]
    fn follows_a_symlinked_jsonl() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("home");
        let real = write(d.path(), "elsewhere/a.jsonl", b"{}\n");
        fs::create_dir_all(home.join(".claude/projects/p")).unwrap();
        std::os::unix::fs::symlink(&real, home.join(".claude/projects/p/a.jsonl")).unwrap();
        let Found::Files(files) = agent_files(Agent::Claude, &home, None) else {
            panic!("expected files")
        };
        assert_eq!(files.len(), 1);
    }

    #[test]
    fn skips_broken_lines() {
        let d = tempfile::tempdir().unwrap();
        let body = format!("{BASH_RESULT}\n{{\"type\":\"user\",\"mess\nnot json at all\n");
        let p = write(d.path(), "s.jsonl", body.as_bytes());
        let (ev, bad) = events(Agent::Claude, &p);
        assert_eq!((ev.len(), bad), (1, 2));
    }

    #[test]
    #[cfg(unix)]
    fn dedups_same_tree() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("home");
        write(&home.join(".claude/projects/p"), "a.jsonl", b"{}\n");
        let link = d.path().join("cfg");
        std::os::unix::fs::symlink(home.join(".claude"), &link).unwrap();
        let Found::Files(files) = agent_files(Agent::Claude, &home, Some(&link)) else {
            panic!("expected files")
        };
        assert_eq!(files.len(), 1);
    }

    #[test]
    fn reads_both_claude_trees() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("home");
        write(&home.join(".claude/projects/p"), "a.jsonl", b"{}\n");
        write(&d.path().join("cfg/projects/q"), "b.jsonl", b"{}\n");
        let Found::Files(files) = agent_files(Agent::Claude, &home, Some(&d.path().join("cfg")))
        else {
            panic!("expected files")
        };
        assert_eq!(files.len(), 2);
    }

    #[test]
    fn lossy_utf8() {
        let d = tempfile::tempdir().unwrap();
        let mut body = br#"{"type":"user","message":{"content":"caf"#.to_vec();
        body.push(0xff);
        body.extend_from_slice(b"\"}}\n");
        let p = write(d.path(), "s.jsonl", &body);
        let (ev, bad) = events(Agent::Claude, &p);
        assert_eq!((ev.len(), bad), (1, 0));
    }

    #[test]
    fn codex_and_gemini_generic_walk() {
        let d = tempfile::tempdir().unwrap();
        let line =
            r#"{"timestamp":"2026-12-02T01:00:00Z","payload":{"text":"hi","output":"listing"}}"#;
        let p = write(d.path(), "c.jsonl", line.as_bytes());
        let (ev, _) = events(Agent::Codex, &p);
        assert_eq!(ev.len(), 3); // the timestamp string is walked too
        assert!(
            ev.iter()
                .any(|e| e.route == Route::Assistant && e.text == "\"hi\"")
        );
        assert!(
            ev.iter()
                .any(|e| matches!(e.route, Route::ToolOutput { .. }) && e.text == "\"listing\"")
        );
        assert_eq!(ev[0].day, NaiveDate::from_ymd_opt(2026, 12, 2));
        let g = write(d.path(), "g.json", br#"{"messages":[{"content":"yo"}]}"#);
        let (ev, bad) = events(Agent::Gemini, &g);
        assert_eq!((ev.len(), bad), (1, 0));
        assert_eq!(ev[0].route, Route::Assistant);
    }

    #[test]
    fn codex_multiline_value_is_escaped_like_claude() {
        let d = tempfile::tempdir().unwrap();
        let pem = format!("A=b\n{}\nC", "x".repeat(20));
        let c = serde_json::json!({"payload": {"output": pem}}).to_string();
        let p = write(d.path(), "c.jsonl", c.as_bytes());
        let (ev, _) = events(Agent::Codex, &p);
        assert!(ev.iter().any(|e| e.text.contains("b\\n")));
        assert!(ev.iter().all(|e| !e.text.contains('\n')));
    }

    #[test]
    fn missing_agent_is_not_found() {
        let d = tempfile::tempdir().unwrap();
        assert!(matches!(
            agent_files(Agent::Codex, d.path(), None),
            Found::NotFound
        ));
    }

    #[test]
    fn describe_cuts_on_a_char_boundary() {
        let r = Route::ToolOutput {
            tool: "Bash".into(),
            command: Some("é".repeat(60)),
        };
        assert_eq!(
            r.describe(&Known::empty()),
            format!("tool output (Bash: {})", "é".repeat(40))
        );
    }

    #[test]
    fn describe_masks_a_key_in_the_command() {
        // Built at runtime so no key-shaped literal sits in the source.
        let chars = b"aB3dE5gH7jK9mN1pQ3sT5vW7yZ2bC4eF6hJ8";
        let fake: String = chars
            .iter()
            .cycle()
            .take(36)
            .map(|&c| char::from(c))
            .collect();
        let value = format!("ghp_{fake}");
        let r = Route::ToolOutput {
            tool: "Bash".into(),
            command: Some(format!("curl -u x:{value} h")),
        };
        let d = r.describe(&Known::empty());
        assert!(d.contains("[github]"), "kind marker missing");
        assert!(
            !value
                .as_bytes()
                .windows(12)
                .any(|w| d.contains(std::str::from_utf8(w).unwrap()))
        );
    }

    // An .env value with `?` and `!`, built at runtime, loaded the way a real scan does.
    fn known_with(value: &str) -> (tempfile::TempDir, Known) {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join(".env"), format!("DB_PASS={value}\n")).unwrap();
        let cfg = crate::guard::config::ScanConfig {
            known_sources: vec![d.path().display().to_string()],
            ..Default::default()
        };
        let k = crate::scan::known::load_known(&cfg, d.path());
        (d, k)
    }

    #[test]
    fn describe_masks_a_known_value_the_detector_splits() {
        let value = format!("{}?x!{}", "Qw7rT2yU", "pL9zK4mN");
        let (_d, known) = known_with(&value);
        assert!(!known.is_empty());
        for cmd in [
            format!("curl -u admin:{value} host"),
            format!("psql postgres://u:{value}@h/db"),
            format!("x '{value}' y"),
        ] {
            let r = Route::ToolOutput {
                tool: "Bash".into(),
                command: Some(cmd),
            };
            let d = r.describe(&known);
            assert!(
                !value
                    .as_bytes()
                    .windows(8)
                    .any(|w| d.contains(std::str::from_utf8(w).unwrap())),
                "a window of the value survived"
            );
        }
    }

    #[test]
    fn describe_replaces_control_characters() {
        let r = Route::ToolOutput {
            tool: "Bash".into(),
            command: Some("echo \u{1b}[31mred\u{1b}[0m\nnext".into()),
        };
        let d = r.describe(&Known::empty());
        assert!(!d.chars().any(char::is_control));
        assert!(d.contains("red"));
    }

    #[test]
    fn gemini_json_messages_carry_their_own_day() {
        let d = tempfile::tempdir().unwrap();
        let body = r#"{"messages":[{"timestamp":"2026-12-02T10:00:00Z","content":"a"},{"content":"undated"}]}"#;
        let p = write(d.path(), "s.json", body.as_bytes());
        let (ev, _) = events(Agent::Gemini, &p);
        let dated = ev.iter().find(|e| e.text.contains("\"a\"")).unwrap();
        assert_eq!(dated.day, NaiveDate::from_ymd_opt(2026, 12, 2));
        let undated = ev.iter().find(|e| e.text.contains("undated")).unwrap();
        assert_eq!(undated.day, None);
    }

    #[test]
    fn bang_output_is_not_a_paste() {
        let d = tempfile::tempdir().unwrap();
        let line = r#"{"type":"user","message":{"content":"<bash-stdout>ok</bash-stdout>"}}"#;
        let p = write(d.path(), "s.jsonl", line.as_bytes());
        let (ev, _) = events(Agent::Claude, &p);
        assert_eq!(ev.len(), 1);
        assert_ne!(ev[0].route, Route::Pasted);
        assert_eq!(ev[0].route.describe(&Known::empty()), "you ran it with !");
    }

    #[test]
    fn debug_omits_text() {
        let e = Event {
            route: Route::Pasted,
            text: "needle-text".into(),
            day: None,
        };
        assert!(!format!("{e:?}").contains("needle"));
    }
}
