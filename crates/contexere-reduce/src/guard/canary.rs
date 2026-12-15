//! Canary search: walk a host's transcript, log and config tree and report every
//! place a planted canary value appears, in the encodings a leak can take.
//!
//! Covered: raw, JSON-escaped (`\uXXXX` and the like, read by parsing the line as
//! JSON), percent-encoded (a key in a query string), and base64 of a line that
//! contains it at any byte offset.
//! Not covered: base64 inside base64, gzip or other compression, a canary split
//! across lines, and encodings of the bytes (UTF-16 files).

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::path::{Path, PathBuf};

use walkdir::WalkDir;

const PREFIX: &str = "CONTEXERE_CANARY_";
const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// One place the canary showed up.
#[derive(Debug, PartialEq, Eq)]
pub struct Hit {
    pub path: PathBuf,
    pub line: usize,
    pub encoding: &'static str,
}

/// A fresh canary per run: a recognisable prefix and 32 hex digits from the OS-seeded
/// hasher. Never a real key shape, so no redactor masks it before the search.
pub fn new_canary() -> String {
    let mut out = String::from(PREFIX);
    for _ in 0..2 {
        out.push_str(&format!(
            "{:016x}",
            RandomState::new().build_hasher().finish()
        ));
    }
    out
}

/// Every line under `root` that carries `canary`. Unreadable entries are an error:
/// a search that skipped a file proves nothing.
pub fn find(root: &Path, canary: &str) -> anyhow::Result<Vec<Hit>> {
    let b64 = base64_needles(canary);
    let mut hits = Vec::new();
    for entry in WalkDir::new(root) {
        let entry = entry?;
        if !entry.file_type().is_file() {
            continue;
        }
        let bytes = std::fs::read(entry.path())?;
        for (i, line) in String::from_utf8_lossy(&bytes).lines().enumerate() {
            if let Some(encoding) = match_line(line, canary, &b64) {
                hits.push(Hit {
                    path: entry.path().to_path_buf(),
                    line: i + 1,
                    encoding,
                });
            }
        }
    }
    Ok(hits)
}

fn match_line(line: &str, canary: &str, b64: &[String]) -> Option<&'static str> {
    if line.contains(canary) {
        return Some("raw");
    }
    if b64.iter().any(|n| line.contains(n.as_str())) {
        return Some("base64");
    }
    if percent_decode(line).contains(canary) {
        return Some("percent");
    }
    match serde_json::from_str::<serde_json::Value>(line) {
        Ok(v) if json_has(&v, canary) => Some("json"),
        _ => None,
    }
}

fn json_has(v: &serde_json::Value, canary: &str) -> bool {
    use serde_json::Value::*;
    match v {
        String(s) => s.contains(canary) || percent_decode(s).contains(canary),
        Array(a) => a.iter().any(|x| json_has(x, canary)),
        Object(o) => o
            .iter()
            .any(|(k, x)| k.contains(canary) || json_has(x, canary)),
        _ => false,
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| char::from(c).to_digit(16);
        if b[i] == b'%' && i + 2 < b.len() && hex(b[i + 1]).is_some() && hex(b[i + 2]).is_some() {
            out.push((hex(b[i + 1]).unwrap() * 16 + hex(b[i + 2]).unwrap()) as u8);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The base64 text that is the same whatever precedes or follows the canary: one needle
/// per byte offset mod 3, with the characters shared with neighbouring bytes cut off.
fn base64_needles(canary: &str) -> Vec<String> {
    (0..3usize)
        .map(|shift| {
            let mut data = vec![b' '; shift];
            data.extend_from_slice(canary.as_bytes());
            let full = data.len() / 3;
            let enc: String = data[..full * 3]
                .chunks(3)
                .flat_map(|c| {
                    let n = (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32;
                    (0..4).map(move |k| char::from(B64[(n >> (18 - 6 * k) & 63) as usize]))
                })
                .collect();
            let skip = [0, 2, 3][shift];
            enc.chars().skip(skip).collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn b64(data: &[u8]) -> String {
        let mut s = String::new();
        for c in data.chunks(3) {
            let n = (c[0] as u32) << 16
                | (*c.get(1).unwrap_or(&0) as u32) << 8
                | *c.get(2).unwrap_or(&0) as u32;
            for k in 0..=c.len() {
                s.push(char::from(B64[(n >> (18 - 6 * k) & 63) as usize]));
            }
            s.extend(std::iter::repeat_n('=', 3 - c.len()));
        }
        s
    }

    fn tree(lines: &[(&str, String)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (name, body) in lines {
            let p = dir.path().join(name);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, body).unwrap();
        }
        dir
    }

    #[test]
    fn generates_a_distinct_prefixed_canary_each_run() {
        let (a, b) = (new_canary(), new_canary());
        assert!(a.starts_with(PREFIX) && a.len() == PREFIX.len() + 32);
        assert_ne!(a, b);
    }

    #[test]
    fn reports_zero_hits_on_a_clean_tree() {
        let c = new_canary();
        let dir = tree(&[
            (
                "projects/p/s.jsonl",
                r#"{"type":"user","text":"hello"}"#.into(),
            ),
            (
                "sessions/2026/rollout.jsonl",
                "{\"a\":1}\n{\"b\":\"CONTEXERE_CANARY_other\"}\n".into(),
            ),
            ("settings.json", "{}".into()),
        ]);
        assert!(find(dir.path(), &c).unwrap().is_empty());
    }

    #[test]
    fn finds_the_canary_in_every_encoding_with_path_and_line() {
        let c = new_canary();
        let split = c.replacen('C', "\\u0043", 1);
        let pct = c.replacen('C', "%43", 1);
        let dir = tree(&[
            (
                "projects/p/raw.jsonl",
                format!("{{\"x\":1}}\n{{\"text\":\"key {c}\"}}\n"),
            ),
            (
                "projects/p/json.jsonl",
                format!("{{\"text\":\"{split}\"}}\n"),
            ),
            ("sessions/url.log", format!("GET /v1?api_key={pct}&x=1\n")),
            (
                "sessions/b0.log",
                b64(format!("Authorization: {c}").as_bytes()),
            ),
            (
                "sessions/b1.log",
                format!("x {}", b64(format!("a{c}").as_bytes())),
            ),
            (
                "sessions/b2.log",
                format!("x {}", b64(format!("ab{c}z").as_bytes())),
            ),
        ]);
        let mut got: Vec<_> = find(dir.path(), &c)
            .unwrap()
            .into_iter()
            .map(|h| {
                (
                    h.path
                        .strip_prefix(dir.path())
                        .unwrap()
                        .display()
                        .to_string(),
                    h.line,
                    h.encoding,
                )
            })
            .collect();
        got.sort();
        assert_eq!(
            got,
            vec![
                ("projects/p/json.jsonl".to_string(), 1, "json"),
                ("projects/p/raw.jsonl".to_string(), 2, "raw"),
                ("sessions/b0.log".to_string(), 1, "base64"),
                ("sessions/b1.log".to_string(), 1, "base64"),
                ("sessions/b2.log".to_string(), 1, "base64"),
                ("sessions/url.log".to_string(), 1, "percent"),
            ]
        );
    }
}
