#!/usr/bin/env bash
# The throwaway project media/demo-keys.tape records in (#1315). Sourced from the repo
# root, after `cargo build --release`. Every key is random and made fresh on each run,
# the home directory is empty, and nothing outside one mktemp dir is written.

export PATH="$PWD/target/release:$PATH"
# Private to this user (mktemp -d is mode 700), so nobody else can swap app.sh in.
demo_root="$(mktemp -d "${TMPDIR:-/tmp}/contexere-demo.XXXXXX")"
mkdir -p "$demo_root/home" "$demo_root/myapp"
# Every directory override goes, or the demo's `vault set` would write into a real vault.
unset CONTEXERE_HOME CONTEXERE_CONFIG_HOME CONTEXERE_DATA_HOME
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
