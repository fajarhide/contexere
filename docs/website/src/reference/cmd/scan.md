# `contexere scan`

Finds the keys your agents already sent to the model provider.

```sh
contexere scan
contexere scan --agent claude --since 2026-11-01
```

An agent that reads a `.env` file, or a command that prints a token, puts that value
in the transcript, and the transcript is what the provider received. `scan` reads
those transcripts and reports which secrets are in them. It never prints a value. A
finding is a kind (`aws`, `github`, `private key`) and a fingerprint, plus where in
the session it appeared and the date range.

It only reads. It does not delete, redact or rotate anything.

## Flags

| flag | effect |
|---|---|
| `--agent <name>` | `claude`, `codex`, `gemini` or `all` (default `all`) |
| `--since <date>` | Only sessions on or after `YYYY-MM-DD` |
| `--session <file>` | Scan one transcript file |
| `--report <file>` | Where to write the report (default `~/.contexere/scan/<date>.md`) |
| `--json` | Machine readable; `report` holds the report path, or `null` when it could not be written |
| `--help`, `-h` | Help |

## What it reads

Claude Code sessions under `~/.claude/projects` (and `CLAUDE_CONFIG_DIR` when set),
Codex sessions under `~/.codex/sessions`, and Gemini sessions under `~/.gemini/tmp`.
Claude Code is the format it is built for. Codex and Gemini are best effort: the walk
is generic, so a format change on their side can hide findings rather than raise an
error. The first line of the output says how many sessions were scanned per agent, and
which agents were not found or could not be read.

## Reading the output

**Findings.** Each secret that reached the provider is one row: kind, fingerprint,
the routes it travelled (a tool result, a pasted prompt), the number of sessions and
the dates, then what to do about that kind of key. Rotate it where it was issued.
When the value matches one stored in a `.env` or home credential file, the row says
which file.

**Public keys.** Keys that are meant to be shared, such as publishable keys, are
listed apart under their own heading and need no action.

**Blocked before sending.** A value that only appears in a prompt your own hook refused
stayed on this machine. It is listed apart, does not fail the scan, and still counts as
a finding if the same value also appears anywhere else.

**Already ignored.** Fingerprints you accepted are counted and named at the end, and
do not fail the scan.

The fingerprint is a short hash, so you can tell two keys apart and ignore one without
the report ever holding the key.

## Exit codes

| code | meaning |
|---|---|
| `0` | Nothing to act on: no findings, or only public keys, blocked-only values and ignored ones. If an agent's transcripts could not be read, the last line names it as not checked |
| `1` | At least one secret to act on |
| `2` | Bad flag or value, a `--session` file that cannot be read, an invalid `[scan]` section, or a `config.toml` that is not valid TOML (the scan stops rather than drop your ignores) |

## Ignoring a fingerprint

Add it to `~/.contexere/config.toml` once you have rotated the key or decided it is
safe. `date` and `note` are optional.

```toml
[scan]
known_sources = ["~/project"]

[[scan.ignore]]
fp = "3fa9c2d1"
date = "2026-12-04"
note = "rotated"
```

`known_sources` lists the folders searched for `.env` files, to tell you when a leaked
value is one you still use. Without it, the current directory and `~/project`,
`~/code` and `~/src` are searched. Fingerprints listed under `ignore` in
`~/.config/no-leaky/config.json` are honoured too, so one list serves both tools.
