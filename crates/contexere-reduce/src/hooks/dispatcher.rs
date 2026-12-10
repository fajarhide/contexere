use crate::hooks::{post_tool, post_tool_failure, pre_compact, session_end, session_start};
use crate::pipeline::SessionState;
use crate::store::sqlite::Store;
use crate::store::transcript::{Transcript, TranscriptEntry};
use serde::Deserialize;
use std::io::{self, Read};
use std::sync::{Arc, Mutex};

#[derive(Deserialize)]
struct HookPeeker {
    #[serde(rename = "hookEventName", alias = "hook_event_name")]
    hook_event_name: Option<String>,
}

pub fn run(store: Arc<Store>, session: Arc<Mutex<SessionState>>) -> anyhow::Result<()> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let stdin = io::stdin();
        let mut input_str = String::new();
        if stdin
            .take(16 * 1024 * 1024)
            .read_to_string(&mut input_str)
            .is_err()
        {
            return Ok(());
        }

        if input_str.trim().is_empty() {
            return Ok(());
        }

        let out = process_payload(&input_str, store, session);

        if let Some(res) = out {
            println!("{}", res);
        }

        Ok(())
    })) {
        Ok(res) => res,
        // `process_payload` already recorded a handler panic in the transcript (#1217).
        Err(_) => Ok(()),
    }
}

/// Maps a host's own event vocabulary onto the names the handlers match:
/// Cursor's `stop` and `postToolUse` did nothing while doctor said installed
/// (#384). `stop` is Cursor's session flush; the summary upserts per session.
pub fn canonical_event(event: &str) -> &str {
    match event {
        "stop" => "SessionEnd",
        "postToolUse" => "PostToolUse",
        "postToolUseFailure" => "PostToolUseFailure",
        other => other,
    }
}

/// Every decoded string value scrubbed, then re-serialized: inside the raw JSON an
/// assignment no longer starts a line, so a scan of the text misses it (#1214).
fn scrub_payload(input: &str) -> String {
    fn walk(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::String(s) => {
                *s = crate::distillers::system_ops::scrub(s).into_owned();
            }
            serde_json::Value::Array(a) => a.iter_mut().for_each(walk),
            serde_json::Value::Object(o) => o.values_mut().for_each(walk),
            _ => {}
        }
    }
    match serde_json::from_str::<serde_json::Value>(input) {
        Ok(mut v) => {
            walk(&mut v);
            // The text pass too: a field name beside its value is lost in the walk (#1214).
            crate::distillers::system_ops::scrub(&v.to_string()).into_owned()
        }
        Err(_) => crate::distillers::system_ops::scrub(input).into_owned(),
    }
}

pub fn process_payload(
    input_str: &str,
    store: Arc<Store>,
    session: Arc<Mutex<SessionState>>,
) -> Option<String> {
    let peeker: HookPeeker = match serde_json::from_str(input_str) {
        Ok(p) => p,
        Err(_) => return None,
    };

    let event_name = canonical_event(peeker.hook_event_name.as_deref().unwrap_or("PostToolUse"));

    // One write per event (#1217): the entry is saved with its outcome after the
    // handler, merged into the file under a lock, and a handler panic is caught below.
    let mut transcript = {
        let guard = session.lock().unwrap_or_else(|p| p.into_inner());
        let cwd = std::env::current_dir()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| ".".to_string());
        let mut transcript = Transcript::load_or_new(&guard.session_id, &cwd);
        // Hidden before it is kept, as the pipe path does (#1214).
        let scrubbed = scrub_payload(input_str);
        transcript.push_entry(TranscriptEntry::new_hook(event_name, &scrubbed));
        transcript
    };

    let dispatched = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match event_name {
        "SessionStart" => {
            let cfg = session_start::SessionConfig::from_env();
            session_start::process_payload(input_str, store, cfg)
        }
        "BeforeAgentStart" => {
            let cfg = session_start::SessionConfig::from_env();
            session_start::process_before_agent_start_payload(input_str, store, cfg)
        }
        "SessionEnd" => session_end::process_payload(input_str, store, session.clone()),
        "PreCompact" => pre_compact::process_payload(input_str, store, session.clone()),
        "PostToolUseFailure" => {
            post_tool_failure::process_payload(input_str, store, session.clone())
        }
        "FileChanged" => {
            handle_file_changed(input_str, session.clone());
            None
        }
        // No `hookEventName` defaults to PostToolUse; unknown explicit events fall to the wildcard
        // and fail open.
        "PostToolUse" | "ToolResult" => {
            post_tool::process_payload(input_str, Some(store), Some(session.clone()))
        }
        _ => None,
    }));

    let result = match dispatched {
        Ok(result) => result,
        Err(panic) => {
            let _ = transcript.mark_last_failed("process panicked during hook dispatch");
            std::panic::resume_unwind(panic);
        }
    };

    let guard = session.lock().unwrap_or_else(|p| p.into_inner());
    let _ = transcript.finish(result.as_deref().unwrap_or("(no output)"), &guard);

    result
}

/// FileChanged updates the session's hot files.
fn handle_file_changed(input_str: &str, session: Arc<Mutex<SessionState>>) {
    #[derive(serde::Deserialize)]
    struct FileChangedInput {
        #[serde(rename = "filePath", default)]
        file_path: String,
        #[serde(rename = "file_path", default)]
        file_path2: String,
    }
    let Ok(parsed) = serde_json::from_str::<FileChangedInput>(input_str) else {
        return;
    };
    let path = if !parsed.file_path.is_empty() {
        parsed.file_path
    } else {
        parsed.file_path2
    };
    if path.is_empty() {
        return;
    }
    {
        let mut state = session.lock().unwrap_or_else(|p| p.into_inner());
        state.add_hot_file(&path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tempfile::tempdir;

    fn get_store() -> (Arc<Store>, tempfile::TempDir) {
        let dir = tempdir().expect("must succeed");
        let db_path = dir.path().join("omni.db");
        (
            Arc::new(Store::open_path(&db_path).expect("must succeed")),
            dir,
        )
    }

    /// The kept transcript never holds the key the hook hides (#1214).
    #[test]
    fn transcript_holds_no_credential() {
        let (store, _dir) = get_store();
        let tdir = tempdir().expect("tempdir");
        crate::store::transcript::MOCK_TRANSCRIPT_DIR
            .with(|d| *d.borrow_mut() = Some(tdir.path().to_path_buf()));
        let session = Arc::new(Mutex::new(SessionState::new()));
        let key = ["AK", "IA", "IOSFODNN7", "EXAMPLE"].concat();
        let input = json!({
            "hook_event_name": "PostToolUseFailure",
            "tool_name": "Bash",
            "tool_input": { "command": format!("deploy --key {key}") },
            "tool_response": { "stderr": "denied" }
        });
        process_payload(&input.to_string(), store, session);
        let mut saw_file = false;
        for f in std::fs::read_dir(tdir.path()).expect("dir").flatten() {
            saw_file = true;
            let body = std::fs::read_to_string(f.path()).expect("read");
            assert!(!body.contains(&key), "key stored in the transcript");
        }
        assert!(saw_file, "no transcript written");
    }

    /// An assignment inside a decoded string value is hidden too (#1214).
    #[test]
    fn transcript_holds_no_assignment_value() {
        let (store, _dir) = get_store();
        let tdir = tempdir().expect("tempdir");
        crate::store::transcript::MOCK_TRANSCRIPT_DIR
            .with(|d| *d.borrow_mut() = Some(tdir.path().to_path_buf()));
        let session = Arc::new(Mutex::new(SessionState::new()));
        let value = ["canary", "-", "42"].concat();
        let input = json!({
            "hook_event_name": "PostToolUse",
            "tool_name": "Bash",
            "tool_input": { "command": "env" },
            "tool_response": { "stdout": format!("DB_PASS{}={value}\n", "WORD"), "stderr": "" }
        });
        process_payload(&input.to_string(), store, session);
        let mut saw_file = false;
        for f in std::fs::read_dir(tdir.path()).expect("dir").flatten() {
            saw_file = true;
            let body = std::fs::read_to_string(f.path()).expect("read");
            assert!(!body.contains(&value), "assignment value stored");
        }
        assert!(saw_file, "no transcript written");
    }

    /// A structured secret field is hidden too: the key sits beside the value (#1214).
    #[test]
    fn transcript_holds_no_structured_field_value() {
        let (store, _dir) = get_store();
        let tdir = tempdir().expect("tempdir");
        crate::store::transcript::MOCK_TRANSCRIPT_DIR
            .with(|d| *d.borrow_mut() = Some(tdir.path().to_path_buf()));
        let session = Arc::new(Mutex::new(SessionState::new()));
        let value = ["canary", "-", "77"].concat();
        let input = json!({
            "hook_event_name": "PostToolUse",
            "tool_name": "Bash",
            "tool_input": { "command": "login", format!("pass{}", "word"): value },
            "tool_response": { "stdout": "ok", "stderr": "" }
        });
        process_payload(&input.to_string(), store, session);
        let mut saw_file = false;
        for f in std::fs::read_dir(tdir.path()).expect("dir").flatten() {
            saw_file = true;
            let body = std::fs::read_to_string(f.path()).expect("read");
            assert!(!body.contains(&value), "field value stored");
        }
        assert!(saw_file, "no transcript written");
    }

    /// One event writes the transcript once, owner only (#1217).
    #[test]
    fn hook_event_writes_the_transcript_once() {
        let (store, _dir) = get_store();
        let tdir = tempdir().expect("tempdir");
        crate::store::transcript::MOCK_TRANSCRIPT_DIR
            .with(|d| *d.borrow_mut() = Some(tdir.path().to_path_buf()));
        let session = Arc::new(Mutex::new(SessionState::new()));
        let sid = session.lock().expect("lock").session_id.clone();
        let event = json!({
            "hook_event_name": "PostToolUseFailure",
            "tool_name": "Bash",
            "tool_input": { "command": "ls" },
            "tool_response": { "stderr": "denied" }
        })
        .to_string();
        process_payload(&event, store.clone(), session.clone());
        crate::store::transcript::IO_COUNT.with(|c| *c.borrow_mut() = (0, 0, 0));
        process_payload(&event, store, session);
        let (reads, writes, _) = crate::store::transcript::IO_COUNT.with(|c| *c.borrow());
        // The second read is `finish` merging under the lock (#1217).
        assert_eq!((reads, writes), (2, 1));
        let t = Transcript::load(&sid).expect("transcript");
        assert_eq!(t.entries.len(), 2);
        assert!(t.entries.iter().all(|e| !e.is_pending()));
        assert!(t.session_state.is_some());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let path = tdir.path().join(format!("{sid}.json"));
            let mode = std::fs::metadata(path).expect("meta").permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    /// The cap holds through the dispatcher and keeps the newest entry (#1217).
    #[test]
    fn hook_transcript_stops_at_the_entry_cap() {
        let (store, _dir) = get_store();
        let tdir = tempdir().expect("tempdir");
        crate::store::transcript::MOCK_TRANSCRIPT_DIR
            .with(|d| *d.borrow_mut() = Some(tdir.path().to_path_buf()));
        let session = Arc::new(Mutex::new(SessionState::new()));
        let sid = session.lock().expect("lock").session_id.clone();
        let cap = crate::guard::limits::MAX_TRANSCRIPT_ENTRIES;
        for i in 0..cap + 3 {
            let event = json!({
                "hook_event_name": "PostToolUseFailure",
                "tool_name": "Bash",
                "tool_input": { "command": format!("step-{i}") },
                "tool_response": { "stderr": "denied" }
            });
            process_payload(&event.to_string(), store.clone(), session.clone());
        }
        let t = Transcript::load(&sid).expect("transcript");
        assert_eq!(t.entries.len(), cap);
        assert!(t.entries[0].payload.contains("step-3\""));
        assert!(
            t.entries[cap - 1]
                .payload
                .contains(&format!("step-{}\"", cap + 2))
        );
    }

    /// Transcript I/O over a long session. Run with `--ignored --nocapture` (#1217).
    #[test]
    #[ignore]
    fn bench_transcript_io_over_long_session() {
        let (store, _dir) = get_store();
        let tdir = tempdir().expect("tempdir");
        crate::store::transcript::MOCK_TRANSCRIPT_DIR
            .with(|d| *d.borrow_mut() = Some(tdir.path().to_path_buf()));
        let session = Arc::new(Mutex::new(SessionState::new()));
        crate::store::transcript::IO_COUNT.with(|c| *c.borrow_mut() = (0, 0, 0));
        let start = std::time::Instant::now();
        for i in 0..1000 {
            let mut out = format!("build step {i}\n");
            for j in 0..60 {
                out.push_str(&format!("compiling crate_{j} v0.{i}.{j}\n"));
            }
            let input = json!({
                "tool_name": "Bash",
                "tool_input": { "command": format!("cargo build -p c{i}") },
                "tool_response": { "content": out }
            });
            process_payload(&input.to_string(), store.clone(), session.clone());
        }
        let (reads, writes, bytes) = crate::store::transcript::IO_COUNT.with(|c| *c.borrow());
        let file_bytes: u64 = std::fs::read_dir(tdir.path())
            .expect("dir")
            .flatten()
            .map(|f| f.metadata().map(|m| m.len()).unwrap_or(0))
            .sum();
        println!(
            "bench_1217 events=1000 reads={reads} writes={writes} bytes_written={bytes} final_file_bytes={file_bytes} wall_ms={}",
            start.elapsed().as_millis()
        );
    }

    #[test]
    fn routes_post_tool_use_to_correct_handler() {
        let (store, _dir) = get_store();
        let session = Arc::new(Mutex::new(SessionState::new()));

        // Padded past the rewind marker's cost (#271), and not a diff, which passes
        // through untouched (#832): this test is about routing.
        let mut noisy = "build started\nERROR: disk full on node 7\nbuild finished\n".to_string();
        for _ in 0..400 {
            noisy.push_str(" \n");
        }

        let input = json!({
            "tool_name": "Bash",
            "tool_input": { "command": "cargo build" },
            "tool_response": { "content": noisy }
        });

        let out = process_payload(&input.to_string(), store, session);
        assert!(out.is_some());
        assert!(out.expect("must succeed").contains("PostToolUse"));
    }

    #[test]
    fn routes_session_start_to_correct_handler() {
        let (store, _dir) = get_store();
        let mut state = SessionState::new();
        state.add_command("cargo build");
        // Both rows: continuation is scoped by project (#482), and without it `/tmp`
        // on Windows yields no output and the assertion fails only there.
        store.upsert_session(&state);
        store.sync_agent_session(
            &crate::agents::multiagent::detect_agent_id(),
            &state.session_id,
            &crate::agents::multiagent::project_hash("/tmp"),
            &serde_json::to_string(&state).unwrap_or_else(|_| "{}".to_string()),
        );

        let session = Arc::new(Mutex::new(SessionState::new())); // dipatcher state doesn't matter much for SessionStart

        let input = json!({
            "hookEventName": "SessionStart",
            "sessionId": "456",
            "workingDirectory": "/tmp"
        });

        let out = process_payload(&input.to_string(), store, session);

        assert!(out.is_some());
        assert!(
            out.expect("must succeed").contains("SessionStart"),
            "Dispatched output must be SessionStart"
        );
    }

    #[test]
    fn routes_before_agent_start_to_startup_logic() {
        let (store, _dir) = get_store();
        // A recent session to summarise, both rows (#482).
        let mut state = SessionState::new();
        state.add_command("cargo build");
        store.upsert_session(&state);
        store.sync_agent_session(
            &crate::agents::multiagent::detect_agent_id(),
            &state.session_id,
            &crate::agents::multiagent::project_hash("/tmp"),
            &serde_json::to_string(&state).unwrap_or_else(|_| "{}".to_string()),
        );

        let session = Arc::new(Mutex::new(SessionState::new()));

        unsafe {
            std::env::set_var("CONTEXERE_CONTINUE", "1");
        }

        let input = json!({
            "hookEventName": "BeforeAgentStart",
            "sessionId": "pi-disp",
            "workingDirectory": "/tmp"
        });

        let out = process_payload(&input.to_string(), store, session);

        unsafe {
            std::env::remove_var("CONTEXERE_CONTINUE");
        }

        let res = out.expect("must produce output for continued session");
        assert!(res.contains("BeforeAgentStart"));
        assert!(res.contains("systemPromptAddition"));
    }

    #[test]
    fn routes_tool_result_to_post_tool() {
        let (store, _dir) = get_store();
        let session = Arc::new(Mutex::new(SessionState::new()));

        // Padded and not a diff, as in `routes_post_tool_use_to_correct_handler`.
        let mut noisy = "build started\nERROR: disk full on node 7\nbuild finished\n".to_string();
        for _ in 0..400 {
            noisy.push_str(" \n");
        }

        let input = json!({
            "hookEventName": "ToolResult",
            "tool_name": "Bash",
            "tool_input": { "command": "cargo build" },
            "tool_response": { "content": noisy }
        });

        let out = process_payload(&input.to_string(), store, session);
        assert!(out.is_some(), "ToolResult must route to post_tool handler");
    }

    #[test]
    fn ignores_unknown_explicit_hook_event() {
        let (store, _dir) = get_store();
        let session = Arc::new(Mutex::new(SessionState::new()));

        let input = json!({
            "hookEventName": "SomeFutureEvent",
            "tool_name": "Bash",
            "tool_response": { "content": "ignored" }
        });

        let out = process_payload(&input.to_string(), store, session);
        assert!(
            out.is_none(),
            "Unknown explicit hook event must fail open, not silently run post_tool"
        );
    }

    #[test]
    fn routes_pre_compact_to_correct_handler() {
        let (store, _dir) = get_store();
        let session = Arc::new(Mutex::new(SessionState::new()));

        let input = json!({
            "hookEventName": "PreCompact",
            "sessionId": "123",
            "compactionReason": "context_limit_reached"
        });

        // `PreCompact` replies with nothing (#371), so check the snapshot it writes.
        let _ = process_payload(&input.to_string(), store.clone(), session);
        assert_eq!(
            store.search_session_events("123", "PreCompact", 10).len(),
            1,
            "PreCompact must reach its handler, which records rather than replies"
        );
    }
}
