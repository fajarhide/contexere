# Environment variables

Every `CONTEXERE_*` variable the binary reads. Grouped by why you would reach for one.

## The one you will actually use

| variable | effect |
|---|---|
| `CONTEXERE_PASSTHROUGH=1` | Skip the pipeline entirely. Raw output, every time. |
| `CONTEXERE_SECRET_SOURCES=~/.portal-key:conf/prod.ini` | More credential sources, colon separated and matched as a path suffix. Printing one is refused like `.env`. |
| `CONTEXERE_DEV_ENV=/work/app/.env.local:/work/*/.env.development` | `.env` files you mark dev-only, colon separated (`;` on Windows); `~/` and `*` (one path segment) allowed. Printing one is allowed when it sits inside a git work tree, never directly in your home directory, and a live key inside it is still redacted. A link is judged by where it points, a file at the 30,000 byte host cap stays refused, and so does a command that changes directory or runs over `ssh` or `exec`. `doctor` lists them. |

This is the first thing to reach for when you suspect Contexere changed something it should
not have, and the thing to set when you need exact bytes from a file read through your
shell. Identical output with and without it means Contexere was not involved.

## Where things live

| variable | effect |
|---|---|
| `CONTEXERE_HOME` | Puts the whole tree, config and data, in one directory |
| `CONTEXERE_CONFIG_HOME` | Config directory, when you want it split from data |
| `CONTEXERE_DATA_HOME` | Data directory, likewise |
| `CONTEXERE_DB_PATH` | Path to the SQLite database |
| `CONTEXERE_TRANSCRIPT_DIR` | Where session transcripts are written |
| `CONTEXERE_VAULT_BACKEND=file` | Keeps the vault identity in a mode 600 file instead of the OS keychain. Use it where the keychain cannot be unlocked, for example over ssh. Set it before the vault holds keys; needed once, since a process that finds the file uses it. |

`CONTEXERE_DB_PATH` earns its own note. Point it at a scratch file whenever you are probing
Contexere's behaviour by hand:

```sh
CONTEXERE_DB_PATH=/tmp/probe.db contexere exec <command>
```

Output is not deterministic against a warm database, because session history feeds the
scorer, and a shared warm database serialises writes, which is the usual reason
`contexere exec` looks like it has hung. It is also required when running the test suite
against a live installation.

## The audit log

Every refused attempt to print a credential source, by the pre-tool hook or by
`contexere_run`, adds one line to `audit.jsonl` in the data directory (beside
`contexere.db`). Each line is JSON with `time` (UTC, RFC 3339), `agent`, `action`
(`pre_hook` or `mcp_run`), `source` (the file name, never its content), `destination` and
`result` (`refused`). The file is append-only, rotated at 10 MB, and the last three
rotated files stay as `audit.jsonl.1` to `audit.jsonl.3`. If the log cannot be written,
the refusal still happens and the hook stays silent about it.

```sh
grep -c '"result":"refused"' ~/.contexere/audit.jsonl
```

## Commands run through the MCP server

| variable | effect |
|---|---|
| `CONTEXERE_RUN_TIMEOUT_SECS` | How long `contexere_run` waits for a command. Default 60. |

The default sits below every host MCP timeout we know of, so a stalled command comes
back as a sentence naming itself rather than the host's idle-timeout error. Raise it
when a build legitimately takes longer, and remember the host has a deadline of its own:
Cursor's is 120 seconds, and nothing Contexere does can extend it.

## Retention

| variable | effect |
|---|---|
| `CONTEXERE_TRACE_RETENTION_DAYS` | Days of verbatim execution traces. Default 7. |
| `CONTEXERE_SESSION_TTL` | Session time to live, in minutes |

Hold the trace window open while a measurement is in flight:

```sh
CONTEXERE_TRACE_RETENTION_DAYS=90 ...
```

Seven days is why no published benchmark figure can be re-derived a week after it was
measured, including by the people who published it. Raise it before you start, not
after.

## Context pressure

| variable | effect |
|---|---|
| `CONTEXERE_CONTEXT_WINDOW` | Context window size hint, in tokens |
| `CONTEXERE_PRESSURE_WARN` | Warning threshold, as a share of the window |
| `CONTEXERE_PRESSURE_CRITICAL` | Critical threshold |

Contexere estimates how full the session's context is and injects a warning past these
thresholds. Set the window to match the model you are actually running.

## Session behaviour

| variable | effect |
|---|---|
| `CONTEXERE_FRESH` | Force a fresh session rather than continuing one |
| `CONTEXERE_CONTINUE` | Set internally by the dispatcher to mark a continued session |
| `CONTEXERE_SUBAGENT=1` | Sub-agent mode |
| `CONTEXERE_AGENT_ID` | Agent identity, recorded on every row |

`CONTEXERE_AGENT_ID` is the one to understand before quoting any number. Every distillation
row carries it, and rows recorded under `terminal` are TTY bytes no model ever read.
Blending those with hook rows once made 73% of a published saving fictional. When
several agents run side by side, give each its own id.

## Loops

| variable | effect |
|---|---|
| `CONTEXERE_LOOP_ID` | Loop identifier. Alphanumeric and dash, 64 characters. |
| `CONTEXERE_LOOP_GOAL` | Goal string, 500 characters, no shell metacharacters |
| `CONTEXERE_LOOP_BUDGET` | Token budget per iteration, up to 10M |
| `CONTEXERE_LOOP_ITERATION` | Current iteration number. Default 0. |

See [Loop engineering](../integrations/loops.md).

## Output

| variable | effect |
|---|---|
| `CONTEXERE_QUIET=1` | Suppress the stderr stats line in pipe mode |
| `CONTEXERE_OUTPUT_JSON` | JSON output from the pipe path |
| `CONTEXERE_EXPORT_CSV` | Export session data as CSV at session end |

## Build and internal

Not for setting by hand. Listed so that seeing one in a stack trace or a generated
config is not a mystery.

| variable | set by |
|---|---|
| `CONTEXERE_BIN` | Written into the generated Hermes plugin, naming the binary path |
| `CONTEXERE_CMD` | The command being processed, falling back to `CMD` |
| `CONTEXERE_GIT_HASH`, `CONTEXERE_BUILD_DATE` | Stamped at build time, reported by `contexere version` |
| `CONTEXERE_UNRELEASED_ENTRIES` | Computed by `build.rs` from `CHANGELOG.md`, so a binary built from an untagged tree says so in `contexere doctor` |
| `CONTEXERE_PI_PACKAGE_SOURCE` | Package source for the Pi agent integration |

## Benchmarking

| variable | effect |
|---|---|
| `CONTEXERE_BENCH_DB` | Database to replay from |
| `CONTEXERE_BENCH_ALL=1` | Replay the wider population including terminal output |
| `CONTEXERE_BENCH_RTK` | Path to an `rtk` binary, adding the head-to-head arm |

`CONTEXERE_BENCH_ALL` exists so the harness can say which population it measured rather than
leaving it to be inferred. Including terminal output printed 79.1% where the
model-facing population printed 43.3%, on the same data.
