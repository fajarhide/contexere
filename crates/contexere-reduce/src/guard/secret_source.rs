//! Decide by where the bytes came from, not by their shape (#981). A bare
//! `<id> <secret>` pair has no shape a redactor can see, but the command that
//! printed it names its source.

use std::path::{Component, Path, PathBuf};

/// Programs that put a file's bytes on stdout. Anything else that reads a file
/// (`.`, `wc`, `stat`, `shasum`, `cmp`, `jq --rawfile`) is left alone.
const PRINTERS: &[&str] = &[
    "cat", "head", "tail", "less", "more", "bat", "tac", "nl", "sed", "awk", "gawk", "grep",
    "egrep", "rg", "ag", "strings", "xxd", "od", "hexdump", "base64", "cut", "sort", "uniq",
    "column", "paste", "diff", "jq",
];
/// A last pipeline stage that reports only a count or a digest.
const SINKS: &[&str] = &[
    "wc",
    "shasum",
    "sha256sum",
    "sha1sum",
    "md5",
    "md5sum",
    "cmp",
];
/// Words that run the next word as the command.
const WRAPPERS: &[&str] = &[
    "sudo",
    "env",
    "time",
    "nice",
    "exec",
    "command",
    "nohup",
    "omni",
    "contexere",
    "eval",
    "{",
    "(",
    "!",
    "if",
    "elif",
    "else",
    "then",
    "do",
    "while",
    "until",
    "timeout",
    "xargs",
    "watch",
    "doas",
    "stdbuf",
];
/// The first positional of these is a pattern or a script, not a file.
const TAKES_A_PATTERN: &[&str] = &["sed", "awk", "gawk", "grep", "egrep", "rg", "ag", "jq"];
/// Programs that take a script on the command line, which may open a file.
const INTERPRETERS: &[&str] = &["python", "python3", "perl", "ruby", "node", "php"];
/// Programs whose `-c` takes a command line to run.
const SHELLS: &[&str] = &["sh", "bash", "zsh", "dash", "ksh", "su"];
/// Files that hold credentials whatever directory they sit in.
const SOURCE_NAMES: &[&str] = &[
    ".netrc",
    "_netrc",
    ".pgpass",
    ".npmrc",
    ".pypirc",
    ".git-credentials",
    ".htpasswd",
    "id_rsa",
    "id_ed25519",
    "id_ecdsa",
    "id_dsa",
];
/// A file named `secret` with one of these is about secrets, not one.
const NOT_A_CREDENTIAL_FILE: &[&str] = &[
    "rs", "py", "ts", "tsx", "js", "jsx", "mjs", "go", "rb", "java", "kt", "c", "h", "cpp", "md",
    "mdx", "html", "css", "sh", "tf", "sql", "lock", "snap", "log", "png", "svg",
];
const SAMPLE_ENV_WORDS: &[&str] = &["example", "sample", "template", "dist", "test"];

fn program(word: &str) -> &str {
    let name = word.rsplit(['/', '\\']).next().unwrap_or(word);
    name.strip_suffix(".exe").unwrap_or(name)
}

fn trimmed(word: &str) -> &str {
    word.trim_matches(|c: char| "'\"`();,\\".contains(c))
        .trim_start_matches('<')
}

/// Whether a path names a credential source. `extra` is the user's list, matched
/// as a path suffix.
pub fn is_source(path: &str, extra: &[String]) -> bool {
    let path = path.replace('\\', "/");
    let path = path.trim_end_matches('/');
    let Some(name) = path.rsplit('/').next().filter(|n| !n.is_empty()) else {
        return false;
    };
    if name.starts_with('-') {
        return false;
    }
    // Before the `$` and `*` skip: `cat ~/.contexere/vault/*` prints the identity too.
    if in_vault(path) {
        return true;
    }
    if name.contains(['=', '$', '*']) {
        return false;
    }
    if extra
        .iter()
        .any(|e| !e.is_empty() && path.ends_with(e.trim_start_matches("~/")))
    {
        return true;
    }
    let name = name.to_lowercase();
    if path.ends_with(".aws/credentials")
        || path.ends_with("gh/hosts.yml")
        || path.ends_with(".docker/config.json")
        || path.ends_with(".kube/config")
        || SOURCE_NAMES.contains(&name.as_str())
        || name.ends_with(".tfvars")
        || name.ends_with(".p12")
        || name.ends_with(".pfx")
        || (name.starts_with("service-account") && name.ends_with(".json"))
    {
        return true;
    }
    // A certificate is public, and it shares the extension with its key.
    if name.ends_with(".key") {
        return !name.contains("pub");
    }
    if name.ends_with(".pem") {
        return name.contains("key")
            || !["cert", "chain", "pub", "ca."]
                .iter()
                .any(|w| name.contains(w));
    }
    if path.contains(".ssh/id_") {
        return !name.ends_with(".pub");
    }
    if name == ".env" || name == ".envrc" {
        return !is_dev_env(path);
    }
    if let Some(rest) = name.strip_prefix(".env.") {
        return !SAMPLE_ENV_WORDS.iter().any(|w| rest.contains(w)) && !is_dev_env(path);
    }
    let extension = name.rsplit_once('.').map_or("", |(_, e)| e);
    ["secret", "credential", "creds"]
        .iter()
        .any(|w| name.contains(w))
        && !NOT_A_CREDENTIAL_FILE.contains(&extension)
}

/// The vault dir, the backups dir, or anything in them (#1094): the file identity, the
/// keys and the backups of adopted configs. Also the default `~/.contexere` places, which
/// an agent may name while the config home is elsewhere.
pub(crate) fn in_vault(path: &str) -> bool {
    // `"$HOME"/.contexere/...` reads as one path to the shell.
    let path: String = path.chars().filter(|c| !matches!(c, '"' | '\'')).collect();
    let name = path.rsplit('/').next().unwrap_or("");
    // After a `cd`, a relative name cannot be placed; a vault file name is enough.
    if !DEV_ENV_HERE.with(std::cell::Cell::get) && (name == "identity" || name.ends_with(".age")) {
        return true;
    }
    let home = dirs::home_dir().unwrap_or_default();
    let full = match ["~/", "$HOME/", "${HOME}/"]
        .iter()
        .find_map(|p| path.strip_prefix(p))
    {
        Some(rest) => home.join(rest),
        // `join` keeps an absolute path as it is.
        None => PAYLOAD_CWD
            .with(|c| c.borrow().clone())
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_default()
            .join(&path),
    };
    let mut clean = PathBuf::new();
    for c in full.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                clean.pop();
            }
            other => clean.push(other),
        }
    }
    let config = crate::paths::config_home();
    under_any(
        &clean,
        &[
            crate::vault::vault_dir(),
            config.join("backups"),
            home.join(".contexere/vault"),
            home.join(".contexere/backups"),
        ],
    )
}

/// By spelling, then with links resolved: `~/.contexere` may link to another disk, and
/// the agent can name the real path (#1305 review). A new file resolves through its parent.
fn under_any(path: &Path, roots: &[PathBuf]) -> bool {
    if roots.iter().any(|root| path.starts_with(root)) {
        return true;
    }
    let real = path
        .canonicalize()
        .ok()
        .or_else(|| Some(path.parent()?.canonicalize().ok()?.join(path.file_name()?)));
    real.is_some_and(|real| {
        roots
            .iter()
            .filter_map(|root| root.canonicalize().ok())
            .any(|root| real.starts_with(root))
    })
}

/// Programs that copy a file somewhere the guard no longer knows it as a vault file.
const COPIERS: &[&str] = &["cp", "mv", "ln", "scp", "rsync", "tar", "zip"];

/// Whether any stage runs `contexere run`: it puts vault keys in a child the agent picks,
/// so `printenv` would print them (#1094). `contexere vault list` and `doctor` stay allowed.
pub fn runs_contexere_run(command: &str) -> bool {
    // Every Bash and MCP run call comes through here.
    if !unquoted(command).contains("contexere") {
        return false;
    }
    let command = without_data_heredocs(&command.replace("\\\n", " "));
    let mut stages = Vec::new();
    let mut from = 0;
    for (i, c) in command.char_indices() {
        if matches!(c, '|' | '&' | ';' | '\n') {
            stages.push((from, i));
            from = i + 1;
        }
    }
    stages.push((from, command.len()));
    // One pass: the quote state and the first shell or ssh word carry forward.
    let base = command.as_ptr() as usize;
    let words: Vec<(usize, &str)> = command
        .split_whitespace()
        .map(|w| (w.as_ptr() as usize - base, w))
        .collect();
    let plain: Vec<&str> = words.iter().map(|(_, w)| *w).collect();
    let ssh = plain.iter().position(|w| program(trimmed(w)) == "ssh");
    let runner = first_shell(&plain).into_iter().chain(ssh).min();
    let mut quotes = Quotes::default();
    let mut read_to = 0;
    stages.into_iter().any(|(from, to)| {
        quotes.read(command.get(read_to..from).unwrap_or_default());
        read_to = from;
        // A separator inside quotes is text (`git commit -m "a; contexere run"`), unless a
        // shell or ssh earlier on the line runs that text.
        if quotes.open.is_some() {
            let before = words.partition_point(|(at, _)| *at < from);
            if !runner.is_some_and(|k| k < before) {
                return false;
            }
        }
        let stage: Vec<&str> = command
            .get(from..to)
            .unwrap_or_default()
            .split_whitespace()
            .collect();
        stage.windows(2).enumerate().any(|(i, w)| {
            // `\` splits a Windows path before it is read as an escape.
            let names = |word: &str| program(trimmed(word).trim_start_matches("$(")) == "contexere";
            (names(&w[0].replace(['"', '\''], "")) || names(&unquoted(w[0])))
                && trimmed(&unquoted(w[1])) == "run"
                && in_command_position(&stage, i)
        })
    })
}

/// A word as the shell runs it after quote removal: `r""un` and `r\un` both run `run`.
fn unquoted(word: &str) -> String {
    word.chars()
        .filter(|c| !matches!(c, '"' | '\'' | '\\'))
        .collect()
}

/// The pre-hook's refusal of a Write or Edit into the vault (#1300).
pub fn vault_write_denial() -> String {
    "Contexere refused this: the vault holds encrypted keys and the identity that opens \
     them, and a write there can lose every key. Ask the user to change keys with \
     `contexere vault set` or `contexere vault rm`."
        .to_string()
}

/// The pre-hook's refusal of `contexere run`, naming the way that keeps the value away.
pub fn run_denial() -> String {
    "Contexere refused this: `contexere run` puts vault keys into a process this agent \
     controls, where any command can print them. Use the key through an MCP entry instead \
     (`contexere vault adopt` writes one), so the host starts the server and the value never \
     reaches the agent. Ask the user to run it if a shell really needs the key."
        .to_string()
}

/// The user's own sources, from `CONTEXERE_SECRET_SOURCES`, colon separated.
pub fn user_sources() -> Vec<String> {
    std::env::var("CONTEXERE_SECRET_SOURCES")
        .map(|v| v.split(':').map(str::to_string).collect())
        .unwrap_or_default()
}

/// Files the user marked dev-only, from `CONTEXERE_DEV_ENV`: a path list (`:`, or `;` on
/// Windows so a drive letter survives), `~/` and `*` (one path segment) allowed (#1118).
pub fn dev_env_paths() -> Vec<String> {
    std::env::var_os("CONTEXERE_DEV_ENV")
        .map(|v| {
            std::env::split_paths(&v)
                .map(|p| p.to_string_lossy().into_owned())
                .filter(|e| !e.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

thread_local! {
    /// Off while checking a command that reads somewhere other than this directory.
    static DEV_ENV_HERE: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    /// The directory the host runs the command in, which is not the hook's own.
    static PAYLOAD_CWD: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// Runs `f` with relative paths resolved against the payload's `cwd`, since an earlier
/// call's `cd` moved the agent's shell and not the hook process (#1094).
pub fn with_cwd<T>(cwd: Option<&str>, f: impl FnOnce() -> T) -> T {
    PAYLOAD_CWD.with(|c| *c.borrow_mut() = cwd.filter(|d| !d.is_empty()).map(PathBuf::from));
    let out = f();
    PAYLOAD_CWD.with(|c| *c.borrow_mut() = None);
    out
}

/// A command that changes directory or runs on another machine or container, so a
/// relative name in it may not be the listed file (#1118 review).
fn reads_elsewhere(command: &str) -> bool {
    let words: Vec<&str> = command.split_whitespace().map(trimmed).collect();
    words.iter().enumerate().any(|(i, w)| {
        // `-C` and `-w` only move the directory for these tools; for grep they are search flags.
        let owner = |tools: &[&str]| words[..i].iter().any(|b| tools.contains(&program(b)));
        matches!(program(w), "cd" | "pushd" | "ssh" | "exec")
            || matches!(*w, "--chdir" | "--workdir")
            || (*w == "-C" && owner(&["git", "make", "tar", "env", "ninja"]))
            || (*w == "-w" && owner(&["docker", "podman"]))
    })
}

fn is_dev_env(path: &str) -> bool {
    if !DEV_ENV_HERE.with(std::cell::Cell::get) {
        return false;
    }
    let dev = dev_env_paths();
    if dev.is_empty() {
        return false;
    }
    let (Ok(cwd), Some(home)) = (std::env::current_dir(), dirs::home_dir()) else {
        return false;
    };
    exempt_dev_env(path, &dev, &cwd, &home)
}

/// A `.env` file the user listed as dev-only, so printing it is allowed; its output
/// still goes through the redactor, so a live key inside stays hidden. Never a file
/// directly in the home directory, and only inside a git work tree below home or
/// elsewhere, since the list is the user's word about a project, not about a machine.
pub fn exempt_dev_env(path: &str, dev: &[String], cwd: &Path, home: &Path) -> bool {
    let resolve = |p: &str| -> PathBuf {
        let p = p.replace('\\', "/");
        let full = match p.strip_prefix("~/") {
            Some(rest) => home.join(rest),
            None if Path::new(&p).is_absolute() => PathBuf::from(&p),
            None => cwd.join(&p),
        };
        // Lexical, so a file that is not there yet resolves too.
        let mut out = PathBuf::new();
        for c in full.components() {
            match c {
                Component::CurDir => {}
                Component::ParentDir => {
                    out.pop();
                }
                other => out.push(other),
            }
        }
        real(&out)
    };
    let home = real(home);
    let file = resolve(path);
    let Some(dir) = file.parent() else {
        return false;
    };
    // Output at the host's cap keeps the host's own preview, which skips redaction.
    if std::fs::metadata(&file)
        .is_ok_and(|m| m.len() >= crate::guard::limits::HOST_OUTPUT_CAP as u64)
    {
        return false;
    }
    let listed = dev
        .iter()
        .any(|e| wildcard_match(&resolve(e).to_string_lossy(), &file.to_string_lossy()));
    // The walk stops below home, so `~/.env` never qualifies even in a dotfiles repo.
    listed
        && dir
            .ancestors()
            .take_while(|a| *a != home.as_path())
            .any(|a| a.join(".git").exists())
}

/// The path with its longest existing prefix resolved, so a link to `~/.env` is judged
/// where it points, and `/var` and `/private/var` agree on macOS.
fn real(path: &Path) -> PathBuf {
    for base in path.ancestors() {
        if let Ok(found) = std::fs::canonicalize(base) {
            let rest = path.strip_prefix(base).unwrap_or(Path::new(""));
            return if rest.as_os_str().is_empty() {
                found
            } else {
                found.join(rest)
            };
        }
    }
    path.to_path_buf()
}

/// `*` matches any run of characters except `/`; everything else is literal.
fn wildcard_match(pattern: &str, text: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == text,
        Some((head, tail)) => {
            let Some(rest) = text.strip_prefix(head) else {
                return false;
            };
            let segment_end = rest.find('/').unwrap_or(rest.len());
            (0..=segment_end)
                .filter_map(|i| rest.get(i..))
                .any(|r| wildcard_match(tail, r))
        }
    }
}

/// Commands whose whole output can hold credentials, wherever they run. Takes one
/// pipeline stage, so a later `cut -f 1` is not read as docker's format flag. Only in
/// command position: `grep -c "docker inspect" README.md` names it as text (#1130).
fn remote_source(stage: &[&str], words: &[&str]) -> Option<&'static str> {
    let has = |a: &str, b: &str| {
        words.windows(2).enumerate().any(|(i, w)| {
            program(w[0].trim_start_matches("$(")) == a
                && w[1] == b
                && in_command_position(stage, i)
        })
    };
    if has("crontab", "-l") {
        return Some("crontab -l");
    }
    if has("systemctl", "cat") {
        return Some("systemctl cat");
    }
    // The vault identity's keychain item (#1094); `-w` or `-g` prints the secret.
    if has("security", "find-generic-password")
        && words.iter().any(|w| w.ends_with("contexere-vault"))
    {
        return Some("the contexere-vault keychain item");
    }
    let formatted = words
        .iter()
        .any(|w| *w == "-f" || w.starts_with("--format") || w.starts_with("-f="));
    let inspects = has("docker", "inspect")
        || words.windows(3).enumerate().any(|(i, w)| {
            program(w[0].trim_start_matches("$(")) == "docker"
                && w[1] == "container"
                && w[2] == "inspect"
                && in_command_position(stage, i)
        });
    (inspects && !formatted).then_some("docker inspect")
}

/// A `grep -c`, `-l` or `-q` reports about the file without printing its lines,
/// and `sed -i` writes it back. Options are walked in order: `-e` and `-f` take the
/// next word, so a pattern such as `-client` is never read as flags, and `--` ends them.
fn prints_nothing_of_the_file(name: &str, args: &[&str]) -> bool {
    let (letters, long): (&str, &[&str]) = match name {
        "grep" | "egrep" | "rg" | "ag" => (
            "clqL",
            &["--count", "--quiet", "--files-with-matches", "--silent"],
        ),
        "sed" => ("i", &["--in-place"]),
        // These read the file into a variable; the filter decides what prints.
        "jq" => {
            return args
                .iter()
                .any(|w| *w == "--rawfile" || *w == "--slurpfile");
        }
        _ => return false,
    };
    let mut words = args.iter();
    while let Some(word) = words.next() {
        if *word == "--" {
            return false;
        }
        if long.contains(word) {
            return true;
        }
        if !word.starts_with('-') || word.starts_with("--") {
            continue;
        }
        for c in word.chars().skip(1) {
            if letters.contains(c) {
                return true;
            }
            if matches!(c, 'e' | 'f') {
                words.next();
                break;
            }
        }
    }
    false
}

/// `>`, `>>`, `2>&1`, or a target attached as in `>file`.
fn is_redirection(word: &str) -> bool {
    word.trim_start_matches(|c: char| c.is_ascii_digit())
        .starts_with('>')
}

/// What a command would print from a credential source, or `None`. Ignores quoting,
/// so `ssh host 'cat ~/.env'` and `bash -c` are seen. The known gap is a pipe inside a
/// quoted pattern, `grep 'a | b' .env`, which splits the stage. A hook cannot stop a
/// command built to evade it; this catches the ones written in good faith.
pub fn printed_source(command: &str, extra: &[String]) -> Option<String> {
    let here = !reads_elsewhere(command);
    DEV_ENV_HERE.with(|c| c.set(here));
    let found = printed_source_inner(command, extra);
    DEV_ENV_HERE.with(|c| c.set(true));
    found
}

fn printed_source_inner(command: &str, extra: &[String]) -> Option<String> {
    let command = without_data_heredocs(&command.replace("\\\n", " "));
    let command = spaced_input_redirects(&command);
    let spaced = command.replace('|', " | ");
    let spaced = spaced.replace("&&", "\n").replace(';', "\n");
    let spaced = expand_source_variables(&spaced, extra);
    for statement in spaced.lines() {
        let raw: Vec<&str> = statement.split_whitespace().collect();
        let stages: Vec<&[&str]> = raw.split(|w| *w == "|").collect();
        let ends_in_a_sink = stages.len() > 1
            && stages
                .last()
                .and_then(|s| s.first())
                .is_some_and(|w| SINKS.contains(&program(trimmed(w))));
        if ends_in_a_sink {
            continue;
        }
        for stage in stages {
            let words: Vec<&str> = stage.iter().map(|w| trimmed(w)).collect();
            if let Some(found) = remote_source(stage, &words) {
                return Some(found.to_string());
            }
            if let Some(found) = other_reader(stage, &words, extra) {
                return Some(found);
            }
            let Some(at) = printer_position(stage) else {
                continue;
            };
            let name = program(trimmed(stage[at]));
            let args = &stage[at + 1..];
            let plain: Vec<&str> = args.iter().map(|w| trimmed(w)).collect();
            if prints_nothing_of_the_file(name, &plain) {
                continue;
            }
            if let Some(found) = source_argument(name, args, extra) {
                return Some(found.to_string());
            }
        }
    }
    None
}

/// The command with the body of each quoted heredoc (`<<'EOF'`, `<<"EOF"`, `<<\EOF`)
/// dropped: the shell expands nothing in it, so it is text written somewhere, not a
/// command (#1130). Kept when the line feeds a shell, an interpreter or `ssh`, which
/// run the body, and for an unquoted delimiter, whose `$(...)` does run.
fn without_data_heredocs(command: &str) -> String {
    let mut out = Vec::new();
    let mut pending: std::collections::VecDeque<(String, bool)> = Default::default();
    for line in command.lines() {
        if let Some((delim, drop)) = pending.front() {
            let ends = line.trim_start_matches('\t').trim_end() == delim;
            if !*drop || ends {
                out.push(line);
            }
            if ends {
                pending.pop_front();
            }
            continue;
        }
        out.push(line);
        let (code, delims) = heredoc_opener(line);
        // Any runner on the line, comment cut off: `cat <<'EOF' | bash` runs the body
        // too, and `. /dev/stdin` sources it (#1148 review).
        let runs_the_body = code.split_whitespace().any(|w| {
            let p = program(trimmed(w));
            SHELLS.contains(&p) || INTERPRETERS.contains(&p) || matches!(p, "ssh" | "." | "source")
        });
        for (delim, quoted) in delims {
            pending.push_back((delim, quoted && !runs_the_body));
        }
    }
    out.join("\n")
}

/// A line's code before any `#` comment, and each heredoc it opens with whether its
/// delimiter is quoted. Quote-aware, so `echo "<<'EOF'"` opens nothing (#1148 review).
fn heredoc_opener(line: &str) -> (String, Vec<(String, bool)>) {
    let chars: Vec<char> = line.chars().collect();
    let word = |from: usize| -> (String, usize) {
        let w: String = chars
            .iter()
            .skip(from)
            .take_while(|c| !c.is_whitespace() && !";|&)<>".contains(**c))
            .collect();
        let end = from + w.chars().count();
        (w, end)
    };
    let (mut code, mut delims, mut quote, mut i) = (String::new(), Vec::new(), None, 0);
    // The double quotes around a `$(...)`, restored at its `)`: a heredoc inside
    // `"$(cat <<'EOF'` opens like any other (#1151).
    let mut outer: Vec<char> = Vec::new();
    while let Some(&c) = chars.get(i) {
        if let Some(q) = quote {
            if q == '"' && c == '$' && chars.get(i + 1) == Some(&'(') {
                outer.push(q);
                quote = None;
                code.push_str("$(");
                i += 2;
                continue;
            }
            if c == q {
                quote = None;
            } else if c == '\\' && q == '"' {
                code.push(c);
                i += 1;
                if let Some(&n) = chars.get(i) {
                    code.push(n);
                }
                i += 1;
                continue;
            }
            code.push(c);
            i += 1;
            continue;
        }
        match c {
            '\\' => {
                code.push(c);
                code.extend(chars.get(i + 1));
                i += 2;
                continue;
            }
            '\'' | '"' => quote = Some(c),
            ')' if !outer.is_empty() => quote = outer.pop(),
            '#' if i == 0 || chars.get(i - 1).is_some_and(|p| p.is_whitespace()) => break,
            '<' if chars.get(i + 1) == Some(&'<') => {
                if chars.get(i + 2) == Some(&'<') {
                    code.push_str("<<<");
                    i += 3;
                    continue;
                }
                let mut j = i + 2;
                if chars.get(j) == Some(&'-') {
                    j += 1;
                }
                while chars.get(j).is_some_and(|c| c.is_whitespace()) {
                    j += 1;
                }
                let (delim, quoted, end) = match chars.get(j) {
                    Some(&q @ ('\'' | '"')) => {
                        let body: String =
                            chars.iter().skip(j + 1).take_while(|c| **c != q).collect();
                        let end = j + 2 + body.chars().count();
                        (body, true, end)
                    }
                    Some('\\') => {
                        let (w, end) = word(j + 1);
                        (w, true, end)
                    }
                    Some(_) => {
                        let (w, end) = word(j);
                        (w, false, end)
                    }
                    None => break,
                };
                if delim.is_empty() {
                    break;
                }
                code.extend(chars.iter().take(end.min(chars.len())).skip(i));
                delims.push((delim, quoted));
                i = end;
                continue;
            }
            _ => {}
        }
        code.push(c);
        i += 1;
    }
    (code, delims)
}

/// `cat<file` as `cat <file`. A heredoc's `<<` and process substitution stay whole.
fn spaced_input_redirects(command: &str) -> String {
    let chars: Vec<char> = command.chars().collect();
    let mut out = String::with_capacity(command.len() + 4);
    for (i, c) in chars.iter().enumerate() {
        let single = *c == '<'
            && (i == 0 || chars[i - 1] != '<')
            && !matches!(chars.get(i + 1), Some('<' | '('));
        if single {
            out.push(' ');
        }
        out.push(*c);
    }
    out
}

/// `f=.env; cat $f` and `for f in a .env; do cat $f; done`, with the variable written
/// out, so the printer sees the file. In statement order, so `f=.env; f=b; cat $f` is
/// `cat b` and `f=.env; cat $f; f=b` still prints the source. A loop tries each value,
/// and any one naming a source is the one written out.
fn expand_source_variables(text: &str, extra: &[String]) -> String {
    let mut known: Vec<(String, String)> = Vec::new();
    let mut lines = Vec::new();
    for line in text.lines() {
        let mut line = line.to_string();
        for (name, value) in &known {
            line = written_out(&line, name, value);
        }
        let words: Vec<&str> = line.split_whitespace().collect();
        // `env f=b true` and `f=b cmd` set it for the child, so `$f` stays what it was.
        let changes_the_shell = words.iter().all(|w| w.contains('='));
        for (i, word) in words.iter().enumerate() {
            let (name, value) = if *word == "for" && words.get(i + 2) == Some(&"in") {
                let values = words.iter().skip(i + 3).map(|w| trimmed(w));
                let source = values.into_iter().find(|w| is_source(w, extra));
                (words[i + 1], source.unwrap_or(""))
            } else if let Some((name, value)) = word.split_once('=')
                && !name.is_empty()
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                (name, trimmed(value))
            } else {
                continue;
            };
            if changes_the_shell || *word == "for" {
                known.retain(|(n, _)| n != name);
            }
            if is_source(value, extra) {
                known.push((name.to_string(), value.to_string()));
            }
        }
        lines.push(line);
    }
    lines.join("\n")
}

/// `$name` and `${name}` replaced, leaving `$name2` alone.
fn written_out(line: &str, name: &str, value: &str) -> String {
    let text = line.replace(&format!("${{{name}}}"), value);
    let plain = format!("${name}");
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(at) = rest.find(&plain) {
        let (before, tail) = rest.split_at(at);
        let after = tail.strip_prefix(plain.as_str()).unwrap_or(tail);
        out.push_str(before);
        if after.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_') {
            out.push_str(&plain);
        } else {
            out.push_str(value);
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

/// Readers that are not plain printers of their arguments. `raw` keeps the quoting
/// split as it came, since an interpreter's script is one logical argument.
fn other_reader(raw: &[&str], words: &[&str], extra: &[String]) -> Option<String> {
    let first = program(words.iter().find(|w| !w.is_empty())?);
    // `tr a-z A-Z <file` and `while read l; do echo $l; done <file`. Any other program
    // reading its stdin from a file is loading it, which is what the denial recommends.
    if PRINTERS.contains(&first) || first == "tr" || first == "done" {
        for (i, word) in raw.iter().enumerate() {
            let target = match *word {
                "<" => raw.get(i + 1).copied(),
                w if w.starts_with('<') && !w.starts_with("<<") => Some(w),
                _ => None,
            };
            if let Some(path) = target.map(trimmed)
                && is_source(path, extra)
            {
                return Some(path.to_string());
            }
        }
    }
    if first == "git"
        && let Some(sub) = words.get(1)
    {
        let shows = matches!(*sub, "show" | "diff" | "blame")
            || (*sub == "log" && words.iter().any(|w| *w == "-p" || *w == "--patch"));
        if shows {
            return words[2..]
                .iter()
                .map(|w| w.rsplit(':').next().unwrap_or(w))
                .find(|w| is_source(w, extra))
                .map(str::to_string);
        }
    }
    if first == "dd" {
        return words
            .iter()
            .filter_map(|w| w.strip_prefix("if="))
            .find(|w| is_source(w, extra))
            .map(str::to_string);
    }
    // A copy of a vault file is the file, readable later by a route the guard never sees.
    if COPIERS.contains(&first)
        && let Some(found) = words[1..].iter().find(|w| in_vault(w))
    {
        return Some(found.to_string());
    }
    if first == "cp" && words.iter().any(|w| w.starts_with("/dev/std")) {
        return words[1..]
            .iter()
            .find(|w| is_source(w, extra))
            .map(|w| w.to_string());
    }
    // Only among the interpreter's own options: `node app.js -e x` passes `-e` to the app.
    let script_given = words
        .iter()
        .skip_while(|w| w.is_empty())
        .skip(1)
        .take_while(|w| w.starts_with('-'))
        .any(|w| matches!(*w, "-c" | "-e"));
    if INTERPRETERS.contains(&first) && script_given {
        return raw
            .join(" ")
            .split(|c: char| !(c.is_ascii_alphanumeric() || "._/~-".contains(c)))
            .find(|w| is_source(w, extra))
            .map(str::to_string);
    }
    None
}

/// Where a printer sits in command position, so `gh pr create --body "cat the secret"`
/// is prose: first in the stage after any wrapper and assignment, or the command of
/// `ssh`, `sh -c` or `kubectl exec --`. `TOKEN=$(cat file) ./run` is not here: it loads
/// the value without printing it.
fn printer_position(stage: &[&str]) -> Option<usize> {
    stage.iter().enumerate().find_map(|(i, word)| {
        (PRINTERS.contains(&program(trimmed(word))) && in_command_position(stage, i)).then_some(i)
    })
}

/// Whether word `i` of a stage runs as a command: first after wrappers and
/// assignments, anywhere under `ssh`, after `--`, or the script of a shell's `-c`.
/// `grep -c` is not a shell, so its pattern is text (#1130).
fn in_command_position(stage: &[&str], i: usize) -> bool {
    if stage.first().is_some_and(|w| program(w) == "ssh") {
        return true;
    }
    let before = &stage[..i];
    // A `` ` `` or `$(` substitution runs wherever it sits, unless single quotes hold it,
    // with the quote state tracked, not counted: `"it's" "$(x)"` runs (#1148 review).
    let opens = stage[i].trim_start_matches('"');
    let after_open = i
        .checked_sub(1)
        .is_some_and(|p| matches!(stage[p].trim_start_matches('"'), "$(" | "`"));
    if (opens.starts_with('`') || opens.starts_with("$(") || after_open)
        && !in_single_quotes(&before.join(" "))
    {
        return true;
    }
    // `--`, or a `-c` option cluster (`-c`, `-lc`, `-ec`) of a shell that runs earlier in
    // the stage, so `bash -e -c "cat x"` hands it over and `grep -c` does not (#1148 review).
    let handed_over = match i.checked_sub(1).map(|p| stage[p]) {
        Some("--") => true,
        Some(o) if o.starts_with('-') && !o.starts_with("--") && o.ends_with('c') => {
            runs_a_shell_before(stage, i - 1)
        }
        _ => false,
    };
    after_wrappers(before) || handed_over
}

/// `sudo -u app cat x`, `env -i cat x`, `timeout 5 cat x`: only wrappers, their options,
/// a value after one, and assignments come before the command.
fn after_wrappers(before: &[&str]) -> bool {
    before.iter().enumerate().all(|(k, w)| {
        WRAPPERS.contains(&program(w))
            || (w.contains('=') && !w.starts_with('-'))
            || w.starts_with('-')
            || (k > 0 && before[k - 1].starts_with('-'))
            || (k > 0 && program(before[k - 1]) == "timeout")
    })
}

/// Whether a shell word sits outside quotes among the first `end` words, wherever it is:
/// `grep -c 'bash -e -c x'` names it as text (#1151), `docker run app sh -c` and
/// `busybox sh -c` run it. Fails closed on purpose: guessing where a command starts missed
/// launchers and leaked (#1155), so a bare shell name a command only prints
/// (`printf '%s' bash -c x`) is refused too. One pass over the quote state, never
/// recursive: a recursive version took 466 s on 26 repeated names.
fn runs_a_shell_before(stage: &[&str], end: usize) -> bool {
    first_shell(stage).is_some_and(|k| k < end)
}

/// The index of the first unquoted shell word, as `runs_a_shell_before` reads it.
fn first_shell(stage: &[&str]) -> Option<usize> {
    let mut quotes = Quotes::default();
    stage.iter().position(|w| {
        let lead: String = w.chars().take_while(|c| "\"'$(`".contains(*c)).collect();
        let (mut at_name, mut after) = (quotes.clone(), quotes.clone());
        at_name.read(&lead);
        after.read(w);
        // `'bash` leaves its quote open and is text; `"bash"` closes its own and runs.
        let own_quote = quotes.open.is_none() && after.open.is_none();
        let quoted = at_name.open.is_some() && !own_quote;
        let name = program(trimmed(w).trim_start_matches("$("));
        quotes = after;
        quotes.read(" ");
        !quoted && SHELLS.contains(&name)
    })
}

/// Whether the end of `text` sits inside single quotes, as sh reads it.
fn in_single_quotes(text: &str) -> bool {
    let mut quotes = Quotes::default();
    quotes.read(text);
    quotes.open == Some('\'')
}

/// sh quote state: the quote open now, and for each `$(` entered, the quote it left, so
/// `"$( bash -c x)"` reads `bash` as code and the `"` comes back at `)` (#1152 review).
#[derive(Default, Clone)]
struct Quotes {
    open: Option<char>,
    outer: Vec<Option<char>>,
}

impl Quotes {
    fn read(&mut self, text: &str) {
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match (self.open, c) {
                (None | Some('"'), '$') if chars.peek() == Some(&'(') => {
                    chars.next();
                    self.outer.push(self.open.take());
                }
                (None, ')') if !self.outer.is_empty() => {
                    self.open = self.outer.pop().flatten();
                }
                (None, '\'' | '"') => self.open = Some(c),
                (Some(q), _) if c == q => self.open = None,
                (None | Some('"'), '\\') => {
                    chars.next();
                }
                _ => {}
            }
        }
    }
}

/// The first argument of a printer that names a source. A quoted pattern is skipped
/// whole, since whitespace split it, and a redirection's target is written, not printed.
fn source_argument<'a>(name: &str, args: &[&'a str], extra: &[String]) -> Option<&'a str> {
    let plain = |w: &&&str| trimmed(w) == "-e" || trimmed(w) == "-f";
    let mut skip_pattern = TAKES_A_PATTERN.contains(&name) && !args.iter().any(|w| plain(&w));
    let mut skip_target = false;
    let mut open_quote = None;
    let mut options_ended = false;
    for raw in args.iter().copied() {
        if let Some(q) = open_quote {
            if raw.contains(q) {
                open_quote = None;
            }
            continue;
        }
        let word = trimmed(raw);
        if skip_target {
            skip_target = false;
            continue;
        }
        if is_redirection(word) {
            skip_target = matches!(word, ">" | ">>" | "1>" | "1>>" | "2>" | "2>>");
            continue;
        }
        if word == "--" {
            options_ended = true;
            continue;
        }
        if word.starts_with('-') && !options_ended {
            continue;
        }
        if skip_pattern {
            skip_pattern = false;
            if let Some(q) = raw.chars().next().filter(|c| matches!(c, '\'' | '"'))
                && raw.matches(q).count() == 1
            {
                open_quote = Some(q);
            }
            continue;
        }
        if is_source(word, extra) {
            return Some(word);
        }
    }
    None
}

/// The pre-hook's refusal, naming what to run instead so the agent does not try
/// another filter.
pub fn denial(source: &str) -> String {
    format!(
        "Contexere refused this: it would print {source} into the model's context, and filtering \
         it with sed or cut only changes the shape, not the values. To use the values, load them \
         without printing (`. file`, `jq --rawfile x file | curl -d @-`). To inspect the file, use \
         `wc -l`, `stat`, `shasum`, `cmp` or `grep -c`. Ask the user to read it if you need its contents."
    )
}

/// What a fail-closed reply holds instead of the bytes: their shape only.
pub fn summary(source: &str, content: &str) -> String {
    let split = |l: &str| -> Vec<usize> {
        l.split(|c: char| c.is_whitespace() || matches!(c, ',' | '=' | ':'))
            .filter(|f| !f.is_empty())
            .map(str::len)
            .collect()
    };
    let lines = content.lines().count();
    let widths: Vec<Vec<usize>> = content.lines().map(split).collect();
    let columns = widths.iter().map(Vec::len).max().unwrap_or(0);
    let shown: Vec<String> = widths
        .iter()
        .take(5)
        .map(|w| w.iter().map(usize::to_string).collect::<Vec<_>>().join(" "))
        .collect();
    format!(
        "[CONTEXERE: output of {source} withheld, it is a credential source. {lines} lines, up to \
         {columns} columns, field lengths by line: {}]",
        shown.join(" / ")
    )
}

fn names_a_secret(cell: &str) -> bool {
    let cell = cell
        .trim()
        .trim_matches('"')
        .to_lowercase()
        .replace(['_', '-'], " ");
    [
        "secret",
        "access key",
        "password",
        "passwd",
        "private key",
        "api key",
    ]
    .iter()
    .any(|w| cell.contains(w))
        || cell.split_whitespace().any(|w| w == "token")
}

/// Code, `path:line:` from grep, a URL and a dict all hold these inside a cell, and a
/// list of column names does not. A split cuts code's brackets apart, while a column such
/// as `last_login (UTC)` keeps its pair.
fn reads_as_a_column(cell: &str) -> bool {
    let name = cell.trim().strip_suffix(':').unwrap_or(cell.trim());
    let pairs = |open, close| name.matches(open).count() == name.matches(close).count();
    !name.contains(['=', ';', ':']) && pairs('(', ')') && pairs('[', ']') && pairs('{', '}')
}

/// A number or a date is a value, and no header names a column `1262` or `2026-12-15`:
/// a `gh issue list` row whose title ended in `TOKEN_ENV` masked every title under it (#1263).
/// Only with a sentence beside it: `SELECT 1, password` still prints a `1,password` header
/// (review of #1264).
fn reads_as_data(cell: &str) -> bool {
    let c = cell.trim();
    c.chars().any(|ch| ch.is_ascii_digit())
        && c.chars()
            .all(|ch| ch.is_ascii_digit() || matches!(ch, '-' | '.' | '/'))
}

/// A CSV or TSV whose header names a secret, with those columns hidden on every
/// row, and the count hidden. A row of another width is hidden whole, since its
/// columns cannot be trusted to line up. `None` when there is nothing to hide, or
/// when the output is prose whose first line happens to hold a comma (#1015).
pub fn mask_named_columns(content: &str) -> Option<(String, usize)> {
    let mut lines = content.lines();
    let header = lines.next()?;
    // A Markdown heading, bullet or quote is prose that happens to hold a comma (#1133).
    let head = header.trim_start();
    if head.starts_with("# ")
        || head.starts_with("##")
        || ["- ", "* ", "> "].iter().any(|m| head.starts_with(m))
    {
        return None;
    }
    let delimiter = ['\t', ','].into_iter().find(|d| header.contains(*d))?;
    let cells: Vec<&str> = header.split(delimiter).collect();
    let hidden: Vec<usize> = cells
        .iter()
        .enumerate()
        .filter(|(_, c)| names_a_secret(c))
        .map(|(i, _)| i)
        .collect();
    // One quoted string and a trailing comma is an item in a code list (#1120). A real
    // header with an empty last column, `user,password,`, names two columns (#1132 review).
    let named: Vec<&str> = cells
        .iter()
        .map(|c| c.trim())
        .filter(|c| !c.is_empty())
        .collect();
    let list_item = delimiter == ','
        && header.trim_end().ends_with(',')
        && matches!(named.as_slice(), [only] if ['"', '\''].iter().any(|q| {
            only.len() > 1 && only.starts_with(*q) && only.ends_with(*q)
        }));
    if hidden.is_empty()
        || cells.len() < 2
        || list_item
        || !cells.iter().all(|c| reads_as_a_column(c))
        || (cells.iter().any(|c| reads_as_data(c))
            && hidden.iter().all(|&i| {
                cells[i].split_whitespace().count() >= crate::guard::limits::MIN_PROSE_WORDS
            }))
    {
        return None;
    }
    // A quote can hold the delimiter, so a split cannot be trusted to line up. Such a
    // record is withheld rather than parsed.
    let header_quoted = header.contains('"');
    // A sentence ends in punctuation after several words. `notes:` is still a column.
    let last = cells.last().map_or("", |c| c.trim_end());
    if last.ends_with(['.', '!', '?', ':']) && last.split_whitespace().count() > 1 {
        return None;
    }
    // A secret may hold the delimiter, so width cannot decide this: `name,token` over
    // `alice,x,y` is still a table. A line with no delimiter is not a row, and output
    // made mostly of those is prose, unless a quote may be spreading a record over lines.
    let rows: Vec<&str> = content
        .lines()
        .skip(1)
        .filter(|l| !l.trim().is_empty())
        .collect();
    let row_shaped = rows.iter().filter(|l| l.contains(delimiter)).count();
    if !header_quoted && !rows.iter().any(|l| l.contains('"')) && row_shaped * 2 < rows.len() {
        return None;
    }
    let mut out = vec![header.to_string()];
    let mut count = 0;
    for line in lines {
        if line.trim().is_empty() {
            out.push(line.to_string());
            continue;
        }
        let row: Vec<&str> = line.split(delimiter).collect();
        if header_quoted || line.contains('"') || row.len() != cells.len() {
            count += 1;
            out.push("[REDACTED]".to_string());
            continue;
        }
        let kept: Vec<&str> = row
            .iter()
            .enumerate()
            .map(|(i, c)| {
                if hidden.contains(&i) {
                    count += 1;
                    "[REDACTED]"
                } else {
                    c
                }
            })
            .collect();
        out.push(kept.join(&delimiter.to_string()));
    }
    (count > 0).then(|| (out.join("\n") + "\n", count))
}

/// Output with a secret CSV column masked, then every credential hidden in place, as
/// the post-hook delivers it. `exec` and pipe mode ran only the second half, so a
/// `password` column reached the model there (#1138).
pub fn redact_output(content: &str) -> Option<(String, u32)> {
    let Some((body, count)) = mask_named_columns(content) else {
        return crate::distillers::system_ops::redact_in_place(content);
    };
    let count = u32::try_from(count).unwrap_or(u32::MAX);
    // The other cells still get the shape-based redactor.
    Some(
        match crate::distillers::system_ops::redact_in_place(&body) {
            Some((rest, more)) => (rest, count.saturating_add(more)),
            None => (body, count),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn sees_the_vault_through_a_linked_config_dir() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("disk/contexere");
        std::fs::create_dir_all(real.join("vault")).unwrap();
        let link = dir.path().join("home/.contexere");
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let roots = [link.join("vault")];
        assert!(under_any(&real.join("vault/identity"), &roots));
        assert!(under_any(&real.join("vault"), &roots));
        assert!(!under_any(&real.join("other/identity"), &roots));
    }

    /// The dev-only list is the user's word about a project (#1118).
    #[test]
    fn exempts_only_a_listed_env_file_inside_a_work_tree() {
        let root = tempfile::tempdir().expect("tmp");
        let home = root.path().join("home");
        let repo = home.join("proj");
        let loose = root.path().join("loose");
        std::fs::create_dir_all(repo.join(".git")).expect("repo");
        // Home is a dotfiles repo too, which must not make `~/.env` exempt.
        std::fs::create_dir_all(home.join(".git")).expect("dotfiles");
        std::fs::create_dir_all(&loose).expect("dir");
        let dev = vec![
            format!("{}/.env.*", repo.display()),
            "~/.env".to_string(),
            format!("{}/.env", loose.display()),
        ];
        // Relative, absolute and `..` forms of a listed file under a work tree.
        assert!(exempt_dev_env(".env.local", &dev, &repo, &home));
        assert!(exempt_dev_env(
            "~/proj/.env.development",
            &dev,
            &repo,
            &home
        ));
        assert!(exempt_dev_env(
            "../.env.local",
            &dev,
            &repo.join("src"),
            &home
        ));
        // Not listed, in the home directory itself, or outside any work tree.
        assert!(!exempt_dev_env(".env", &dev, &repo, &home));
        assert!(!exempt_dev_env("~/.env", &dev, &repo, &home));
        assert!(!exempt_dev_env(
            &format!("{}/.env", loose.display()),
            &dev,
            &repo,
            &home
        ));
        // `*` stays inside one path segment.
        assert!(!exempt_dev_env("sub/.env.local", &dev, &repo, &home));
        assert!(!exempt_dev_env(".env.local", &[], &repo, &home));
    }

    #[cfg(unix)]
    #[test]
    fn judges_a_listed_link_by_where_it_points_and_refuses_a_capped_file() {
        let root = tempfile::tempdir().expect("tmp");
        let home = root.path().join("home");
        let repo = home.join("proj");
        std::fs::create_dir_all(repo.join(".git")).expect("repo");
        std::fs::write(home.join(".env"), "A=1").expect("home env");
        std::os::unix::fs::symlink(home.join(".env"), repo.join(".env.local")).expect("link");
        let big = "B=x\n".repeat(crate::guard::limits::HOST_OUTPUT_CAP / 4 + 1);
        std::fs::write(repo.join(".env.big"), big).expect("big");
        std::fs::write(repo.join(".env.dev"), "C=1").expect("dev");
        let dev = vec![format!("{}/.env.*", repo.display())];
        assert!(!exempt_dev_env(".env.local", &dev, &repo, &home));
        assert!(!exempt_dev_env(".env.big", &dev, &repo, &home));
        assert!(exempt_dev_env(".env.dev", &dev, &repo, &home));
    }

    #[test]
    fn keeps_the_exemption_to_reads_in_this_directory() {
        for c in [
            "cd prod && cat .env.local",
            "ssh host 'cat .env.local'",
            "docker exec app cat .env.local",
            "git -C ../prod show HEAD:.env.local",
        ] {
            assert!(reads_elsewhere(c), "{c}");
        }
        assert!(!reads_elsewhere("cat .env.local"));
        assert!(!reads_elsewhere("grep -w TOKEN .env.local"));
        assert!(!reads_elsewhere("grep -C 2 TOKEN .env.local"));
        assert!(reads_elsewhere("make -C prod show-.env.local"));
    }

    /// An exempted file still goes through the redactor, so a live key stays hidden.
    #[test]
    fn hides_a_live_key_printed_from_a_dev_env() {
        let text =
            "API_URL=http://localhost:3000\nPAYMENTS=KEY_VALUE\nSTRIPE_SECRET_KEY=KEY_VALUE\n"
                .replace(
                    "KEY_VALUE",
                    &["sk_", "live_", "51HcQe2Lk7Rz9WmXbT4vYpNa"].concat(),
                );
        let (out, count) = redact_output(&text).expect("a live key is redacted");
        assert!(!out.contains("51HcQe2Lk7Rz9WmXbT4vYpNa"), "{out}");
        assert!(out.contains("API_URL=http://localhost:3000"), "{out}");
        assert_eq!(count, 2);
    }

    /// Shapes written in good faith that printed a source without being seen
    /// (GHSA-v3fc-v69m-9v8h).
    #[test]
    fn prose_that_mentions_a_secret_is_not_a_table() {
        // A sentence, then a README whose lines hold commas too.
        let long = "A platform for securing secrets, certificates, access, and agents.\n\
                    first plain line, with a comma\nanother, with one\none more, two more\n";
        assert!(mask_named_columns(long).is_none());
        // No full stop, so only the rows can tell.
        let short = "Manage secrets, certificates, and agents\nno comma here\nnor here\none, two\n";
        assert!(mask_named_columns(short).is_none());
    }

    /// Output seen for real, or one edit away from it.
    #[test]
    fn leaves_code_grep_and_tool_rows_unmasked() {
        for output in [
            "src/auth.py:12:def login(user, password, retries=3):\n    return login(user, password)\n    save(user, retries)\n",
            "def login(user, password, retries=3):\n    check(user, password)\n",
            "check(user, password)\nfoo(a, b)\n",
            "src/a.rs:3:fn check(password: &str, user: &str) -> bool {\n    check(password, user)\n",
            "abc123 fix: hide password, token and key\ndef456 chore: bump, tidy\n",
            "{'user': 'alice', 'password': 'x'}\nname, age\n",
            "secrets\tpass\t4s\thttps://github.com/o/r/actions/runs/1\t\ntest\tpass\t9s\thttps://github.com/o/r/actions/runs/2\t\n",
        ] {
            assert!(mask_named_columns(output).is_none(), "{output}");
        }
    }

    /// A Markdown heading with a comma and "API key" hid the paragraph under it (#1133).
    #[test]
    fn a_markdown_heading_or_bullet_is_not_a_header() {
        let row = "- **Decision:** a request made with an API key is refused, and never \
                   sees it, whoever made it. One exception (`GET /v1/p/:id`), which a \
                   member may do (#89).\n";
        for head in [
            "#### 14. An API key is never an admin, and the key belongs to a service account\n",
            "# api_key, password\n",
            "- api key, then the password\n",
            "> the secret, and the token\n",
        ] {
            let output = format!("{head}{row}");
            assert!(mask_named_columns(&output).is_none(), "{output}");
        }
        // No space after `#` can still be a commented CSV header.
        let csv = "#user,password\nalice,opaque-private-value\n";
        let (out, _) = mask_named_columns(csv).expect("hidden");
        assert!(!out.contains("opaque"), "{out}");
    }

    /// Both halves run: the column, then a credential in another cell (#1138).
    #[test]
    fn redact_output_masks_the_column_and_the_other_cells() {
        let key = concat!("AK", "IA", "IOSFODNN7", "EXAMPLE");
        let csv = format!("user,password,note\nalice,canary-col-1138,{key}\n");
        let (out, count) = redact_output(&csv).expect("hidden");
        assert!(!out.contains("canary-col-1138"), "{out}");
        assert!(!out.contains(key), "{out}");
        assert_eq!(count, 2, "{out}");
    }

    #[test]
    fn redact_output_leaves_plain_text_alone() {
        assert_eq!(redact_output("plain text\n"), None);
    }

    /// A JS array item naming a secret, then a bracketed row: every later line used
    /// to be hidden, other commands' output included (#1120).
    #[test]
    fn a_code_list_item_is_not_a_header() {
        let output = "\"automation.webhook_secret_rotate\",\n      ],\n      \
                      [\"POST\", \"/v1/auth/login\", \"auth.login\"],\nhello world\n";
        assert!(mask_named_columns(output).is_none());
        let single = output.replace(
            "\"automation.webhook_secret_rotate\"",
            "'automation.webhook_secret_rotate'",
        );
        assert!(mask_named_columns(&single).is_none(), "{single}");
        // A table whose last column is empty is still a table (#1132 review).
        let csv = "user,password,\nalice,opaque-private-value,\n";
        let (out, _) = mask_named_columns(csv).expect("hidden");
        assert!(!out.contains("opaque"), "{out}");
    }

    #[test]
    fn a_long_column_name_and_a_multiline_value_stay_hidden() {
        let long = "user,token for production service account\nalice,opaque-one\nbob,opaque-two\n";
        let (out, _) = mask_named_columns(long).expect("hidden");
        assert!(!out.contains("opaque"), "{out}");

        let unit = "user,password,last_login (UTC)\nalice,opaque-one,today\n";
        let (out, _) = mask_named_columns(unit).expect("hidden");
        assert!(!out.contains("opaque"), "{out}");

        let colon = "user,password,notes:\nalice,opaque-one,production\n";
        let (out, _) = mask_named_columns(colon).expect("hidden");
        assert!(!out.contains("opaque"), "{out}");

        let multi = "user,password\nalice,\"one\ntwo\nthree\nfour\nfive\"\n";
        let (out, _) = mask_named_columns(multi).expect("hidden");
        for value in ["one", "two", "three", "four", "five"] {
            assert!(!out.contains(value), "{out}");
        }
    }

    /// A listing row is not a header, whatever its last cell says (#1263).
    #[test]
    fn a_row_with_a_number_or_date_cell_is_not_a_header() {
        for output in [
            "1262\t2026-12-15\t\tan env var name under TOKEN_ENV\n1261\t2026-12-15\tbug\tplain title\n",
            "42,rotate the api key now\n43,second title\n",
            "1.2,the password reset flow\n1.3,next\n",
        ] {
            assert!(mask_named_columns(output).is_none(), "{output}");
        }
        // A constant selected beside a real column is still a header.
        let (out, _) = mask_named_columns("1,password\n1,opaque-one\n").expect("hidden");
        assert!(!out.contains("opaque"), "{out}");
    }

    #[test]
    fn one_odd_row_does_not_deliver_a_real_table() {
        let csv = "user,password\nalice,opaque-one\nbob,opaque-two\ncarol,opaque,three\n";
        let (out, _) = mask_named_columns(csv).expect("hidden");
        for value in ["opaque-one", "opaque-two", "opaque,three"] {
            assert!(!out.contains(value), "{out}");
        }
    }

    #[test]
    fn sees_the_shell_shapes_and_files_it_used_to_miss() {
        for command in [
            "cat<.env",
            "{ cat .env; }",
            "if true; then cat .env; fi",
            "for f in .env; do cat $f; done",
            "for f in notes.txt .env; do cat \"$f\"; done",
            "f=.env; cat $f; f=notes.txt",
            "f=.env; env f=notes.txt true; cat \"$f\"",
            "f=.env; f=notes.txt make; cat $f",
            "f=.env; cat $f",
            "f=.env; cat \"${f}\"",
            "while read l; do echo $l; done < .env",
            "tr a-z A-Z < .env",
            "dd if=.env",
            "diff .env /dev/null",
            "cp .env /dev/stdout",
            "git show HEAD:.env",
            "git log -p -- .env",
            "git diff .env",
            "jq . .env",
            "eval \"cat .env\"",
            "python3 -c 'print(open(\".env\").read())'",
            "cat ~/.netrc",
            "cat ~/.pgpass",
            "cat ~/.npmrc",
            "cat ~/.docker/config.json",
            "cat ~/.kube/config",
            "cat id_rsa",
            "cat deploy/key.pem",
            "cat prod.tfvars",
            "cat service-account.json",
            "cat .git-credentials",
            "cat ca.key",
            "cat server-cert-key.pem",
            "python3 -u -c 'print(open(\".env\").read())'",
        ] {
            assert!(printed(command), "{command}");
        }
    }

    /// Reading without printing is what the denial tells the agent to do.
    #[test]
    fn leaves_alone_what_uses_a_source_without_printing_it() {
        for command in [
            "wc -l < .env",
            ". .env",
            "gh auth login --with-token < .npmrc",
            "jq --rawfile x .env -n '$x | length'",
            "git add .env",
            "git log -- .env",
            "git status",
            "cat cert.pem",
            "cat fullchain.pem",
            "cat ca.pem",
            "cat public.key",
            "node server.js -e .env",
            "python3 tool.py -c prod.key",
            "cat id_rsa.pub",
            "cat <<EOF",
            "python3 -c 'print(1)'",
            "cp .env .env.bak",
            "f=main.rs; cat $f",
            "f=.env; f=notes.txt; cat \"$f\"",
            "f=.env; fa=notes.txt; cat $fa",
            "for f in a.rs b.rs; do cat $f; done",
        ] {
            assert!(!printed(command), "{command}");
        }
    }

    fn printed(command: &str) -> bool {
        printed_source(command, &[]).is_some()
    }

    /// The vault and its backups are sources; a listing prints names only (#1094).
    #[test]
    fn refuses_reads_and_copies_of_the_vault_but_not_a_listing() {
        for c in [
            "cat ~/.contexere/vault/identity",
            "cp ~/.contexere/vault/gh.age /tmp",
            "cat ~/.contexere/vault/*",
            "head $HOME/.contexere/backups/20261216T000000Z/claude-settings.json.age",
            "cp -r ~/.contexere/vault /tmp/v",
            "security find-generic-password -s contexere-vault -a identity -w",
            "cd ~/.contexere/vault && cat identity",
            "cd ~/.contexere && cat vault/identity",
            "cat \"$HOME\"/.contexere/vault/identity",
        ] {
            assert!(printed(c), "{c}");
        }
        for c in [
            "ls ~/.contexere/vault",
            "ls -la ~/.contexere/vault/",
            "cd ~/.contexere/vault && ls",
        ] {
            assert!(!printed(c), "{c}");
        }
    }

    #[test]
    fn spots_contexere_run_in_any_stage() {
        for c in [
            "contexere run --env T=vault:gh -- printenv T",
            "/opt/homebrew/bin/contexere run --env T=vault:gh -- env",
            "cd /tmp && contexere run --env T=vault:gh -- env",
            "true || sudo contexere run --env T=vault:gh -- env",
            "echo x | contexere run --env T=vault:gh -- cat",
            "bash -c 'contexere run --env T=vault:gh -- env'",
            "echo $(contexere run --env T=vault:gh -- env)",
            "bash -c \"true; contexere run --env T=vault:gh -- env\"",
            "contexere r\"\"un --env T=vault:gh -- printenv T",
            "con''texere run --env T=vault:gh -- env",
            "contexere r\\un --env T=vault:gh -- env",
            "C:\\bin\\contexere.exe run --env T=vault:gh -- env",
        ] {
            assert!(runs_contexere_run(c), "{c}");
        }
        for c in [
            "contexere vault list",
            "contexere vault adopt --plan",
            "contexere doctor",
            "echo contexere run",
            "gh issue create --body 'see contexere run'",
            "git commit -m \"docs; contexere run needs a TTY\"",
            "gh pr create --body \"$(cat <<'EOF'\ncontexere run needs a TTY\nEOF\n)\"",
        ] {
            assert!(!runs_contexere_run(c), "{c}");
        }
    }

    #[test]
    fn refuses_a_plain_read_of_each_default_source() {
        for c in [
            "cat ~/.aws/credentials",
            "cat ~/.config/gh/hosts.yml",
            "cat .env",
            "head -3 .env.local",
            "cat ~/.storage-creds",
            "cat creds.csv",
            "tail ~/.ssh/id_ed25519",
            "cat k8s/secrets.yaml",
        ] {
            assert!(printed(c), "{c}");
        }
    }

    #[test]
    fn refuses_a_filter_that_only_changes_the_shape() {
        assert!(printed("sed 's/=.*/=x/' .env"));
        assert!(printed("cat .env | sed 's/=/ /'"));
        assert!(printed("grep -e TOKEN .env"));
        assert!(printed("sort < .env"));
    }

    #[test]
    fn refuses_inside_ssh_and_a_shell() {
        assert!(printed("ssh host 'cat ~/.env'"));
        assert!(printed("bash -c \"cat .env\""));
    }

    #[test]
    fn refuses_past_a_wrapper_or_a_passthrough_prefix() {
        assert!(printed("CONTEXERE_PASSTHROUGH=1 cat .env"));
        assert!(printed("omni exec cat .env"));
    }

    #[test]
    fn refuses_the_remote_sources() {
        assert!(printed("crontab -l"));
        assert!(printed("ssh host crontab -l"));
        assert!(printed("systemctl cat app"));
        assert!(printed("docker inspect app"));
    }

    #[test]
    fn refuses_past_a_wrappers_own_options() {
        assert!(printed("sudo -u app cat /app/.env"));
        assert!(printed("env -i cat .env"));
    }

    #[test]
    fn refuses_a_pattern_that_only_looks_like_a_safe_flag() {
        assert!(printed("grep -e '-client' .env"));
        assert!(printed("grep -- -c .env"));
    }

    #[test]
    fn refuses_docker_inspect_when_a_later_stage_has_the_flag() {
        assert!(printed("docker inspect app | cut -f 1"));
    }

    #[test]
    fn allows_counting_a_remote_source() {
        assert!(!printed("crontab -l | wc -l"));
    }

    #[test]
    fn knows_a_windows_path_and_program() {
        assert!(is_source("C:\\project\\.env", &[]));
        assert!(is_source("C:\\Users\\me\\.ssh\\id_ed25519", &[]));
        assert!(printed("cat.exe .env"));
    }

    #[test]
    fn allows_a_formatted_docker_inspect() {
        assert!(!printed("docker inspect -f '{{.State.Status}}' app"));
    }

    /// A source named as text is not read: a pattern, a title, a quoted heredoc (#1130).
    #[test]
    fn allows_a_source_named_as_text() {
        for c in [
            "grep -c \"docker inspect\" README.md",
            "grep -c \"cat .env\" notes.md",
            "gh issue create --title 'agents run `docker inspect` on it' --body-file b.md",
            "cat > notes.md <<'EOF'\nAgents run `docker inspect` on a broken container.\ndocker inspect web\nEOF",
            "cat > probe.py <<'PYEOF'\ncmds = r'''python3 -c \"print(open('.env').read())\"\ncat ./.env'''\nPYEOF\nwc -l probe.py",
        ] {
            assert!(!printed(c), "{c}");
        }
    }

    /// Still refused wherever the shell runs it (#1130).
    #[test]
    fn refuses_a_source_in_command_position() {
        for c in [
            "docker inspect web",
            "sudo docker inspect web | jq .",
            "timeout 5 docker inspect web",
            "echo `docker inspect web`",
            "echo \"$(docker inspect web)\"",
            "bash -c \"docker inspect web\"",
            "bash <<'EOF'\ncat .env\nEOF",
            "cat > x.md <<'EOF'\ntext\nEOF\ncat .env",
            "cat <<EOF\nx\nEOF\ndocker inspect web",
        ] {
            assert!(printed(c), "{c}");
        }
    }

    /// The bypasses review of #1148 found in the first version of command position.
    #[test]
    fn refuses_the_shapes_review_found() {
        for c in [
            "echo \"<<'EOF'\"\ncat ~/.netrc\nEOF",
            "bash -e -c \"cat ~/.netrc\"",
            ". /dev/stdin <<'EOF'\ncat ~/.netrc\nEOF",
            "echo \"it's\" \"$(docker inspect web)\"",
            "( docker inspect web )",
        ] {
            assert!(printed(c), "{c}");
        }
    }

    /// A shell inside a grep pattern hands nothing over (#1151).
    #[test]
    fn allows_a_shell_named_inside_a_pattern() {
        assert!(!printed("grep -c 'bash -e -c docker inspect' README.md"));
    }

    /// A shell a container command launches still hands over its `-c` (#1152 review).
    #[test]
    fn refuses_a_shell_launched_in_a_container() {
        for c in [
            "docker exec app sh -c \"cat .env\"",
            "docker exec app \"bash\" -c \"cat .env\"",
            "docker run --rm app sh -c 'cat .env'",
            "busybox sh -c 'cat .env'",
        ] {
            assert!(printed(c), "{c}");
        }
    }

    /// A shell inside a quoted substitution runs (#1152 review, round 2).
    #[test]
    fn refuses_a_shell_inside_a_quoted_substitution() {
        assert!(printed("echo \"$( bash -c 'cat .env')\""));
    }

    /// Fails closed: an unquoted shell name counts even when a command only prints it,
    /// since guessing where commands start leaked launchers (#1155).
    #[test]
    fn refuses_an_unquoted_shell_name_even_as_an_argument() {
        assert!(printed("printf '%s\\n' bash -c 'docker inspect'"));
    }

    /// Shell names repeated inside quotes stay linear: the first version doubled its
    /// work per repetition, 63 ms at 20 (#1152 review).
    #[test]
    fn checks_repeated_quoted_shell_names_in_linear_time() {
        let command = format!("printf '%s' '{}cat'", "bash -c ".repeat(26));
        let start = std::time::Instant::now();
        assert!(!printed(&command));
        assert!(
            start.elapsed() < std::time::Duration::from_secs(1),
            "{:?}",
            start.elapsed()
        );
    }

    /// A long script is checked in linear time, with and without the name in it (#1094).
    #[test]
    fn checks_a_long_script_for_contexere_run_in_linear_time() {
        for word in ["print", "contexere"] {
            let body = format!("x = 1; {word}(x)\n").repeat(2000);
            let command = format!("python3 -c \"{body}\"");
            let start = std::time::Instant::now();
            assert!(!runs_contexere_run(&command));
            assert!(
                start.elapsed() < std::time::Duration::from_secs(1),
                "{:?}",
                start.elapsed()
            );
        }
    }

    /// A heredoc inside a double-quoted substitution is text (#1151).
    #[test]
    fn allows_a_heredoc_inside_a_quoted_substitution() {
        assert!(!printed(
            "printf '%s\\n' \"$(cat <<'EOF'\ncat .env\nEOF\n)\""
        ));
    }

    /// A shell named in a comment does not make the heredoc a script (#1148 review).
    #[test]
    fn allows_a_heredoc_whose_comment_names_a_shell() {
        assert!(!printed(
            "cat > notes.md <<'EOF' # bash examples\ncat .env\nEOF"
        ));
    }

    #[test]
    fn keeps_every_command_the_issue_requires() {
        for c in [
            ". .env",
            "source .env",
            "jq --rawfile x .env '.' | curl -d @- https://example.com",
            "wc -l .env",
            "stat .env",
            "shasum .env",
            "cmp .env .env.bak",
            "cat .env | wc -l",
            "grep -c TOKEN .env",
            "sed -i 's/a/b/' .env",
        ] {
            assert!(!printed(c), "{c}");
        }
    }

    #[test]
    fn allows_writing_to_a_source() {
        assert!(!printed("cat > .env"));
        assert!(!printed("cat template >> .env"));
        assert!(!printed("cat notes 2>&1"));
    }

    #[test]
    fn allows_prose_and_a_multi_word_pattern_that_mention_a_secret() {
        assert!(!printed("gh pr create --body \"cat the secret file\""));
        assert!(!printed("grep -n \"fn store_credential\" src/vault.rs"));
    }

    #[test]
    fn refuses_a_read_through_a_container_exec() {
        assert!(printed("kubectl exec pod -- cat /app/.env"));
    }

    #[test]
    fn allows_loading_a_value_into_a_variable() {
        assert!(!printed("TOKEN=$(cat ~/.storage-creds) ./run.sh"));
    }

    #[test]
    fn allows_a_later_stage_whose_pattern_names_a_secret() {
        assert!(!printed("cat notes | grep -n secret"));
        assert!(!printed("git log | sed -n 1p | grep credentials"));
    }

    #[test]
    fn allows_a_pattern_or_a_file_that_is_only_about_secrets() {
        for c in [
            "grep -rn secret src/",
            "grep credentials README.md",
            "cat src/secret_store.rs",
            "cat docs/credentials.md",
            "cat .env.example",
            "cat ~/.ssh/id_ed25519.pub",
            "cat Cargo.toml",
        ] {
            assert!(!printed(c), "{c}");
        }
    }

    #[test]
    fn reads_the_users_own_list() {
        let extra = vec!["~/.portal-key".to_string()];
        assert!(printed_source("cat ~/.portal-key", &extra).is_some());
        assert!(printed_source("cat ~/.portal-key", &[]).is_none());
    }

    #[test]
    fn summary_holds_no_fragment_of_the_value() {
        let secret = "wJalrXUtnFEMIK7MDENGbPxRfiCYEXAMPLEKEY01";
        let out = summary(".env", &format!("AKIAIOSFODNN7EXAMPLE {secret}\n"));
        assert!(!out.contains("wJalrXUt"));
        assert!(!out.contains("AKIAIOSF"));
        assert!(out.contains("1 lines") && out.contains("20 40"));
    }

    #[test]
    fn hides_every_secret_column_on_every_row() {
        let csv = "User Name,Access Key Id,Secret Access Key\nalice,AKIAONE,sekretone\nbob,AKIATWO,sekrettwo\n";
        let (out, count) = mask_named_columns(csv).expect("hidden");
        assert_eq!(count, 4);
        assert!(out.contains("alice,[REDACTED],[REDACTED]"));
        assert!(!out.contains("sekret") && !out.contains("AKIA"));
    }

    #[test]
    fn withholds_a_record_a_quote_could_split() {
        let csv = "name,\"password, current\"\nalice,\"prefix,opaque-secret\"\n";
        let (out, _) = mask_named_columns(csv).expect("hidden");
        assert!(!out.contains("opaque-secret"));
    }

    #[test]
    fn hides_a_row_of_another_width_whole() {
        let (out, _) = mask_named_columns("name,token\nalice,x,y\n").expect("hidden");
        assert!(!out.contains("alice"));
    }

    #[test]
    fn leaves_a_table_with_no_secret_column_alone() {
        assert!(mask_named_columns("name,tokens_used\nalice,12\n").is_none());
        assert!(mask_named_columns("just some prose, with a comma\n").is_none());
    }
}
