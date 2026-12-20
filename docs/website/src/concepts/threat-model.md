# What it protects, and what it does not

Contexere sits between your agent and three things it should not see: the keys in the
vault, the credential files on your disk, and secrets printed in command output. This page
says what it guarantees about each, what it has to trust to keep those guarantees, and the
holes we know about. Read the holes before you rely on it.

Contexere is not a sandbox. It reads what an agent asks its host to run and what comes
back, and it can refuse or rewrite those. A program the agent starts can still open any file
your user account can open.

## What it guarantees

These hold on a host whose pre-hook refusal is honoured (see [Known holes](#known-holes)
for the hosts where it is not), with `CONTEXERE_PASSTHROUGH` unset.

- **A shell command that would print a credential source is refused before it runs.**
  Sources are the vault dir, the backups of adopted configs, `.env` and `.envrc` files,
  `~/.aws/credentials`, `gh/hosts.yml`, `~/.docker/config.json`, `~/.kube/config`,
  `.netrc`, `.pgpass`, `.npmrc`, `.pypirc`, `.git-credentials`, `.htpasswd`, ssh private
  keys, `*.tfvars`, `*.p12`, `*.pfx`, private `*.key` and `*.pem` files, and files named
  like `secret`, `credential` or `creds`. Commands whose whole output can hold
  credentials count too: `crontab -l`, `systemctl cat`, `docker inspect` without a
  format, and the keychain lookup of the vault identity. Wrappers (`sudo`, `env`,
  `eval`, `sh -c`, `xargs` and the rest) do not hide the reader. Add your own sources
  with `CONTEXERE_SECRET_SOURCES`.
- **An agent cannot call `contexere run`**, from a shell or from the `contexere_run` MCP
  tool. That command puts vault keys into a process the agent controls. A key reaches a
  program only through an MCP entry that `contexere vault adopt` wrote, which the host
  starts, so the value never enters the agent's context.
- **On Claude Code, Write, Edit and MultiEdit into the vault dir are refused**, by the
  path the agent names and by the real path behind a link. On Hermes the same holds for
  `write_file` and `patch`.
- **The `contexere_run` MCP tool applies the same refusals on every host**, and its
  output goes through the redactor.
- **Keys rest encrypted.** One [age](https://age-encryption.org) file per key. The
  identity that opens them lives in the OS keychain, or in a mode 600 file when you
  choose `CONTEXERE_VAULT_BACKEND=file`.
- **Secrets in output Contexere rewrites are masked.** A value assigned to a name such as
  `PASSWORD`, `TOKEN` or `API_KEY`, and a token with a known issuer prefix (`sk-ant-`,
  `ghp_`, `github_pat_`, `AKIA`, `xoxb-`), becomes `[REDACTED]`. An age identity is masked
  on every tool the post-hook sees. [Reading the markers](../use/markers.md) has the full
  rules.
- **Every refusal is logged**, by name and never by value, in `audit.jsonl` in the data
  home. The file rotates at 10 MB and keeps three old copies.
- **Nothing in a repository configures Contexere.** Settings come only from its own
  config file and environment, so cloning a repository cannot change what it refuses or
  hides.

## What it trusts

- **The host.** It has to call the hooks it was configured with and honour a refusal.
  Contexere cannot check this from inside the hook.
- **Whoever sets the host's environment.** `CONTEXERE_PASSTHROUGH=1` turns off the
  pipeline and every refusal with it. That is on purpose: it is the control for
  before/after measurements. `CONTEXERE_DEV_ENV` exempts the `.env` files you list.
- **Your user account.** A mode 600 identity file is readable by anything running as you,
  by a route the guard never sees. The keychain can ask before it hands the identity
  over; the file cannot. `contexere doctor` prints which backend you have.
- **The OS keychain and the `age` library.**
- **The binary you installed.** Releases from 0.7.7 on carry signed provenance; check it
  with `gh attestation verify` as [SECURITY.md](https://github.com/fajarhide/contexere/blob/main/SECURITY.md)
  shows.

## Known holes

Each of these is real today. Where an issue tracks it, the number is given.

- **A program the agent starts is outside the guard.** `python3 -c 'print(open(...).read())'`
  in a script file, a test that reads `.env`, or a build step that prints its config: the
  guard judges the command line it is shown, so a reader one level down passes. Redaction
  of the output is then the only layer left.
- **Some hosts get no refusal.** Hosts that only use the MCP server (Cline, Roo,
  OpenCode, VS Code, Zed, Copilot, Antigravity) have no pre-hook at all, so their own shell
  tool is unguarded and only `contexere_run` refuses. Cursor's shell hook gets a refusal in
  the shape Cursor documents, but its file tools are not hooked.
- **Write and edit tools outside Claude Code and Hermes are not refused.** Codex `apply_patch` and
  Gemini `write_file` can write into the vault dir.
- **Read, Grep and WebFetch are not refused.** On Claude Code their output skips the
  shape-based redactor, so a credential file read with the Read tool reaches the agent as
  written. Only an age identity is masked there.
- **Redaction works by name and shape.** A secret under a name it does not know, or a
  token with no issuer prefix, passes. It also hides some values that are not secrets
  (#1307).
- **Some output is delivered as printed.** A command the host reports as failed, and
  Claude Code output of 30,000 bytes or more, come back untouched: the host does not let
  the hook replace them.
- **Your disk keeps what the redactor missed.** The local trace store holds full command
  output for seven days (`CONTEXERE_TRACE_RETENTION_DAYS`). It goes through the same
  redactor before it is saved, so a secret the redactor does not recognise is kept there
  as printed.
- **Key use is not logged yet.** The audit log records refusals; it does not record each
  time an adopted MCP server starts with a key (#1098).
- **Our own leak test has limits.** The end-to-end canary run ([Testing](../develop/testing.md))
  plants a key behind a real host and searches its transcripts, logs and config for it,
  raw, JSON-escaped, percent-encoded and base64-encoded. A leak as base64 inside base64,
  in a compressed file, split across lines or in a UTF-16 file would not be found.
- **A lost identity loses its keys.** There is no recovery. Keep your own copy of any key
  you cannot get again.

## Reporting a hole

If you find a way past any guarantee above, report it privately through
[a security advisory](https://github.com/fajarhide/contexere/security/advisories/new)
rather than a public issue. A hole already listed here can go in a normal issue.
