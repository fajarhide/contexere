# Keeping keys in the vault

An API key pasted into an MCP config sits there as plain text. Any agent that can read the
file can read the key. The vault keeps each key encrypted on this machine and hands it to a
program only at the moment that program starts.

Nothing in the vault ever prints a key. There is no `get` command and no flag that reveals
one.

## Add, list and remove keys

```sh
contexere vault set gh --note 'GitHub token for the MCP server'
contexere vault list
contexere vault list --json
contexere vault rm gh
```

`set` asks for the value at a hidden prompt. In a script, pipe it in on stdin. A value must
be non-empty and under 64 KiB.

A key name is 1 to 64 characters from `a-z`, `0-9`, `.`, `_` and `-`, and starts with a
letter or digit. Anything else is refused before a file is touched.

`list` shows names, notes and when each key was last used. It shows no values. On a machine
with no vault yet it prints `No keys in the vault.` and `--json` prints an empty `keys` list.

## Start a program with a key

```sh
contexere run --env GITHUB_TOKEN=vault:gh -- gh api user
```

`run` decrypts every key it is given, then starts the command with those variables set. The
key is in that program's environment and nowhere else. Everything after the first `--` goes
to the command unchanged, even a word like `--env`.

`run` fails closed. If a key is missing or the vault cannot be unlocked, it exits 1 and the
command never starts.

## Move keys out of your MCP configs

```sh
contexere vault adopt --plan    # show what would change, write nothing
contexere vault adopt
```

Quit every agent first. A host left running can write its old config back.

`adopt` looks at the MCP config of each supported host. For every stdio server whose `env`
holds a literal value under a key-like name, it:

1. stores the value in the vault,
2. reads it back to check it,
3. saves an encrypted backup of the old file,
4. rewrites the entry to start through `contexere run --env NAME=vault:<key> --`, and removes the value from `env`.

Each distinct value gets one key. The key is named after the env variable, then the server,
then the project folder if the name is taken. A value already in the vault keeps its key.
Values written as `$NAME` or `${NAME}` are left alone, as are empty ones and entries that
already start through `contexere run`.

Restart your agents afterwards so they read the new config.

### What adopt leaves for you

Some keys cannot be moved by a program without risking your config. `adopt` leaves these
files and entries as they are, and `contexere doctor` counts them as needing adoption by
hand:

- a config with comments, such as Zed or VS Code settings. Rewriting it would drop the
  comments.
- a key in the command's arguments, such as `--token VALUE`.
- a header on a remote server. Contexere cannot inject into a header yet.

A config file that does not parse is left alone too. `contexere doctor` cannot count the keys
in it, so it reports `mcp keys: unknown, a host config could not be read (<host>)`.

To handle one by hand, run `contexere vault set <name>`, then change the entry to start
through `contexere run --env NAME=vault:<name> -- <old command> <old args>` and delete the
literal from the file.

### Restore a backup

Each adopt that changes a file writes the old file to
`~/.contexere/backups/<timestamp>/<host>-<file>.age`. `<host>` is the host name in
lowercase with every character outside `a-z` and `0-9` turned into `-` (Claude Code
becomes `claude-code`), and `<file>` is the config's own file name, such as `mcp.json`. The
backup is encrypted to your vault identity, because a plain copy would be a key on disk
again.

Contexere has no restore command. To restore one, decrypt it with the
[`age`](https://github.com/FiloSottile/age) tool and the vault identity, and write the
result over the config. Run these in your own terminal. The guard refuses an agent these
reads.

With the file backend:

```bash
age -d -i ~/.contexere/vault/identity ~/.contexere/backups/<timestamp>/<host>-<file>.age > <file>
```

With the keychain backend, the identity goes straight from the keychain into `age` and never
touches the disk:

```bash
age -d -i <(security find-generic-password -s contexere-vault -a identity -w) ~/.contexere/backups/<timestamp>/<host>-<file>.age > <file>
```

## Where the keys live

| what | where |
|---|---|
| each key | `~/.contexere/vault/<name>.age`, one age-encrypted file per key |
| the list of keys | `~/.contexere/vault/index.json`, names and notes only |
| the identity that unlocks them | the OS keychain, service `contexere-vault` |
| the identity, with no keychain | `~/.contexere/vault/identity`, mode 600 |

The file identity is weaker. Anything running as you can read a mode 600 file, while the
keychain can ask before it hands the identity over. `contexere doctor` says which one you
have:

```
vault: keychain
vault: file (mode 600, weaker: an agent running as you can reach it by a route the guard does not know)
```

A keychain that is there but cannot be unlocked, as on a Linux machine you reach over ssh,
makes `vault set` and `vault adopt` fail. Set `CONTEXERE_VAULT_BACKEND=file` for the first
`vault set` or `vault adopt`. The identity then goes to the mode 600 file, and every later
process finds that file and uses it. This only works before the vault holds keys: keys
already there were sealed to the keychain identity, so they need that keychain unlocked.

It also reports the keys still in plain text:

```
mcp keys: 3 left as plain text in host configs (Claude Code: GITHUB_TOKEN), run contexere vault adopt
mcp keys: 1 needs adopting by hand (Zed Editor: github)
mcp keys: none
```

An identity that is lost cannot be recovered, and the keys encrypted to it go with it. Keep
your own copy of any key you cannot get again.

### macOS keychain prompt

After you upgrade Contexere, macOS may ask once whether `contexere` can use the keychain
item. Answer **Always Allow**.

## What an agent cannot do

The guard refuses an agent's shell command that reads the vault dir, the backups dir or the
identity, whether by `cat`, `cp`, or the keychain command. It also refuses an agent that
calls `contexere run`, from a shell or from Contexere's MCP run tool, because that would put
a key into a process the agent controls and any command could print it. An MCP entry that
`adopt` wrote is started by the host, so the value never reaches the agent. On Claude Code,
a Write or Edit into the vault dir is refused too, so an agent cannot overwrite the identity.

Other tools, such as a file read, a search or a web fetch, are not refused. Read, Grep and shell output
that the hook sees has an age identity masked before the agent sees it.

`contexere vault list` and `contexere doctor` stay allowed. They print no values.

The guard works on the commands an agent sends through its hook. A script that opens a file
from inside another program is outside it. [What it protects, and what it does not](../concepts/threat-model.md)
lists every limit, including the hosts where a refusal does not arrive.
