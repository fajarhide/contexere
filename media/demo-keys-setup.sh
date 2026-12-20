#!/usr/bin/env bash
# The throwaway project media/demo-keys.tape records in (#1315). Sourced from the repo
# root, after `cargo build --release`. Every key is random and made fresh on each run,
# the home directory is empty, and nothing outside $TMPDIR/contexere-demo is written.

export PATH="$PWD/target/release:$PATH"
# A fixed name so the paths `scan` prints read well. mkdir without -p fails if anyone
# re-created it after the rm, and mode 700 keeps others from swapping app.sh in.
demo_root="${TMPDIR:-/tmp}/contexere-demo"
rm -rf "$demo_root"
mkdir -m 700 "$demo_root" || return
mkdir "$demo_root/home" "$demo_root/myapp"
# Every directory override goes, or the demo's `vault set` would write into a real vault.
# XDG_* too: with no ~/.contexere in the fresh HOME, paths.rs falls back to them.
unset CONTEXERE_HOME CONTEXERE_CONFIG_HOME CONTEXERE_DATA_HOME XDG_CONFIG_HOME XDG_DATA_HOME
export HOME="$demo_root/home" CONTEXERE_DB_PATH="$demo_root/home/contexere.db"
# The recorder has no unlocked keychain; the file backend keeps the identity mode 600.
export CONTEXERE_VAULT_BACKEND=file
unset CONTEXERE_PASSTHROUGH
cd "$demo_root/myapp" || return

rnd() { head -c 96 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | head -c "$1"; }
openai_key="sk-proj-$(rnd 48)"
cat > .env <<ENV
APP_ENV=production
DATABASE_URL=postgres://app:$(rnd 20)@db.example.com:5432/app
OPENAI_API_KEY=$openai_key
STRIPE_SECRET_KEY=sk_live_$(rnd 32)
ENV

cat > app.sh <<'APP'
#!/bin/sh
echo "app: OpenAI client ready, key loaded (${#OPENAI_API_KEY} chars)"
APP
chmod +x app.sh

# An earlier Claude Code session that read the .env without Contexere, for `scan`.
mkdir -p "$HOME/.claude/projects/-myapp"
printf '{"type":"user","sessionId":"a1","timestamp":"2026-12-12T09:14:00Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"OPENAI_API_KEY=%s"}]}}\n' \
  "$openai_key" > "$HOME/.claude/projects/-myapp/a1.jsonl"
unset openai_key

export PS1='\[\e[1;36m\]~/myapp\[\e[0m\] $ '

# The tape types into fish, because bash cannot colour a typed `# comment`. Everything
# else keeps the terminal's plain colour so only the comments stand out.
mkdir -p "$HOME/.config/fish"
cat > "$HOME/.config/fish/config.fish" <<'FISH'
set -g fish_greeting
set -g fish_autosuggestion_enabled 0
for c in normal command keyword param option operator redirection end quote escape valid_path error autosuggestion
    set -g fish_color_$c normal
end
set -g fish_color_comment 6272a4 --italics
function fish_prompt
    set_color -o cyan; printf '~/myapp'; set_color normal; printf ' $ '
end
FISH
