use colored::Colorize;

pub mod checker;
pub mod claude;
pub mod cline;
pub mod codex;
pub mod cursor;
pub mod gemini;
pub mod hermes;
pub mod mcp_host;
pub mod multiagent;
pub mod openclaw;
pub mod output;
pub mod pi;
pub(crate) mod probe;

pub use claude::ClaudeIntegration;
pub use cline::ClineIntegration;
pub use codex::CodexIntegration;
pub use cursor::CursorIntegration;
pub use gemini::GeminiIntegration;
pub use hermes::HermesIntegration;
pub use openclaw::OpenClawIntegration;
pub use pi::PiIntegration;

/// Reports a `doctor --fix` repair honestly. Printing `[FIXED]` regardless let
/// an unwritable home pass as healthy with zero warnings (#386).
pub fn report_fix(
    field: &str,
    what: &str,
    outcome: anyhow::Result<()>,
    warnings: &mut Vec<String>,
) -> bool {
    match outcome {
        Ok(()) => {
            crate::agent_report!(
                "   {:<15} {}",
                field.bright_black(),
                format!("[FIXED] {what}").green().bold()
            );
            true
        }
        Err(e) => {
            crate::agent_report!(
                "   {:<15} {}",
                field.bright_black(),
                format!("[FAILED] {what}: {e}").red().bold()
            );
            warnings.push(format!("Could not repair {field} {what}: {e}"));
            false
        }
    }
}

pub trait AgentIntegration {
    /// CLI identifier used in `--[id]`, e.g. `codex`.
    fn id(&self) -> &'static str;

    fn name(&self) -> &'static str;

    fn install(&self, exe_path: &str) -> anyhow::Result<()>;

    fn uninstall(&self) -> anyhow::Result<()>;

    /// Returns `true` if healthy, or repaired when `fix_mode` is set.
    fn doctor_check(&self, fix_mode: bool, warnings: &mut Vec<String>) -> bool;

    /// What this host lets OMNI do to the bytes the model reads. Defaults to
    /// `McpOnly` so an integration has to claim distillation: installed hooks are
    /// not the host calling them (#351).
    fn tier(&self) -> Tier {
        Tier::McpOnly
    }

    /// The file holding this host's own MCP servers and the key they sit under,
    /// for `contexere carry list` (#1092). `None` for a host we cannot read yet.
    fn mcp_config(&self) -> Option<(std::path::PathBuf, &'static str)> {
        None
    }

    /// Whether the host itself is on this machine, judged by the directory its
    /// config lives in, so `doctor --json` can tell "not installed" from "broken"
    /// (#1177). A host with no known config path counts as present.
    fn present(&self) -> bool {
        self.mcp_config()
            .and_then(|(path, _)| path.parent().map(|p| p.is_dir()))
            .unwrap_or(true)
    }
}

/// How much of OMNI's job a host permits, stated once for `doctor` and the README.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    /// The host applies OMNI's rewrite to its own built-in tools.
    Full,
    /// The host cannot rewrite built-in output, but `contexere_run` returns distilled
    /// bytes and the installed rule steers the agent to it.
    HandoffFirst,
    /// Memory, recall and session state only.
    McpOnly,
}

impl Tier {
    /// The tier alone, for the per-host line; `label()` once would repeat ten
    /// times on ten MCP-only hosts (#426).
    pub fn name(self) -> &'static str {
        match self {
            Tier::Full => "Full",
            Tier::HandoffFirst => "Handoff-first",
            Tier::McpOnly => "MCP-only",
        }
    }

    /// What the tier means, printed as a legend beside `name()`. Keep each under 45
    /// columns or the legend wraps.
    pub fn label(self) -> &'static str {
        match self {
            Tier::Full => "model-facing distill active",
            Tier::HandoffFirst => "only contexere_run output is shortened",
            // The host's own tool output is still never rewritten (#686).
            Tier::McpOnly => "memory and state; only contexere_run distils",
        }
    }
}

/// The key a host registers our MCP server under.
pub(crate) const SERVER_KEY: &str = "contexere";

/// A host's JSON config to edit: `{}` when absent or empty. A file that does not
/// parse is an error, because the caller writes back what it gets and everything
/// in that file, comments allowed by Zed and VS Code included, would go (#972).
pub(crate) fn read_json_config(path: &std::path::Path) -> anyhow::Result<serde_json::Value> {
    let content = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.into()),
    };
    if content.trim().is_empty() {
        return Ok(serde_json::json!({}));
    }
    serde_json::from_str(&content).map_err(|e| {
        anyhow::anyhow!(
            "{} is not plain JSON ({e}), so it was left alone. Add the entry by hand, or remove the comments and run this again.",
            path.display()
        )
    })
}

/// True when an MCP `command` (the binary alone, args are stored apart, so a
/// path may hold spaces) is the omni binary, by file name and not by substring.
pub(crate) fn runs_omni_binary(command: &str) -> bool {
    crate::legacy::file_name_is_omni(command)
}

/// A hook or server command of ours under either name. `omni` is the same
/// binary through the rename, so `contexere init` replaces what an omni install
/// wrote instead of leaving it beside ours to run twice (#876).
pub(crate) fn names_us(command: &str) -> bool {
    command.contains("contexere") || command.contains("omni")
}

/// Writes a host's config file: backed up once, then replaced whole or not at
/// all (#1006). A crash mid-write left a truncated file the host refused, and a
/// backup taken on every run held our own previous edit by the second `init`.
pub(crate) fn write_config(
    path: impl AsRef<std::path::Path>,
    contents: impl AsRef<[u8]>,
) -> std::io::Result<()> {
    let path = resolve_links(path.as_ref())?;
    if plan_record(&path, contents.as_ref()) {
        return Ok(());
    }
    let sibling = |suffix: &str| {
        let mut name = path.clone().into_os_string();
        name.push(suffix);
        std::path::PathBuf::from(name)
    };
    let backup = sibling(".bak");
    // Only the first copy is the user's own file.
    if path.exists() && !backup.exists() {
        std::fs::copy(&path, &backup)?;
    }
    let tmp = sibling(&format!(".tmp{}", std::process::id()));
    let written = (|| {
        use std::io::Write;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        // Owner-only from the first byte: the config may hold a credential, and the
        // original's mode is applied only after the write (review of #1029).
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options.open(&tmp)?.write_all(contents.as_ref())?;
        if let Ok(meta) = std::fs::metadata(&path) {
            std::fs::set_permissions(&tmp, meta.permissions())?;
        }
        std::fs::rename(&tmp, &path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// What `init --plan` collected: a host config's first-seen and latest bytes, in
/// write order, plus actions that are not file writes.
#[derive(Default)]
struct Plan {
    files: Vec<(std::path::PathBuf, Option<String>, String)>,
    notes: Vec<String>,
    /// Paths an installer read, so a file it leaves alone still counts as its own.
    reads: Vec<std::path::PathBuf>,
    /// Paths that read as empty, so an install gets past a file it cannot parse.
    blank: Vec<std::path::PathBuf>,
}

thread_local! {
    // Thread-local so a plan in one test never swallows another test's writes.
    static PLAN: std::cell::RefCell<Option<Plan>> = const { std::cell::RefCell::new(None) };
}

/// Starts planning on this thread: `write_config`, `create_dir_all`,
/// `remove_dir_all` and `plan_note` record instead of touching the disk.
pub(crate) fn plan_begin() {
    PLAN.with(|p| *p.borrow_mut() = Some(Plan::default()));
}

/// What a read of `path` sees while planning: an earlier planned write, so an
/// install that writes a file twice builds on its own first edit as the real one
/// does. `None` outside a plan or for an untouched path.
fn planned_text(path: &std::path::Path) -> Option<String> {
    let path = resolve_links(path).ok()?;
    PLAN.with(|p| {
        let p = p.borrow();
        let plan = p.as_ref()?;
        let planned = plan.files.iter().find(|(known, _, _)| *known == path);
        match planned {
            Some((_, _, new)) => Some(new.clone()),
            None => plan.blank.contains(&path).then(String::new),
        }
    })
}

/// `std::fs` for the agent installers: reads see planned writes (`planned_text`).
pub(crate) mod fs {
    pub use std::fs::*;

    pub fn read_to_string(path: impl AsRef<std::path::Path>) -> std::io::Result<String> {
        super::plan_read(path.as_ref());
        match super::planned_text(path.as_ref()) {
            Some(text) => Ok(text),
            None => std::fs::read_to_string(path),
        }
    }
}

fn plan_read(path: &std::path::Path) {
    if let Ok(path) = resolve_links(path) {
        PLAN.with(|p| {
            if let Some(plan) = p.borrow_mut().as_mut() {
                plan.reads.push(path);
            }
        });
    }
}

/// Ends planning; per file its old text (`None` when new), new text, and the notes.
#[allow(clippy::type_complexity)]
pub(crate) fn plan_end() -> (
    Vec<(std::path::PathBuf, Option<String>, String)>,
    Vec<String>,
) {
    let plan = PLAN.with(|p| p.borrow_mut().take()).unwrap_or_default();
    (plan.files, plan.notes)
}

/// Like `plan_begin`, but each `(path, text)` already reads as that text, so an
/// install runs over a backup without touching the disk.
fn plan_begin_over(seeds: Vec<(std::path::PathBuf, String)>) {
    plan_begin();
    PLAN.with(|p| {
        if let Some(plan) = p.borrow_mut().as_mut() {
            plan.files = seeds
                .into_iter()
                .map(|(path, text)| (path, Some(text.clone()), text))
                .collect();
        }
    });
}

/// What a planned install wrote and read.
type PlannedInstall = (
    Vec<(std::path::PathBuf, Option<String>, String)>,
    Vec<std::path::PathBuf>,
);

/// Most files one install is retried past.
const MAX_BLANKED_FILES: usize = 8;

/// Runs `install` as a plan over `seeds` and returns what it recorded. A file the
/// install cannot parse is read as empty on the next try, so it cannot hide the
/// host's other files; a panic is caught the same way. Reports are discarded.
fn planned_install(
    agent: &dyn AgentIntegration,
    exe_path: &str,
    seeds: &[(std::path::PathBuf, String)],
) -> PlannedInstall {
    let mut blank = Vec::new();
    let mut written: Vec<(std::path::PathBuf, Option<String>, String)> = Vec::new();
    let mut reads: Vec<std::path::PathBuf> = Vec::new();
    for _ in 0..=MAX_BLANKED_FILES {
        plan_begin_over(seeds.to_vec());
        PLAN.with(|p| p.borrow_mut().as_mut().expect("planning").blank = blank.clone());
        let (outcome, _) = output::capture(|| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| agent.install(exe_path)))
        });
        let plan = PLAN.with(|p| p.borrow_mut().take()).unwrap_or_default();
        for entry in plan.files {
            written.retain(|(known, _, _)| *known != entry.0);
            written.push(entry);
        }
        let stuck = plan.reads.last().cloned();
        for path in plan.reads {
            if !reads.contains(&path) {
                reads.push(path);
            }
        }
        match (matches!(outcome, Ok(Ok(_))), stuck) {
            (false, Some(path)) if !blank.contains(&path) => blank.push(path),
            _ => break,
        }
    }
    (written, reads)
}

/// Whether a hook or server `command` runs our binary, under either name: a word
/// of it whose file name is `contexere` or `omni`, with or without `.exe`.
fn command_runs_us(command: &str) -> bool {
    command
        .replace("\\\"", "\"")
        .split_whitespace()
        .any(|word| {
            let word = word.trim_matches(['"', '\'']);
            let name = word.rsplit(['/', '\\']).next().unwrap_or(word);
            matches!(name.trim_end_matches(".exe"), "contexere" | "omni")
        })
}

/// Whether a `paths` entry loads our OpenClaw plugin, under its current or pre-0.8.6 id.
fn path_loads_us(path: &serde_json::Value) -> bool {
    path.as_str().is_some_and(|p| {
        let name = p
            .trim_end_matches(['/', '\\'])
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(p);
        matches!(name, "contexere" | "omni-signal-engine")
    })
}

/// Whether a config's `command` fields run our binary, or its plugin `paths` load
/// our plugin. Read by field, so a server the user named `omni` that runs another
/// program does not count.
fn holds_our_command(text: &str) -> bool {
    fn walk(value: &serde_json::Value) -> bool {
        match value {
            serde_json::Value::Object(map) => map.iter().any(|(key, v)| {
                (key == "command" && v.as_str().is_some_and(command_runs_us))
                    || (key == "paths" && v.as_array().is_some_and(|a| a.iter().any(path_loads_us)))
                    || walk(v)
            }),
            serde_json::Value::Array(items) => items.iter().any(walk),
            _ => false,
        }
    }
    if let Ok(value) = serde_json::from_str(text) {
        return walk(&value);
    }
    // TOML and YAML: a `command = ...` or `command: ...` line.
    text.lines().any(|line| {
        let line = line.trim_start().trim_start_matches("- ");
        line.strip_prefix("command")
            .map(|rest| rest.trim_start().trim_start_matches([':', '=']))
            .is_some_and(command_runs_us)
    })
}

/// The `<file>.bak` files this host's reset can put back byte for byte. A file
/// qualifies when installing over its backup changes it and reproduces the file
/// on disk, so a user edit made after install is never overwritten, and a backup
/// that already holds our registration (a second `init`) or an old `omni` command
/// is not put back.
fn restorable_backups(
    agent: &dyn AgentIntegration,
    exe_path: &str,
) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    let (written, read) = planned_install(agent, exe_path, &[]);
    let mut paths: Vec<_> = written.into_iter().map(|(path, _, _)| path).collect();
    // An installer that finds its registration already there writes nothing, so
    // the files it read are candidates too.
    for path in read {
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    let mut backups = Vec::new();
    for path in paths {
        let mut name = path.clone().into_os_string();
        name.push(".bak");
        if let Ok(bytes) = std::fs::read(&name)
            && let Ok(text) = String::from_utf8(bytes.clone())
            && !holds_our_command(&text)
        {
            backups.push((path, bytes, text));
        }
    }
    if backups.is_empty() {
        return Vec::new();
    }
    let seeds: Vec<_> = backups
        .iter()
        .map(|(p, _, t)| (p.clone(), t.clone()))
        .collect();
    let (reinstalled, _) = planned_install(agent, exe_path, &seeds);
    backups
        .into_iter()
        .filter(|(path, bytes, _)| {
            let on_disk = std::fs::read(path).ok();
            // A backup install leaves unchanged is a file of ours (a plugin), not the user's.
            reinstalled.iter().any(|(p, _, new)| {
                p == path && on_disk.as_deref() == Some(new.as_bytes()) && new.as_bytes() != bytes
            })
        })
        .map(|(path, bytes, _)| (path, bytes))
        .collect()
}

/// Uninstalls a host, then puts back the user's own bytes for every file whose
/// backup still qualifies (#1229). Anything that does not qualify keeps what the
/// uninstaller left.
pub(crate) fn uninstall_restoring(agent: &dyn AgentIntegration) -> anyhow::Result<()> {
    let restorable = std::env::current_exe()
        .map(|exe| restorable_backups(agent, &exe.to_string_lossy()))
        .unwrap_or_default();
    let result = agent.uninstall();
    for (path, bytes) in restorable {
        let mut backup = path.clone().into_os_string();
        backup.push(".bak");
        let _ = path.parent().map(std::fs::create_dir_all);
        // The backup goes only once its bytes are back, so a failed write loses nothing.
        if write_config(&path, bytes).is_ok() {
            let _ = std::fs::remove_file(backup);
        }
    }
    result
}

/// Records a write when planning; true means "do not write".
fn plan_record(path: &std::path::Path, contents: &[u8]) -> bool {
    PLAN.with(|p| {
        let mut p = p.borrow_mut();
        let Some(plan) = p.as_mut() else { return false };
        let new = String::from_utf8_lossy(contents).into_owned();
        match plan.files.iter_mut().find(|(known, _, _)| known == path) {
            Some(entry) => entry.2 = new,
            None => {
                let old = std::fs::read(path)
                    .ok()
                    .map(|b| String::from_utf8_lossy(&b).into_owned());
                plan.files.push((path.to_path_buf(), old, new));
            }
        }
        true
    })
}

/// Records a non-file action when planning; true means "do not do it".
pub(crate) fn plan_note(note: String) -> bool {
    PLAN.with(|p| match p.borrow_mut().as_mut() {
        Some(plan) => {
            plan.notes.push(note);
            true
        }
        None => false,
    })
}

pub(crate) fn create_dir_all(path: impl AsRef<std::path::Path>) -> std::io::Result<()> {
    if PLAN.with(|p| p.borrow().is_some()) {
        return Ok(());
    }
    std::fs::create_dir_all(path)
}

pub(crate) fn remove_dir_all(path: impl AsRef<std::path::Path>) -> std::io::Result<()> {
    if plan_note(format!("remove directory {}", path.as_ref().display())) {
        return Ok(());
    }
    std::fs::remove_dir_all(path)
}

/// A single-hunk line diff of two texts: the shared head and tail are context, the
/// middle is removed then added. Not minimal, but never wrong.
// shortcut: one hunk per file, upgrade to an LCS diff if a host config grows many scattered edits.
pub(crate) fn line_diff(old: &str, new: &str) -> String {
    let (a, b): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let tail = a[head..]
        .iter()
        .rev()
        .zip(b[head..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (a_mid, b_mid) = (&a[head..a.len() - tail], &b[head..b.len() - tail]);
    let before = head.saturating_sub(PLAN_CONTEXT_LINES);
    let mut out = String::new();
    for line in &a[before..head] {
        out.push_str(&format!(" {line}\n"));
    }
    for line in a_mid {
        out.push_str(&format!("-{line}\n"));
    }
    for line in b_mid {
        out.push_str(&format!("+{line}\n"));
    }
    for line in a[a.len() - tail..].iter().take(PLAN_CONTEXT_LINES) {
        out.push_str(&format!(" {line}\n"));
    }
    out
}

/// Context lines kept around the changed block in a `--plan` diff.
const PLAN_CONTEXT_LINES: usize = 3;

/// The file a path names, through any symlinks, dangling ones included: a link to a
/// target that does not exist yet must create the target, not be replaced (review
/// of #1029). A dotfiles link therefore stays a link.
fn resolve_links(path: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
    let mut path = path.to_path_buf();
    for _ in 0..40 {
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let target = std::fs::read_link(&path)?;
                path = match path.parent() {
                    Some(dir) => dir.join(target),
                    None => target,
                };
            }
            _ => return Ok(path),
        }
    }
    Err(std::io::Error::other("too many levels of symlinks"))
}

/// The shell command a host runs for one of our hooks. The host hands it to a
/// shell, so a path with a space is quoted, or `/dir sp/contexere` runs `/dir`
/// and every hook fails without a sign (#1002). A plain path stays unquoted, so
/// existing installs compare equal.
pub(crate) fn hook_command(exe: &str, flag: &str) -> String {
    let plain = exe.chars().all(|c| {
        c.is_ascii_alphanumeric() || matches!(c, '/' | '\\' | '.' | '_' | '-' | ':' | '+' | '@')
    });
    if plain {
        return format!("{exe} {flag}");
    }
    // Inside double quotes these four keep a meaning to sh, the backslash included
    // (review of #1029); sh reads `\\` back as one.
    let mut quoted = String::with_capacity(exe.len() + 2);
    for c in exe.chars() {
        if matches!(c, '"' | '$' | '`' | '\\') {
            quoted.push('\\');
        }
        quoted.push(c);
    }
    format!("\"{quoted}\" {flag}")
}

/// Drop an `omni` MCP server whose command is the omni binary. A server someone
/// else named `omni` is theirs and stays. Returns whether one went.
pub(crate) fn drop_omni_server(servers: &mut serde_json::Map<String, serde_json::Value>) -> bool {
    let ours = servers
        .get("omni")
        .and_then(|server| server.get("command"))
        .and_then(|c| c.as_str())
        .is_some_and(runs_omni_binary);
    ours && servers.remove("omni").is_some()
}

/// The name our MCP server is registered under in a host's JSON config. An `omni`
/// entry counts only when its command is the omni binary: under that name it may
/// be someone else's server, the same test `drop_omni_server` applies.
pub(crate) fn registered_server(config: &str, key: &str) -> Option<&'static str> {
    // Unparsed means unknown: a quoted name alone cannot prove the entry is ours. A
    // file with comments is parsed without them, so a real entry still counts (#985).
    let val: serde_json::Value = serde_json::from_str(config)
        .or_else(|_| serde_json::from_str(&plain_json(config)))
        .ok()?;
    server_in(val.get(key)?)
}

/// JSON with the comments and trailing commas Zed and VS Code accept, made plain
/// for reading (#985). Never written back: that would drop the user's comments,
/// which is why `read_json_config` still refuses such a file (#972).
pub(crate) fn plain_json(text: &str) -> String {
    // Comments first, so a comment between a trailing comma and its bracket is gone
    // by the time the comma is judged.
    outside_strings(&outside_strings(text, true), false)
}

/// One pass over `text` that copies strings untouched and, outside them, drops
/// comments (`comments`) or trailing commas (otherwise).
fn outside_strings(text: &str, comments: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            match c {
                '\\' => out.extend(chars.next()),
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match (c, chars.peek()) {
            ('"', _) => {
                in_string = true;
                out.push(c);
            }
            ('/', Some('/')) if comments => while chars.next_if(|&n| n != '\n').is_some() {},
            ('/', Some('*')) if comments => {
                chars.next();
                let mut body = String::new();
                let mut closed = false;
                for n in chars.by_ref() {
                    if body.ends_with('*') && n == '/' {
                        closed = true;
                        break;
                    }
                    body.push(n);
                }
                // An unfinished comment is a broken file: keep it, so the parse fails
                // and `doctor` does not call the file fine (review of #1046).
                if closed {
                    out.push(' ');
                } else {
                    out.push_str("/*");
                    out.push_str(&body);
                }
            }
            (',', _) if !comments => {
                let next = chars.clone().find(|n| !n.is_whitespace());
                if !matches!(next, Some('}' | ']')) {
                    out.push(c);
                }
            }
            _ => out.push(c),
        }
    }
    out
}

/// `registered_server` on a servers map already parsed.
pub(crate) fn server_in(servers: &serde_json::Value) -> Option<&'static str> {
    let servers = servers.as_object()?;
    if servers.contains_key(SERVER_KEY) {
        return Some(SERVER_KEY);
    }
    servers
        .get("omni")?
        .get("command")?
        .as_str()
        .filter(|c| runs_omni_binary(c))
        .map(|_| "omni")
}

/// A server on the old name still works; this is the checklist for moving it (#876).
pub(crate) fn report_server_name(name: Option<&str>) {
    if name == Some("omni") {
        crate::agent_report!(
            "   {:<15} {}",
            "Name:".bright_black(),
            "MCP server still named `omni`; `contexere init` renames it".bright_black()
        );
    }
}

/// A host config or plugin written before 0.9.0 sets `OMNI_AGENT_ID`, which is no
/// longer read, so the host is no longer told apart from the default (#1067).
/// Also a warning, so `doctor --json` does not report the host as fine (#1190
/// review). Returns whether it was found, for the caller's result.
pub(crate) fn report_old_agent_id(host: &str, config: &str, warnings: &mut Vec<String>) -> bool {
    // A comment that mentions the old name is not a setting (#1190 review). Only
    // Contexere ever wrote this key, so outside comments it is our own entry.
    let sets_it = config.lines().any(|l| {
        let t = l.trim_start();
        !(t.starts_with('#') || t.starts_with("//")) && l.contains("OMNI_AGENT_ID")
    });
    if !sets_it {
        return false;
    }
    crate::agent_report!(
        "   {:<15} {}",
        "Agent ID:".bright_black(),
        "sets OMNI_AGENT_ID, ignored since 0.9.0; `contexere init` switches it".yellow()
    );
    warnings.push(format!(
        "{host} sets OMNI_AGENT_ID, which 0.9.0 ignores. Run `contexere init` to switch it."
    ));
    true
}

/// `report_old_agent_id` over every file a host may keep it in, so a second config
/// is checked even when the first one is current. Missing files read as empty.
pub(crate) fn report_old_agent_id_in(
    host: &str,
    paths: &[&std::path::Path],
    warnings: &mut Vec<String>,
) -> bool {
    let all: String = paths
        .iter()
        .filter_map(|p| std::fs::read_to_string(p).ok())
        .collect();
    report_old_agent_id(host, &all, warnings)
}

/// Drop our MCP server from a `mcpServers` map under either name.
pub(crate) fn drop_server(servers: &mut serde_json::Map<String, serde_json::Value>) -> bool {
    servers.remove(SERVER_KEY).is_some() | drop_omni_server(servers)
}

/// Whether `command` is OMNI's own hook for the same entry point as `ours`:
/// binary name plus flag, never the whole string, or a reinstall from another
/// path appends a second hook (#454).
pub(crate) fn is_our_hook(command: Option<&str>, ours: &str) -> bool {
    let Some(command) = command else {
        return false;
    };
    let flag = match ours.rsplit_once(' ') {
        Some((_, flag)) if flag.starts_with("--") => flag,
        _ => return false,
    };
    // Last token, not `contains`: `--pre-hook` ends with `-hook`. A wrapper's closing
    // quote is not part of it: `filter.py --after '/x/omni --post-hook'` (#1123).
    names_us(command)
        && command
            .trim_end()
            .rsplit(' ')
            .next()
            .map(|t| t.trim_end_matches(['\'', '"']))
            == Some(flag)
}

/// What to store for a hook `is_our_hook` matched. Ours alone is replaced whole; one a
/// wrapper runs keeps the wrapper and gets only our path rewritten, since replacing it
/// whole dropped a secret filter around the post-hook (#1123).
pub(crate) fn retargeted_hook(command: &str, ours: &str) -> String {
    let Some((new_bin, flag)) = ours.rsplit_once(' ') else {
        return ours.to_string();
    };
    let Some((head, tail)) = command.rsplit_once(flag) else {
        return ours.to_string();
    };
    // Ours alone is one executable before the flag, quoted when its path has a space:
    // `"/dir sp/contexere" --post-hook` (#1149 review).
    let exe = head.trim();
    let one_word = !exe.contains(char::is_whitespace)
        || (exe.len() > 1 && exe.starts_with('"') && exe.ends_with('"'));
    if tail.trim().is_empty() && one_word && is_our_exe(exe) {
        return ours.to_string();
    }
    let Some((prefix, bin)) = head.trim_end().rsplit_once(' ') else {
        return ours.to_string();
    };
    let path = bin.trim_start_matches(['\'', '"']);
    let quotes = bin.strip_suffix(path).unwrap_or("");
    // shortcut: a spaced path quoted inside the wrapper's argument is left as it is,
    // since its words cannot be told apart here; rewrite it by hand if one turns up.
    if !is_our_exe(path) || path.ends_with(['\'', '"']) {
        return command.to_string();
    }
    format!("{prefix} {quotes}{new_bin} {flag}{tail}")
}

/// Whether an executable's file name is ours under either name, never a substring of
/// its directory: `/opt/contexere/filter` is someone else's (#1149 review).
fn is_our_exe(path: &str) -> bool {
    let p = path.trim_matches(['\'', '"']);
    let name = p.rsplit(['/', '\\']).next().unwrap_or(p);
    matches!(name.trim_end_matches(".exe"), "omni" | "contexere")
}

/// Events that carry more than one OMNI hook, with the count. Finds machines
/// already holding a double install (#454).
pub(crate) fn duplicate_omni_hooks(val: &serde_json::Value) -> Vec<(String, usize)> {
    let Some(hooks) = val.get("hooks").and_then(|h| h.as_object()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (event, arr) in hooks {
        let Some(arr) = arr.as_array() else { continue };
        let count = arr
            .iter()
            .filter_map(|m| m.get("hooks").and_then(|h| h.as_array()))
            .flatten()
            .filter_map(|h| h.get("command").and_then(|c| c.as_str()))
            .filter(|c| names_us(c) && c.contains("-hook") || c.contains("--session-start"))
            .count();
        if count > 1 {
            out.push((event.clone(), count));
        }
    }
    out.sort();
    out
}

pub fn all_integrations() -> Vec<Box<dyn AgentIntegration>> {
    // Hosts with hooks first, then the plain JSON ones from `mcp_host::HOSTS`
    // (#443). This is the order `omni doctor` prints.
    let mut all: Vec<Box<dyn AgentIntegration>> = vec![
        Box::new(claude::ClaudeIntegration),
        Box::new(cursor::CursorIntegration),
        Box::new(cline::ClineIntegration),
        Box::new(gemini::GeminiIntegration),
        Box::new(codex::CodexIntegration),
        Box::new(openclaw::OpenClawIntegration),
        Box::new(hermes::HermesIntegration),
        Box::new(pi::PiIntegration),
    ];
    all.extend(
        mcp_host::HOSTS
            .iter()
            .map(|h| Box::new(h) as Box<dyn AgentIntegration>)
            .collect::<Vec<_>>(),
    );
    all
}

#[cfg(test)]
mod write_config_tests {
    use super::write_config;

    /// The backup holds the user's file, not our edit from the run before (#1006).
    #[test]
    fn the_backup_is_taken_once_and_no_temp_file_is_left() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("settings.json");
        std::fs::write(&path, "{\"theirs\":1}").expect("fixture");
        write_config(&path, "{\"ours\":1}").expect("first");
        write_config(&path, "{\"ours\":2}").expect("second");
        let read = |p: &std::path::Path| std::fs::read_to_string(p).expect("read");
        assert_eq!(read(&path), "{\"ours\":2}");
        assert_eq!(
            read(&dir.path().join("settings.json.bak")),
            "{\"theirs\":1}"
        );
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .expect("ls")
            .map(|e| e.expect("entry").file_name())
            .collect();
        assert_eq!(names.len(), 2, "{names:?}");
    }

    #[test]
    fn a_new_file_gets_no_backup() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        write_config(&path, "a = 1\n").expect("write");
        assert!(!dir.path().join("config.toml.bak").exists());
    }

    /// A link to a target that does not exist yet creates the target (review of #1029).
    #[cfg(unix)]
    #[test]
    fn a_dangling_link_creates_its_target() {
        let dir = tempfile::tempdir().expect("tempdir");
        let link = dir.path().join("settings.json");
        std::os::unix::fs::symlink("real.json", &link).expect("symlink");
        write_config(&link, "{}").expect("write");
        assert!(
            std::fs::symlink_metadata(&link)
                .expect("meta")
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("real.json")).expect("read"),
            "{}"
        );
    }

    /// A dotfiles symlink stays a symlink, and its target gets the edit.
    #[cfg(unix)]
    #[test]
    fn a_symlinked_config_stays_a_link() {
        let dir = tempfile::tempdir().expect("tempdir");
        let real = dir.path().join("real.json");
        let link = dir.path().join("settings.json");
        std::fs::write(&real, "{}").expect("fixture");
        std::os::unix::fs::symlink(&real, &link).expect("symlink");
        write_config(&link, "{\"ours\":1}").expect("write");
        assert!(
            std::fs::symlink_metadata(&link)
                .expect("meta")
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            std::fs::read_to_string(&real).expect("read"),
            "{\"ours\":1}"
        );
    }
}

#[cfg(test)]
mod hook_command_tests {
    use super::hook_command;

    #[test]
    fn a_plain_path_is_written_as_before() {
        assert_eq!(
            hook_command("/opt/homebrew/bin/contexere", "--pre-hook"),
            "/opt/homebrew/bin/contexere --pre-hook"
        );
    }

    /// The host runs the command through a shell; the path must arrive whole (#1002).
    #[cfg(unix)]
    #[test]
    fn a_path_with_a_space_runs_the_binary_it_names() {
        use super::is_our_hook;
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let bin_dir = dir.path().join("dir sp $x \\$y");
        std::fs::create_dir(&bin_dir).expect("mkdir");
        let exe = bin_dir.join("contexere");
        std::fs::write(&exe, "#!/bin/sh\necho \"ran $1\"\n").expect("script");
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).expect("chmod");

        let cmd = hook_command(&exe.to_string_lossy(), "--pre-hook");
        let out = std::process::Command::new("sh")
            .arg("-c")
            .arg(&cmd)
            .output()
            .expect("sh");
        assert!(out.status.success(), "{cmd}: {out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout), "ran --pre-hook\n");
        assert!(is_our_hook(Some(&cmd), "contexere --pre-hook"), "{cmd}");
    }
}

#[cfg(test)]
mod fix_reporting_tests {
    #[test]
    fn counts_the_hooks_an_event_would_run() {
        let val = serde_json::json!({"hooks": {
            "PreToolUse": [
                {"hooks": [{"command": "/a/omni --pre-hook"}]},
                {"hooks": [{"command": "/b/omni --pre-hook"}]}
            ],
            "SessionStart": [{"hooks": [{"command": "/b/omni --session-start"}]}],
            "OtherTool": [{"hooks": [{"command": "/usr/bin/prettier --write"}]}]
        }});

        assert_eq!(
            super::duplicate_omni_hooks(&val),
            vec![("PreToolUse".to_string(), 2)],
            "only the doubled event is reported, and someone else's hook is not ours"
        );
    }

    use super::report_fix;

    #[test]
    fn a_failed_repair_is_reported_and_warned_about() {
        let mut warnings = Vec::new();

        let (ok, printed) = crate::agents::output::capture(|| {
            report_fix(
                "Hooks:",
                "missing hooks installed",
                Err(anyhow::anyhow!("Permission denied (os error 13)")),
                &mut warnings,
            )
        });

        assert!(!ok, "a failed repair must not report success");
        assert!(printed.contains("[FAILED]"), "{printed}");
        assert!(printed.contains("Permission denied"), "{printed}");
        assert_eq!(
            warnings.len(),
            1,
            "the failure must reach --json: {warnings:?}"
        );
    }

    #[test]
    fn a_successful_repair_still_reports_fixed() {
        let mut warnings = Vec::new();

        let (ok, printed) = crate::agents::output::capture(|| {
            report_fix("Config:", "registered", Ok(()), &mut warnings)
        });

        assert!(ok);
        assert!(printed.contains("[FIXED]"), "{printed}");
        assert!(warnings.is_empty(), "{warnings:?}");
    }
}

#[cfg(test)]
mod tier_tests {
    use super::{Tier, all_integrations};
    use std::path::Path;

    /// A plugin source file, not prose: a README naming `--post-hook` invokes nothing.
    fn is_source(path: &Path) -> bool {
        matches!(
            path.extension().and_then(|e| e.to_str()).unwrap_or(""),
            "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" | "py"
        )
    }

    fn calls_the_post_hook(dir: &Path) -> bool {
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&d) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                // Vendored dependencies are not our plugins.
                if path.file_name().is_some_and(|n| n == "node_modules") {
                    continue;
                }
                if path.is_dir() {
                    stack.push(path);
                } else if is_source(&path)
                    && std::fs::read_to_string(&path).is_ok_and(|t| t.contains("--post-hook"))
                {
                    return true;
                }
            }
        }
        false
    }

    /// A plugin that spawns `--post-hook` cannot belong to an `McpOnly`
    /// integration (#687). Plugin comments count, so prose-only mentions fail
    /// loudly rather than quietly.
    #[test]
    fn a_host_whose_plugin_calls_the_post_hook_is_not_mcp_only() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
        let integrations = all_integrations();
        let mut checked = Vec::new();

        for entry in std::fs::read_dir(&root)
            .expect("plugins/ ships with the repo")
            .flatten()
        {
            let path = entry.path();
            if !path.is_dir() || !calls_the_post_hook(&path) {
                continue;
            }
            let dir = entry.file_name().to_string_lossy().to_string();

            // `plugins/claude-code` belongs to `claude`: the id, or the id plus a suffix.
            let hosts: Vec<_> = integrations
                .iter()
                .filter(|i| dir == i.id() || dir.starts_with(&format!("{}-", i.id())))
                .collect();
            assert_eq!(
                hosts.len(),
                1,
                "plugins/{dir} resolves to {} integrations rather than one, so this \
                 scan can no longer say whose tier it is checking",
                hosts.len()
            );

            assert_ne!(
                hosts[0].tier(),
                Tier::McpOnly,
                "plugins/{dir} spawns `--post-hook`, so {} rewrites what the model \
                 reads, and `{}` claims it does not (#687)",
                hosts[0].name(),
                Tier::McpOnly.label()
            );
            checked.push(dir);
        }

        assert!(
            !checked.is_empty(),
            "found no plugin calling `--post-hook`; the scan is looking in the wrong place"
        );
    }
}

#[cfg(test)]
mod rename_tests {
    use super::*;

    fn found(config: &str) -> Option<&'static str> {
        registered_server(config, "mcpServers")
    }

    #[test]
    fn registered_server_reads_what_init_writes() {
        let config = r#"{"mcpServers":{"contexere":{"command":"/x/contexere"}}}"#;
        assert_eq!(found(config), Some("contexere"));
    }

    #[test]
    fn registered_server_reads_an_omni_install() {
        let config = r#"{"mcpServers":{"omni":{"command":"/Users/Jane Doe/bin/omni"}}}"#;
        assert_eq!(found(config), Some("omni"));
    }

    #[test]
    fn registered_server_prefers_the_new_name_when_both_exist() {
        let config =
            r#"{"mcpServers":{"omni":{"command":"/x/omni"},"contexere":{"command":"/x/c"}}}"#;
        assert_eq!(found(config), Some("contexere"));
    }

    #[test]
    fn registered_server_leaves_out_a_server_someone_else_named_omni() {
        let config = r#"{"mcpServers":{"omni":{"command":"/opt/their/tool"}}}"#;
        assert_eq!(found(config), None);
    }

    #[test]
    fn registered_server_ignores_the_word_outside_the_section() {
        assert_eq!(found(r#"{"note":"omni","mcpServers":{}}"#), None);
    }

    #[test]
    fn reads_a_real_entry_in_a_config_with_comments() {
        let config = "{\n  // mine\n  /* block, with \"quotes\" */\n  \"mcpServers\": {\n    \"other\": {\"url\": \"https://x.test/a//b\", \"note\": \"/* not a comment */\"},\n    \"omni\": {\"command\": \"/x/omni\",},\n  },\n}";
        assert_eq!(found(config), Some("omni"));
    }

    #[test]
    fn leaves_out_a_commented_out_entry() {
        let config = "{\n  \"mcpServers\": {\n    // \"contexere\": {\"command\": \"/x/contexere\"},\n    /* \"omni\": {\"command\": \"/x/omni\"} */\n  },\n}";
        assert_eq!(found(config), None);
    }

    #[test]
    fn keeps_strings_whole_when_dropping_comments() {
        let config =
            r#"{"a": "x // y", "b": "p /* q */ r", "c": "esc \" // still a string", "d": [1, 2,]}"#;
        let val: serde_json::Value = serde_json::from_str(&plain_json(config)).expect("plain JSON");
        assert_eq!(val["a"], "x // y");
        assert_eq!(val["b"], "p /* q */ r");
        assert_eq!(val["c"], "esc \" // still a string");
        assert_eq!(val["d"], serde_json::json!([1, 2]));
    }

    #[test]
    fn refuses_a_file_with_an_unfinished_block_comment() {
        let config = r#"{"mcpServers":{"contexere":{"command":"/x/c"}}} /* unfinished"#;
        assert_eq!(found(config), None);
    }

    #[test]
    fn drops_a_trailing_comma_behind_a_comment() {
        let config = "{\"a\": 1, // last\n}";
        let val: serde_json::Value = serde_json::from_str(&plain_json(config)).expect("plain JSON");
        assert_eq!(val, serde_json::json!({"a": 1}));
    }

    #[test]
    fn read_json_config_starts_empty_when_the_file_is_absent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let val = read_json_config(&dir.path().join("none.json")).expect("absent reads as empty");
        assert_eq!(val, serde_json::json!({}));
    }

    #[test]
    fn read_json_config_starts_empty_when_the_file_is_blank() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("blank.json");
        std::fs::write(&path, " \n").expect("write fixture");
        assert_eq!(
            read_json_config(&path).expect("blank reads as empty"),
            serde_json::json!({})
        );
    }

    #[test]
    fn read_json_config_refuses_a_file_with_comments_and_names_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("settings.json");
        std::fs::write(&path, "{\n  // mine\n  \"theme\": \"dark\"\n}").expect("write fixture");
        let err = read_json_config(&path)
            .expect_err("comments must refuse")
            .to_string();
        assert!(err.contains("settings.json"), "{err}");
    }

    /// #876: an omni command is recognised by its binary name, never by substring.
    #[test]
    fn knows_an_omni_command_by_its_binary() {
        assert!(runs_omni_binary("/opt/homebrew/bin/omni"));
        assert!(
            runs_omni_binary("/Users/Jane Doe/bin/omni"),
            "a path may hold spaces"
        );
        assert!(!runs_omni_binary("/home/omni/bin/contexere"));
        assert!(!runs_omni_binary("/usr/bin/omnibus"));

        let mut servers = serde_json::json!({
            "omni": { "command": "/Users/Jane Doe/bin/omni" },
            "contexere": { "command": "/opt/homebrew/bin/contexere" },
            "x": { "command": "omni-other" }
        });
        let map = servers.as_object_mut().unwrap();
        assert!(drop_server(map));
        assert!(!map.contains_key("omni") && !map.contains_key("contexere"));
        assert!(map.contains_key("x"));

        let mut theirs = serde_json::json!({ "omni": { "command": "/opt/their/tool" } });
        assert!(!drop_server(theirs.as_object_mut().unwrap()));
        assert!(
            theirs.get("omni").is_some(),
            "a server someone else named omni stays"
        );
    }
}

#[cfg(test)]
mod old_agent_id_tests {
    use super::report_old_agent_id_in;
    use crate::agents::output::capture;

    /// #1190 review: a comment naming the old key is not a setting.
    #[test]
    fn ignores_the_old_id_in_a_comment() {
        let mut warnings = Vec::new();
        let config = "# was OMNI_AGENT_ID before 0.9.0\nCONTEXERE_AGENT_ID = \"codex\"";
        let (found, _) = capture(|| super::report_old_agent_id("Host", config, &mut warnings));
        assert!(!found && warnings.is_empty(), "{warnings:?}");
    }

    /// #1165: a current first config must not hide an old id in the second.
    #[test]
    fn reports_an_old_id_in_any_of_the_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        let current = dir.path().join("a.json");
        let old = dir.path().join("b.json");
        std::fs::write(&current, r#"{"env":{"CONTEXERE_AGENT_ID":"x"}}"#).expect("write a.json");
        std::fs::write(&old, r#"{"env":{"OMNI_AGENT_ID":"x"}}"#).expect("write b.json");
        let missing = dir.path().join("none.json");

        let mut warnings = Vec::new();
        let (found, out) =
            capture(|| report_old_agent_id_in("Host", &[&current, &missing, &old], &mut warnings));
        assert!(found && out.contains("OMNI_AGENT_ID"), "{out}");
        assert_eq!(
            warnings.len(),
            1,
            "doctor --json must carry it: {warnings:?}"
        );
        let mut warnings = Vec::new();
        let (found, out) =
            capture(|| report_old_agent_id_in("Host", &[&current, &missing], &mut warnings));
        assert!(!found && out.is_empty() && warnings.is_empty(), "{out}");
    }

    /// The legend names tools that exist and fits its column (#1192).
    #[test]
    fn names_live_tools_in_a_tier_legend_under_45_columns() {
        use super::Tier;
        for tier in [Tier::Full, Tier::HandoffFirst, Tier::McpOnly] {
            let label = tier.label();
            assert!(!label.contains("omni_") && label.len() < 45, "{label:?}");
        }
    }
}
