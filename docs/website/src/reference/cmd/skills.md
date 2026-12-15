# `contexere skills`

Shows when an agent's copy of a skill no longer matches your source folder.

```sh
contexere skills status
contexere skills status --json
```

Your skills live in one folder, `<config_home>/skills/`, one directory per skill with a
`SKILL.md` and any other files. `contexere skills status` compares that folder with the
copies in Claude Code (`~/.claude/skills/`, or `CLAUDE_CONFIG_DIR`) and Codex
(`~/.codex/skills/`, or `CODEX_HOME`). It prints one row per skill per agent. It only
reads. Installing a skill into an agent is not part of this command yet.

## States

| state | meaning |
|---|---|
| `in sync` | The agent's copy is what was installed, and the source has not changed since |
| `edited in the host` | The agent's copy differs from what was installed |
| `missing in the host` | It was installed, and the agent's copy is gone |
| `newer in the source` | The source changed since it was installed |
| `not installed` | No install is recorded for this agent |

An edited copy wins over a newer source, because installing over it would lose the edit.

## The lock file

`<config_home>/skills.lock.json` records the digest each agent got:

```json
{ "version": 1, "agents": { "claude": { "my-skill": "<sha256 hex>" } } }
```

The digest is a SHA-256 over every file in the skill directory, its relative path and its
content, so file order does not matter. Status never writes the lock.

## Flags

| flag | effect |
|---|---|
| `--json` | Machine readable: `{"rows": [{"skill", "agent", "state"}]}` |
| `--help`, `-h` | Help |
