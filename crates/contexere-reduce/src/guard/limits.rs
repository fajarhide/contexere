pub const MAX_INPUT: usize = 16 * 1024 * 1024;
pub const WARN_INPUT: usize = 1024 * 1024;

/// Maximum nesting accepted while identifying parenthesized code in secrets.
pub const MAX_PARENTHESES_DEPTH: usize = 32;

/// A run of letters and digits this long inside a weak `*_key` value is a secret,
/// not a name: a 32-character hex key passed as an identifier (#1107).
pub const MIN_SECRET_RUN: usize = 16;

/// Longest element of a list read as labels under `auth` or a grant key (#1307).
pub const MAX_LABEL_LEN: usize = 39;
/// A run mixing letters and digits this long makes a label read as a secret:
/// `hunter2` (#1307).
pub const MIN_LABEL_SECRET_RUN: usize = 6;

/// A quoted value needs this many words to read as a sentence, not a passphrase (#1209).
pub const MIN_PROSE_WORDS: usize = 4;

/// A URL password of only `x` or `*` this long is a stand-in, not a value (#1210).
pub const MIN_PLACEHOLDER_RUN: usize = 3;

/// The audit log rotates at this size (#1098).
pub const AUDIT_MAX_BYTES: u64 = 10 * 1024 * 1024;
/// Rotated audit files kept beside the live one: `audit.jsonl.1` to `.3` (#1098).
pub const AUDIT_KEEP: u32 = 3;

/// A URL path segment longer than this may be a webhook's secret, so the URL stays hidden (#1262).
pub const MAX_ENDPOINT_SEGMENT: usize = 12;
/// Longest quoted file name taken as where a key is read from, not the key (#1251).
pub const MAX_SOURCE_FILE_NAME: usize = 64;
/// Longest extension of that file name: `txt`, `json`, `toml` fit; `battery` does not.
pub const MAX_FILE_EXTENSION: usize = 4;

/// How long `exec` waits for stderr after the command exits: a background process
/// can hold it open long after the command is done (#1037 review).
pub const STDERR_DRAIN: std::time::Duration = std::time::Duration::from_secs(2);

/// Hard ceiling on what either hook path hands back. Shared so both paths cut at
/// the same size (#219). Cut with `truncate_with_marker`, never a bare
/// `safe_truncate`: this is the last step, so it has to say what it removed.
pub const MAX_OUTPUT_BYTES: usize = 50_000;

/// Newest entries a session transcript keeps. Its readers want the latest ones only:
/// the interrupted-session notice (last pending entry, last pipe input) and
/// `contexere session --transcript`. The whole file is rewritten on every event, so an
/// unbounded list made write volume grow with the square of session length (#1217).
pub const MAX_TRANSCRIPT_ENTRIES: usize = 100;

/// The size at which Claude Code truncates a Bash result before the hook sees it.
/// At about this size the host also keeps the raw output and discards the hook's
/// reply, so a saving booked here never reached the model (#212).
///
/// `>=` rather than `==`: `hooks::normalize` folds stderr into the content, which
/// can carry a capped payload a few bytes past the cap.
pub const HOST_OUTPUT_CAP: usize = 30_000;

/// Largest input either hook archives in the RewindStore when it drops bytes.
/// Every lossy distillation is archived (#271); the cap keeps that affordable,
/// since a few multi-MB outliers carry most of the bytes. Above it the output
/// says the content was not archived.
pub const MAX_REWIND_BYTES: usize = 64 * 1024;

/// Below this an output cannot contain a fold, so the ledger does not read it.
/// Derived: a one-line marker (64 bytes) plus `MIN_LEDGER_RUN_GAIN`.
pub const MIN_LEDGER_INPUT: usize = 264;

/// The bytes a fold has to save after paying for its marker. Chosen by replay
/// over 6,656 traces (#450): 150 gave 15.4% for 849 markers; 100 bought 0.6
/// points for 240 more markers, a trade declined because each marker interrupts
/// the output.
pub const MIN_LEDGER_RUN_GAIN: usize = 150;

/// How much more a project-scope fold must save than a session-scope one. The
/// reader never saw those lines, so needing them costs a retrieval it cannot
/// decline (#448). Kept here so `bench_replay` reports the same value (#472).
pub const PROJECT_FLOOR_MULT: usize = 3;

/// How old a line may be and still be folded from the project scope. A day-old
/// sighting folded a `grep` against a directory that no longer existed (#795).
/// Over 734 project folds the freshest line was at most 1,178 s old, so six
/// hours refuses nothing that was recorded.
pub const PROJECT_SIGHTING_MAX_AGE_SECS: i64 = 6 * 3600;

/// A fold covering the whole output leaves the agent a handle and no content,
/// so it must clear this on its own. All four such folds under 1 KB were
/// retrieved within seconds, a net loss (#543).
pub const MIN_WHOLE_OUTPUT_FOLD: usize = 1024;

/// Output must be under this percentage of the input to count as a reduction.
pub const MIN_REDUCTION_PCT: usize = 95;

/// A reply at or above this percentage of the input saved under a tenth, so the
/// hook hands back the raw output instead (#229). Not `MIN_REDUCTION_PCT`.
pub const PASSTHROUGH_BELOW_SAVING_PCT: usize = 90;

pub fn beats_guardrail(output_len: usize, input_len: usize) -> bool {
    output_len < input_len * MIN_REDUCTION_PCT / 100
}

pub enum InputCheck {
    Ok,
    Warn,
    TooLarge,
    Empty,
}

pub fn check_input(input: &str) -> InputCheck {
    let len = input.len();
    if len == 0 {
        InputCheck::Empty
    } else if len > MAX_INPUT {
        InputCheck::TooLarge
    } else if len > WARN_INPUT {
        InputCheck::Warn
    } else {
        InputCheck::Ok
    }
}

/// How long `doctor --mcp` waits on one MCP server for `initialize` plus `tools/list`
/// before killing it (#1095). Servers run in parallel, so this bounds the whole check.
pub const MCP_PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
/// How long `doctor` waits for a host's `--version` before treating it as unreadable (#1230).
pub const HOST_VERSION_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

/// The most `doctor --mcp` reads from one server's stdout, so a chatty server cannot
/// fill memory before the timeout fires (#1095).
pub const MCP_PROBE_MAX_BYTES: u64 = 1024 * 1024;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_normal_input() {
        assert!(matches!(check_input("normal text"), InputCheck::Ok));
        assert!(matches!(
            check_input(&"a".repeat(1024 * 1024)),
            InputCheck::Ok
        ));
    }

    #[test]
    fn warns_for_input_greater_than_1mb() {
        assert!(matches!(
            check_input(&"a".repeat(WARN_INPUT + 1)),
            InputCheck::Warn
        ));
        assert!(matches!(
            check_input(&"a".repeat(MAX_INPUT)),
            InputCheck::Warn
        ));
    }

    #[test]
    fn rejects_input_greater_than_16mb() {
        let big = "a".repeat(MAX_INPUT + 1);
        assert!(matches!(check_input(&big), InputCheck::TooLarge));
    }
}
