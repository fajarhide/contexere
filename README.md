<div align="center">
  <img src="media/logo.png" alt="Contexere Logo" width="160" />

<h1>Contexere</h1>
<p align="center">
    <em><b>Your AI agent, the same in every environment: its workflow, tools and access come with it, and its keys never reach it.</b> That is where it is going. Today it shrinks noisy tool output, folds what an agent already read, and redacts credentials in the output it rewrites. Nothing is lost.</em>
</p>

[🇺🇸 English](README.md) | [🇯🇵 日本語](i18n/README-ja.md) | [🇨🇳 简体中文](i18n/README-zh.md) | [🇸🇦 العربية](i18n/README-ar.md) | [🇮🇩 Bahasa Indonesia](i18n/README-id.md) | [🇻🇳 Tiếng Việt](i18n/README-vi.md) | [🇰🇷 한국어](i18n/README-ko.md)

[![CI](https://github.com/fajarhide/contexere/actions/workflows/ci.yml/badge.svg)](https://github.com/fajarhide/contexere/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/fajarhide/contexere)](https://github.com/fajarhide/contexere/releases)
[![License: Apache 2.0](https://img.shields.io/github/license/fajarhide/contexere)](https://github.com/fajarhide/contexere/blob/main/LICENSE)
</br></br>

```bash
brew install fajarhide/tap/contexere && contexere init
```

</br>
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="media/contexere-poster-dark.png" />
  <img src="media/contexere-poster-light.png" alt="Contexere as one layer woven between Claude Code, Codex, Cursor, Gemini CLI, OpenClaw, Hermes, Pi and VS Code. Reduce ships today; skills, keys and memory are on the way." width="820" />
</picture>
<br/><br/>
<img src="media/demo-keys.gif" alt="A .env read raw, then through Contexere with each key replaced by [REDACTED]; a key moved into the vault and handed to a program without being shown; contexere scan finding a key an earlier session sent" width="820" />
<p><sub>Real output, fake keys: <a href="media/demo-keys.tape">media/demo-keys.tape</a>. Contexere hides what the model reads; it does not stop a key sent over the network. The vault commands ship in 0.10.0.</sub></p>
</div>

---

> OMNI is now **Contexere**, Latin for "to weave together" and the root of "context". 0.9.0 removed the `omni` command and the other old names; if an agent still calls `omni`, run `contexere init --<host>` for it. Your data moves to `~/.contexere` on its own.

## Where it is going

The goal: take Contexere to a new VPS or laptop, and your agent arrives knowing its workflow, with its access to MCP servers and APIs working. The keys behind that access are never shown to the agent, so they never leak. Around that sit skills you set up once for every agent, and memory that carries across agents and machines. That part is on the way. What ships today is the first piece, the context and token layer described below.

## Why

A coding agent reads everything a command prints: progress bars, layer hashes, a file it already read ten minutes ago. Every byte is billed and takes room the agent needs for the actual work.

Contexere takes out what the model does not need, before the model reads it. Nothing is deleted: whatever it removes stays on your machine, and one command brings it back.

## Features

- Reads a file the agent already read: sends one line with a handle instead of the file again.
- Runs a noisy build or test: keeps the result and the failures, drops the progress noise.
- Prints a token or password in output it rewrites: replaces it with `[REDACTED]` before the model sees it.
- Fails a command: passes it through as printed, so the real error reaches the agent. Most paths redact a failing command's output like any other (`contexere exec`, MCP `contexere_run`, the post-tool hook). The gap is Claude Code: a nonzero exit fires `PostToolUseFailure`, whose handler cannot rewrite the host's output, and Claude Code gets no pre-hook rewrite, so a credential printed by a failing command there reaches the agent.
- Reads JSON, YAML or CSV: leaves it byte for byte.
- `contexere doctor` checks that each agent's hooks fire and redact. `--mcp` starts each stdio MCP server and checks it answers, and it reads whether Claude Code and Codex have their own key masking turned on (a setting, not proof the keys stay hidden).
- `contexere scan` lists the keys your agents already sent to the AI, by fingerprint, never the key itself.

It costs about 21 ms per command. Savings depend on what your agent does; run `contexere stats` for your own figure. Method and full numbers are on the [benchmarks page](https://omni.weekndlabs.com/docs/develop/benchmarks).

## Install

```bash
brew install fajarhide/tap/contexere
```

On an Apple silicon Mac this also installs the desktop app, and `brew upgrade fajarhide/tap/contexere` keeps both on the same version. Open it with `contexere app`.

<img src="media/demo-keys-vault.png" alt="The desktop app's Vault screen: two keys listed by name only, when each was last used, and the one read the guard held back" width="720" />

| Where | Command |
|---|---|
| macOS, Linux, WSL | `curl -fsSL omni.weekndlabs.com/install \| bash` |
| Windows (PowerShell) | `irm omni.weekndlabs.com/install.ps1 \| iex` |

0.9.0 installs no `omni` command. An agent whose hooks still call it needs `contexere init --<host>` ([what changed](https://omni.weekndlabs.com/docs/use/install.html#moving-off-the-omni-name)).

Inside Claude Code, `/plugin marketplace add fajarhide/contexere` then `/plugin install contexere@omni` adds a skill that installs and checks it for you.

## Usage

```bash
contexere init      # pick your agents: Claude Code, Codex, Cursor, VS Code and more (`--plan` to preview)
contexere doctor    # check it is wired, or `contexere doctor --fix`
contexere stats     # what Contexere saved on your own history
contexere scan      # keys your agents already sent to the AI, and what to rotate
```

<img src="media/doctor.svg" alt="contexere doctor: each agent's hooks are run with a canary credential to prove they fire and redact" width="720" />

After `init`, the hooks run on their own. There is nothing to prefix.

## Supported agents

| Tier | Agents |
|---|---|
| **Full** (rewrites tool output before the model reads it) | Claude Code, Codex CLI, Gemini CLI, OpenClaw, Hermes, Pi, Aider (via `cmd \| contexere`) |
| **Handoff-first** (shortens what the agent runs through `contexere_run`) | Cursor, Windsurf |
| **MCP-only** (memory and recall, plus `contexere_run`) | Cline, Roo, OpenCode, VS Code, Zed, Copilot, Antigravity |

Codex runs only hooks it trusts: after `contexere init --codex`, start `codex` once and approve them ([#359](https://github.com/fajarhide/contexere/issues/359)).

## Documentation

- [Manual](https://omni.weekndlabs.com/docs)
- [CHANGELOG.md](CHANGELOG.md)

## Contributing

Issues and pull requests are welcome. Start with [CONTRIBUTING.md](CONTRIBUTING.md).

## Security

Do not open a public issue. [Report privately](https://github.com/fajarhide/contexere/security/advisories/new); details in [SECURITY.md](SECURITY.md).

## License

[Apache License 2.0](LICENSE).
