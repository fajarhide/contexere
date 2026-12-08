# Contexere desktop

A small window over what the `contexere` command already knows (#1176), laid out like
Obsidian's desktop app:

- **Agents**: which agents on this computer run Contexere, and what to do about the ones that do not.
- **Savings**: what it kept out of your agents' context, by period, command and agent.
- **Activity**: today's commands, how much of each reached the agent, and the original output behind each handle.
- **Workspace**: the instructions, skills, memory and MCP notes every agent gets, as a file
  tree and a reading view, with what each agent receives, what links where, and which
  agents read a note.
- **Vault**: the keys agents use, by name only, with where each is used and whether this
  machine can unlock it. There is no reveal or copy.

The app runs the installed `contexere` binary and reads its JSON (`doctor --json`,
`stats --json`, `query timeline today --json`, `retrieve <handle>`, `workspace list --json`,
`workspace show <name> --json`, `sync status --json`, `vault list --json`). It keeps no
data of its own, and `src-tauri/src/main.rs` lists the only calls it may make. It writes
nothing: "Open in editor" hands a note's file to the OS, after checking it sits inside the
Workspace.

It needs Contexere 0.9.0 or newer; with an older one it says so. Workspace and Vault need
the release that adds their commands, and say so until then.

Design direction: [DESIGN.md](DESIGN.md).

## Work on it

```sh
cd apps/desktop
npm ci
npx playwright install chromium
npm run typecheck
npm run unit           # the note Markdown parser
npm run check          # every state, both themes, desktop and phone width
```

The screens also open in a plain browser against the fixtures: serve this folder and
open `src/index.html?fixture=active` (or `empty`, `missing`, `outdated`, `old`,
`unsynced`, `slow`). `old` is a Contexere without the Workspace and Vault commands.

`fixtures/make-fixtures.sh <contexere binary>` regenerates the Agents, Savings and
Activity fixtures from a real binary in a throwaway home. The Workspace, sync and vault
fixtures are written by hand to the JSON the typedefs in `src/data.js` describe, until the
CLI ships those commands.

## Build the app

Needs Rust and, on Linux, the webview libraries the
[Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) list.

```sh
npm run icons          # from the site favicon
npm run build
```

CI builds it on Linux and macOS (`.github/workflows/desktop.yml`).
