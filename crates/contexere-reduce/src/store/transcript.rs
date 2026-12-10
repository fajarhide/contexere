use anyhow::{Context, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

use crate::pipeline::SessionState;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum EntryKind {
    UserInput,     // Direct user input (pipe mode)
    HookInput,     // Hook payload (post-hook, session-start, etc.)
    PipeInput,     // Pipe stdin input
    DistillResult, // Output after pipeline processing
    Error,         // An error occurred during processing
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum EntryStatus {
    Pending,    // Written to disk, not yet processed
    InProgress, // Processing started
    Completed,  // Processing finished successfully
    Failed,     // Processing failed
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranscriptEntry {
    pub id: String,
    pub ts: i64,
    pub kind: EntryKind,
    pub payload: String,
    pub status: EntryStatus,
    pub result: Option<String>, // Filled when completed
    pub command: Option<String>,
}

impl TranscriptEntry {
    pub fn new(kind: EntryKind, payload: &str, command: Option<&str>) -> Self {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let now = Utc::now();
        let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Self {
            // Unique across overlapping hook processes: `commit` matches entries by id (#1217).
            id: format!("{}-{}-{seq}", now.timestamp_millis(), std::process::id()),
            ts: now.timestamp(),
            kind,
            payload: truncate_payload(payload, 64 * 1024), // max 64KB per entry
            status: EntryStatus::Pending,
            result: None,
            command: command.map(|c| c.to_string()),
        }
    }

    pub fn new_input(input: &str, command: Option<&str>) -> Self {
        Self::new(EntryKind::PipeInput, input, command)
    }

    pub fn new_hook(event_name: &str, payload: &str) -> Self {
        let summary = if payload.len() > 2048 {
            format!(
                "{}... [truncated {} bytes]",
                crate::util::text::safe_slice(payload, 2048),
                payload.len()
            )
        } else {
            payload.to_string()
        };
        Self::new(
            EntryKind::HookInput,
            &format!("[{}] {}", event_name, summary),
            None,
        )
    }

    pub fn is_pending(&self) -> bool {
        matches!(self.status, EntryStatus::Pending | EntryStatus::InProgress)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Transcript {
    pub session_id: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub working_directory: String,
    pub entries: Vec<TranscriptEntry>,
    pub session_state: Option<SessionState>,
}

impl Transcript {
    pub fn new(session_id: &str, working_dir: &str) -> Self {
        let now = Utc::now().timestamp();
        Self {
            session_id: session_id.to_string(),
            created_at: now,
            updated_at: now,
            working_directory: working_dir.to_string(),
            entries: Vec::new(),
            session_state: None,
        }
    }

    /// `None` when missing or corrupt.
    pub fn load(session_id: &str) -> Option<Self> {
        let path = transcript_path(session_id);
        if !path.exists() {
            return None;
        }

        let content = fs::read_to_string(&path).ok()?;
        #[cfg(test)]
        IO_COUNT.with(|c| c.borrow_mut().0 += 1);
        serde_json::from_str(&content).ok()
    }

    pub fn load_or_new(session_id: &str, working_dir: &str) -> Self {
        Self::load(session_id).unwrap_or_else(|| Self::new(session_id, working_dir))
    }

    /// Atomic: tmp file, then rename.
    pub fn save(&self) -> Result<()> {
        let dir = ensure_dir()?;

        let path = dir.join(format!("{}.json", self.session_id));
        let tmp_path = dir.join(format!("{}.json.tmp", self.session_id));

        let json = serde_json::to_string_pretty(self).context("Failed to serialize transcript")?;

        write_owner_only(&tmp_path, &json).context("Failed to write transcript tmp file")?;
        #[cfg(test)]
        IO_COUNT.with(|c| {
            let mut c = c.borrow_mut();
            c.1 += 1;
            c.2 += json.len();
        });
        fs::rename(&tmp_path, &path).context("Failed to rename transcript file")?;

        Ok(())
    }

    pub fn append_entry(&mut self, entry: TranscriptEntry) -> Result<()> {
        self.push_entry(entry);
        self.save()
    }

    /// Adds an entry in memory, dropping the oldest past `MAX_TRANSCRIPT_ENTRIES` (#1217).
    pub fn push_entry(&mut self, entry: TranscriptEntry) {
        self.updated_at = Utc::now().timestamp();
        self.entries.push(entry);
        self.apply_cap();
    }

    fn apply_cap(&mut self) {
        let over = self
            .entries
            .len()
            .saturating_sub(crate::guard::limits::MAX_TRANSCRIPT_ENTRIES);
        self.entries.drain(..over);
    }

    pub fn mark_last_completed(&mut self, result: &str) -> Result<()> {
        self.settle_last(EntryStatus::Completed, truncate_payload(result, 32 * 1024));
        self.save()
    }

    /// Marks the last pending entry completed and snapshots the state, in one save (#1217).
    pub fn finish(&mut self, result: &str, state: &SessionState) -> Result<()> {
        let entry = self.settle_last(EntryStatus::Completed, truncate_payload(result, 32 * 1024));
        self.commit(entry, Some(state))
    }

    pub fn mark_last_failed(&mut self, error: &str) -> Result<()> {
        let entry = self.settle_last(EntryStatus::Failed, error.to_string());
        self.commit(entry, None)
    }

    /// Settles the last pending entry and returns a copy of it.
    fn settle_last(&mut self, status: EntryStatus, result: String) -> Option<TranscriptEntry> {
        self.updated_at = Utc::now().timestamp();
        let entry = self.entries.iter_mut().rev().find(|e| e.is_pending())?;
        entry.status = status;
        entry.result = Some(result);
        Some(entry.clone())
    }

    /// Writes this event's entry and snapshot into the copy on disk, under a lock: a hook
    /// that saved while ours ran keeps its entry instead of losing it to our stale copy (#1217).
    fn commit(
        &mut self,
        entry: Option<TranscriptEntry>,
        state: Option<&SessionState>,
    ) -> Result<()> {
        let dir = ensure_dir()?;
        let lock = open_lock(&dir.join(format!("{}.json.lock", self.session_id)))
            .context("Failed to open transcript lock")?;
        lock.lock().context("Failed to lock transcript")?;
        let mut merged = match Self::load(&self.session_id) {
            Some(mut disk) => {
                if let Some(entry) = entry {
                    match disk.entries.iter_mut().find(|e| e.id == entry.id) {
                        Some(e) => *e = entry,
                        None => disk.entries.push(entry),
                    }
                }
                disk
            }
            None => self.clone(),
        };
        if let Some(state) = state {
            merged.session_state = Some(state.clone());
        }
        merged.updated_at = Utc::now().timestamp();
        merged.apply_cap();
        merged.save()?;
        *self = merged;
        Ok(())
    }

    pub fn pending_count(&self) -> usize {
        self.entries.iter().filter(|e| e.is_pending()).count()
    }

    pub fn snapshot_state(&mut self, state: &SessionState) -> Result<()> {
        self.session_state = Some(state.clone());
        self.updated_at = Utc::now().timestamp();
        self.save()
    }

    pub fn interrupted_summary(&self) -> String {
        let pending = self.pending_count();
        let last_input = self
            .entries
            .iter()
            .rev()
            .find(|e| matches!(e.kind, EntryKind::PipeInput | EntryKind::UserInput))
            .map(|e| {
                if e.payload.len() > 60 {
                    format!("{}...", crate::util::text::safe_slice(&e.payload, 57))
                } else {
                    e.payload.clone()
                }
            })
            .unwrap_or_else(|| "unknown".to_string());

        let age_mins = (Utc::now().timestamp() - self.updated_at) / 60;
        let age_str = if age_mins < 60 {
            format!("{}m ago", age_mins)
        } else {
            format!("{}h ago", age_mins / 60)
        };

        format!(
            "Session {} ({}, {} pending): last input: {}",
            crate::util::text::safe_slice(&self.session_id, 12),
            age_str,
            pending,
            last_input,
        )
    }
}

/// Transcripts with pending entries, most recent first.
pub fn find_pending() -> Option<Transcript> {
    let dir = transcripts_dir();
    if !dir.exists() {
        return None;
    }

    let mut candidates: Vec<(i64, PathBuf)> = Vec::new();

    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "json")
                && !path.to_string_lossy().ends_with(".tmp")
            {
                let modified = fs::metadata(&path)
                    .and_then(|m| m.modified())
                    .map(|t| {
                        t.duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_secs() as i64)
                            .unwrap_or(0)
                    })
                    .unwrap_or(0);
                candidates.push((modified, path));
            }
        }
    }

    candidates.sort_by_key(|a| std::cmp::Reverse(a.0));

    for (_, path) in candidates {
        if let Ok(content) = fs::read_to_string(&path)
            && let Ok(transcript) = serde_json::from_str::<Transcript>(&content)
            && transcript.pending_count() > 0
        {
            return Some(transcript);
        }
    }

    None
}

pub fn list_recent(limit: usize) -> Vec<Transcript> {
    let dir = transcripts_dir();
    if !dir.exists() {
        return Vec::new();
    }

    let mut candidates: Vec<(i64, PathBuf)> = Vec::new();

    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "json")
                && !path.to_string_lossy().ends_with(".tmp")
            {
                let modified = fs::metadata(&path)
                    .and_then(|m| m.modified())
                    .map(|t| {
                        t.duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_secs() as i64)
                            .unwrap_or(0)
                    })
                    .unwrap_or(0);
                candidates.push((modified, path));
            }
        }
    }

    candidates.sort_by_key(|a| std::cmp::Reverse(a.0));

    let mut out = Vec::new();
    for (_, path) in candidates.into_iter().take(limit) {
        if let Ok(content) = fs::read_to_string(&path)
            && let Ok(transcript) = serde_json::from_str::<Transcript>(&content)
        {
            out.push(transcript);
        }
    }
    out
}

pub fn cleanup_old(days: u32) {
    let dir = transcripts_dir();
    if !dir.exists() {
        return;
    }

    let threshold = Utc::now().timestamp() - (days as i64 * 86400);

    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "json" || e == "tmp") {
                // The recorded timestamp, else the file mtime.
                let should_delete = if let Ok(content) = fs::read_to_string(&path) {
                    serde_json::from_str::<Transcript>(&content)
                        .map(|t| t.updated_at < threshold)
                        .unwrap_or(true) // corrupt file, delete
                } else {
                    fs::metadata(&path)
                        .and_then(|m| m.modified())
                        .map(|t| {
                            t.duration_since(std::time::UNIX_EPOCH)
                                .map(|d| (d.as_secs() as i64) < threshold)
                                .unwrap_or(true)
                        })
                        .unwrap_or(true)
                };

                if should_delete {
                    let _ = fs::remove_file(&path);
                    let _ = fs::remove_file(path.with_extension("json.lock"));
                }
            }
        }
    }
}

#[cfg(test)]
thread_local! {
    pub static MOCK_TRANSCRIPT_DIR: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
    /// Transcript reads, writes and bytes written on this thread (#1217).
    pub static IO_COUNT: std::cell::RefCell<(usize, usize, usize)> = const { std::cell::RefCell::new((0, 0, 0)) };
}

/// The transcripts directory, created owner only before any content lands (#1214).
fn ensure_dir() -> Result<PathBuf> {
    let dir = transcripts_dir();
    let created = !dir.exists();
    fs::create_dir_all(&dir).context("Failed to create transcripts directory")?;
    // A directory the user pointed CONTEXERE_TRANSCRIPT_DIR at and that already existed
    // is theirs to configure.
    if created || dir == crate::paths::data_home().join("transcripts") {
        let _ = crate::paths::restrict_to_owner(&dir);
    }
    Ok(dir)
}

/// The lock file beside a transcript; never truncated, it only carries the lock (#1217).
fn open_lock(path: &std::path::Path) -> std::io::Result<fs::File> {
    let mut opts = fs::OpenOptions::new();
    opts.create(true).truncate(false).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    opts.open(path)
}

fn transcripts_dir() -> PathBuf {
    #[cfg(test)]
    if let Some(mock) = MOCK_TRANSCRIPT_DIR.with(|d| d.borrow().clone()) {
        return mock;
    }

    if let Ok(custom) = std::env::var("CONTEXERE_TRANSCRIPT_DIR") {
        return PathBuf::from(custom);
    }
    crate::paths::data_home().join("transcripts")
}

/// Created 0600 from the start, so the content is never readable by others (#1214).
#[cfg(unix)]
fn write_owner_only(path: &std::path::Path, content: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    // A stale tmp keeps its old mode when reopened, so it goes first (#1214).
    match fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(content.as_bytes())
}

#[cfg(not(unix))]
fn write_owner_only(path: &std::path::Path, content: &str) -> std::io::Result<()> {
    fs::write(path, content)
}

fn transcript_path(session_id: &str) -> PathBuf {
    transcripts_dir().join(format!("{}.json", session_id))
}

fn truncate_payload(payload: &str, max_bytes: usize) -> String {
    if payload.len() <= max_bytes {
        payload.to_string()
    } else {
        format!(
            "{}... [truncated, {} total bytes]",
            crate::util::text::safe_slice(payload, max_bytes),
            payload.len()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn setup_test_dir() -> tempfile::TempDir {
        let dir = tempdir().unwrap();
        MOCK_TRANSCRIPT_DIR.with(|d| *d.borrow_mut() = Some(dir.path().to_path_buf()));
        dir
    }

    #[test]
    fn new_transcript_has_correct_fields() {
        let t = Transcript::new("sess_123", "/tmp/project");
        assert_eq!(t.session_id, "sess_123");
        assert_eq!(t.working_directory, "/tmp/project");
        assert!(t.entries.is_empty());
        assert!(t.session_state.is_none());
        assert!(t.created_at > 0);
    }

    #[test]
    fn input_entry_creates_pending_status() {
        let entry = TranscriptEntry::new_input("ls -la output here", Some("ls"));
        assert_eq!(entry.kind, EntryKind::PipeInput);
        assert_eq!(entry.status, EntryStatus::Pending);
        assert!(entry.is_pending());
        assert_eq!(entry.command, Some("ls".to_string()));
        assert_eq!(entry.payload, "ls -la output here");
    }

    #[test]
    fn hook_entry_truncates_large_payload() {
        let large = "x".repeat(5000);
        let entry = TranscriptEntry::new_hook("PostToolUse", &large);
        assert_eq!(entry.kind, EntryKind::HookInput);
        assert!(entry.payload.contains("[PostToolUse]"));
        assert!(entry.payload.contains("truncated"));
    }

    /// The transcript dir and file are owner only (#1214).
    #[cfg(unix)]
    #[test]
    fn saved_transcript_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = setup_test_dir();
        let made = dir.path().join("made");
        MOCK_TRANSCRIPT_DIR.with(|d| *d.borrow_mut() = Some(made.clone()));
        let mut t = Transcript::new("perm_1", "/project");
        t.append_entry(TranscriptEntry::new_input("x", None))
            .unwrap();
        let mode = |p: &std::path::Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&made), 0o700, "a directory we created");
        assert_eq!(mode(&made.join("perm_1.json")), 0o600);
    }

    /// A directory that already existed and is not the default is left as it was.
    #[cfg(unix)]
    #[test]
    fn existing_custom_dir_keeps_its_mode() {
        use std::os::unix::fs::PermissionsExt;
        let dir = setup_test_dir();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
        let mut t = Transcript::new("perm_2", "/project");
        t.append_entry(TranscriptEntry::new_input("x", None))
            .unwrap();
        let mode = fs::metadata(dir.path()).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
    }

    /// A stale world-readable tmp from an interrupted save does not leak its mode.
    #[cfg(unix)]
    #[test]
    fn stale_tmp_does_not_keep_its_mode() {
        use std::os::unix::fs::PermissionsExt;
        let dir = setup_test_dir();
        let tmp = dir.path().join("perm_3.json.tmp");
        fs::write(&tmp, "old").unwrap();
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o644)).unwrap();
        Transcript::new("perm_3", "/project").save().unwrap();
        let mode = fs::metadata(dir.path().join("perm_3.json"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }

    /// The tmp file is 0600 when written, not tightened afterwards.
    #[cfg(unix)]
    #[test]
    fn owner_only_write_is_0600_from_creation() {
        use std::os::unix::fs::PermissionsExt;
        let dir = setup_test_dir();
        let p = dir.path().join("t.tmp");
        write_owner_only(&p, "x").unwrap();
        assert_eq!(
            fs::metadata(&p).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn save_and_load_roundtrip_works() {
        let _dir = setup_test_dir();

        let mut t = Transcript::new("roundtrip_1", "/project");
        let entry = TranscriptEntry::new_input("git status", Some("git"));
        t.append_entry(entry).unwrap();

        let loaded = Transcript::load("roundtrip_1").unwrap();
        assert_eq!(loaded.session_id, "roundtrip_1");
        assert_eq!(loaded.entries.len(), 1);
        assert_eq!(loaded.entries[0].payload, "git status");
    }

    #[test]
    fn atomic_write_prevents_corruption() {
        let _dir = setup_test_dir();

        let t = Transcript::new("atomic_1", "/project");
        t.save().unwrap();

        let tmp_path = transcripts_dir().join("atomic_1.json.tmp");
        assert!(!tmp_path.exists());

        let main_path = transcripts_dir().join("atomic_1.json");
        assert!(main_path.exists());
    }

    #[test]
    fn marks_last_entry_as_completed() {
        let _dir = setup_test_dir();

        let mut t = Transcript::new("complete_1", "/project");
        t.append_entry(TranscriptEntry::new_input("input1", None))
            .unwrap();
        t.append_entry(TranscriptEntry::new_input("input2", None))
            .unwrap();

        t.mark_last_completed("result for input2").unwrap();

        assert_eq!(t.entries[0].status, EntryStatus::Pending);
        assert_eq!(t.entries[1].status, EntryStatus::Completed);
        assert_eq!(t.entries[1].result, Some("result for input2".to_string()));
    }

    #[test]
    fn marks_last_entry_as_failed() {
        let _dir = setup_test_dir();

        let mut t = Transcript::new("fail_1", "/project");
        t.append_entry(TranscriptEntry::new_input("bad input", None))
            .unwrap();

        t.mark_last_failed("pipeline error: out of memory").unwrap();

        assert_eq!(t.entries[0].status, EntryStatus::Failed);
        assert!(
            t.entries[0]
                .result
                .as_ref()
                .unwrap()
                .contains("out of memory")
        );
    }

    #[test]
    fn counts_pending_entries_correctly() {
        let mut t = Transcript::new("count_1", "/project");
        assert_eq!(t.pending_count(), 0);

        t.entries.push(TranscriptEntry::new_input("a", None));
        t.entries.push(TranscriptEntry::new_input("b", None));
        assert_eq!(t.pending_count(), 2);

        t.entries[0].status = EntryStatus::Completed;
        assert_eq!(t.pending_count(), 1);

        t.entries[1].status = EntryStatus::Failed;
        assert_eq!(t.pending_count(), 0);
    }

    #[test]
    fn find_pending_returns_none_when_empty() {
        let _dir = setup_test_dir();
        assert!(find_pending().is_none());
    }

    #[test]
    fn find_pending_identifies_interrupted_sessions() {
        let _dir = setup_test_dir();

        let mut t = Transcript::new("interrupted_1", "/project");
        t.append_entry(TranscriptEntry::new_input("pending work", None))
            .unwrap();

        let found = find_pending();
        assert!(found.is_some());
        assert_eq!(found.unwrap().session_id, "interrupted_1");
    }

    #[test]
    fn find_pending_skips_completed_sessions() {
        let _dir = setup_test_dir();

        let mut t = Transcript::new("done_1", "/project");
        t.append_entry(TranscriptEntry::new_input("done work", None))
            .unwrap();
        t.mark_last_completed("result").unwrap();

        assert!(find_pending().is_none());
    }

    #[test]
    fn load_or_new_creates_missing_transcripts() {
        let _dir = setup_test_dir();

        let t = Transcript::load_or_new("new_session", "/project");
        assert_eq!(t.session_id, "new_session");
        assert!(t.entries.is_empty());
    }

    #[test]
    fn load_or_new_loads_existing_transcripts() {
        let _dir = setup_test_dir();

        let mut original = Transcript::new("existing_1", "/project");
        original
            .append_entry(TranscriptEntry::new_input("existing", None))
            .unwrap();

        let loaded = Transcript::load_or_new("existing_1", "/other");
        assert_eq!(loaded.entries.len(), 1);
        assert_eq!(loaded.working_directory, "/project"); // Original dir preserved
    }

    #[test]
    fn cleanup_removes_stale_transcripts() {
        let _dir = setup_test_dir();

        let mut t = Transcript::new("old_1", "/project");
        t.updated_at = Utc::now().timestamp() - (10 * 86400); // 10 days ago
        t.save().unwrap();

        let fresh = Transcript::new("fresh_1", "/project");
        fresh.save().unwrap();

        cleanup_old(7); // Keep last 7 days

        assert!(Transcript::load("old_1").is_none());
        assert!(Transcript::load("fresh_1").is_some());
    }

    #[test]
    fn lists_recent_transcripts() {
        let _dir = setup_test_dir();

        let t1 = Transcript::new("list_a", "/project");
        t1.save().unwrap();

        let t2 = Transcript::new("list_b", "/project");
        t2.save().unwrap();

        let recent = list_recent(10);
        assert_eq!(recent.len(), 2);
        let ids: Vec<&str> = recent.iter().map(|t| t.session_id.as_str()).collect();
        assert!(ids.contains(&"list_a"));
        assert!(ids.contains(&"list_b"));
    }

    #[test]
    fn formats_interrupted_summary() {
        let mut t = Transcript::new("summary_1", "/project");
        t.entries
            .push(TranscriptEntry::new_input("cargo test --all", None));

        let summary = t.interrupted_summary();
        assert!(summary.contains("summary_1"));
        assert!(summary.contains("1 pending"));
        assert!(summary.contains("cargo test --all"));
    }

    #[test]
    fn snapshots_state_persists() {
        let _dir = setup_test_dir();

        let mut t = Transcript::new("state_1", "/project");
        let mut state = SessionState::new();
        state.inferred_task = Some("fixing tests".to_string());

        t.snapshot_state(&state).unwrap();

        let loaded = Transcript::load("state_1").unwrap();
        assert!(loaded.session_state.is_some());
        assert_eq!(
            loaded.session_state.unwrap().inferred_task,
            Some("fixing tests".to_string())
        );
    }

    /// Past the cap the oldest entries go and the newest stay (#1217).
    #[test]
    fn push_entry_drops_the_oldest_past_the_cap() {
        let cap = crate::guard::limits::MAX_TRANSCRIPT_ENTRIES;
        let mut t = Transcript::new("cap_1", "/project");
        for i in 0..cap + 5 {
            t.push_entry(TranscriptEntry::new_input(&format!("in{i}"), None));
        }
        assert_eq!(t.entries.len(), cap);
        assert_eq!(t.entries[0].payload, "in5");
        assert_eq!(t.entries[cap - 1].payload, format!("in{}", cap + 4));
    }

    /// Two overlapping hooks both keep their entry: A loads, B loads and finishes, then A
    /// finishes from its stale copy (#1217).
    #[test]
    fn overlapping_finishes_keep_both_entries() {
        let _dir = setup_test_dir();
        let state = SessionState::new();
        let mut a = Transcript::load_or_new("overlap_1", "/project");
        a.push_entry(TranscriptEntry::new_input("from a", None));
        let mut b = Transcript::load_or_new("overlap_1", "/project");
        b.push_entry(TranscriptEntry::new_input("from b", None));
        b.finish("b done", &state).unwrap();
        a.finish("a done", &state).unwrap();
        let t = Transcript::load("overlap_1").unwrap();
        let results: Vec<_> = t.entries.iter().map(|e| e.result.as_deref()).collect();
        assert_eq!(t.entries.len(), 2);
        assert!(results.contains(&Some("a done")));
        assert!(results.contains(&Some("b done")));
    }

    /// `finish` marks the entry and snapshots the state in one write (#1217).
    #[test]
    fn finish_completes_and_snapshots_in_one_save() {
        let _dir = setup_test_dir();
        let mut t = Transcript::new("finish_1", "/project");
        t.push_entry(TranscriptEntry::new_input("in", None));
        let mut state = SessionState::new();
        state.inferred_task = Some("task".to_string());
        IO_COUNT.with(|c| *c.borrow_mut() = (0, 0, 0));
        t.finish("out", &state).unwrap();
        assert_eq!(IO_COUNT.with(|c| c.borrow().1), 1);
        let loaded = Transcript::load("finish_1").unwrap();
        assert_eq!(loaded.entries[0].status, EntryStatus::Completed);
        assert_eq!(loaded.entries[0].result.as_deref(), Some("out"));
        assert!(loaded.session_state.is_some());
    }

    #[test]
    fn truncate_payload_preserves_short_strings() {
        let short = "hello world";
        assert_eq!(truncate_payload(short, 1024), short);
    }

    #[test]
    fn truncate_payload_truncates_long_strings() {
        let long = "x".repeat(2000);
        let truncated = truncate_payload(&long, 100);
        assert!(truncated.len() < 200);
        assert!(truncated.contains("truncated"));
        assert!(truncated.contains("2000 total bytes"));
    }
}
