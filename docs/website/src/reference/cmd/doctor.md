# `contexere doctor`

Checks that the installation is healthy, and repairs what it can.

```sh
contexere doctor
contexere doctor --fix
contexere doctor --mcp
```

It covers the binary's version and accessibility, the configuration directory and
database, hook installation per host, MCP server registration, and signal loading.

## Flags

| flag | effect |
|---|---|
| `--fix` | Repair configuration and integration issues automatically |
| `--mcp` | Start each stdio MCP server your hosts have configured, send `initialize` and `tools/list`, and report one line each: reachable with N tools, failed, or skipped (a required env var is not set). 5 second limit per server, HTTP servers are not checked. Prints names and status only |
| `--detail` | Print every integration row, not only the ones needing attention |
| `--json` | Machine readable |
| `--help`, `-h` | Help |

## Reading the output

**Host tiers.** `doctor` prints the tier for every installed host, and the tier is
the honest ceiling on what Contexere can do there. A Handoff-first or MCP-only host cannot
rewrite its built-in shell tool's output, so no amount of pipeline work will move its
distillation numbers. See [Supported agents](../agents.md).

**`[N UNRELEASED]`.** A build compiled from a tree whose `CHANGELOG.md` has entries
under `## [Unreleased]` says so, and tells you to cut a tag. On a release build there
is no such line. This exists so a binary that was tagged without moving the changelog
entries accuses itself rather than shipping quietly.

**Credential masking.** One line per installed host that has its own masking
setting (Claude Code, Codex): `on`, `configured but inactive` (with what is missing),
`off`, or `unknown` when the config does not parse. `doctor` only reports it and reads
user config only. Claude Code needs a `mode: "mask"` entry under `sandbox.credentials`,
`sandbox.enabled` and `sandbox.network.tlsTerminate` (or
`sandbox.credentials.allowPlaintextInject` for plain HTTP); mask entries in a project's
`.claude/settings.json` are ignored by the host and flagged. Codex needs
`[features] credential_masking = true` and `features.network_proxy` enabled. For Codex,
proxy secret actions and the sandbox are not checked.

**Live retention counts.** How much is in each memory tier right now.

## What it does not check

That the host is actually applying the rewrite. `doctor` verifies the configuration is
where the host reads it, which is not the same as the host honouring it. The proof for
that is a distillation row in the database under your host's `agent_id`, or the host's
own session transcript.

On Claude Code, a hook payload the host rejected is recorded as an attachment that
never reaches the model, so the agent can believe everything is fine while your
terminal fills with warnings:

```sh
grep -c hook_error_during_execution ~/.claude/projects/<project>/<session>.jsonl
```
