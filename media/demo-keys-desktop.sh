#!/usr/bin/env bash
# Screenshots the desktop app's Vault screen for the key demo (#1315).
#
#   media/demo-keys-desktop.sh        from the repo root, after `cargo build --release`
#                                     and `npm ci` in apps/desktop
#
# Same throwaway project as media/demo-keys.tape. The app's screens are fed the JSON the
# release binary prints in that home, through the browser fixture path the app already
# has (apps/desktop/src/data.js), so nothing on screen is typed by hand.
set -euo pipefail

repo=$PWD
# shellcheck source=media/demo-keys-setup.sh
source media/demo-keys-setup.sh
grep '^OPENAI_API_KEY=' .env | cut -d= -f2- | contexere vault set openai --note "OpenAI, used by app.sh" >/dev/null
grep '^STRIPE_SECRET_KEY=' .env | cut -d= -f2- | contexere vault set stripe --note "Stripe live key" >/dev/null
contexere run --env OPENAI_API_KEY=vault:openai -- ./app.sh >/dev/null

hook() { # hook <pre|post> <command> [stdout]: what Claude Code sends for one Bash call
  python3 -I -c '
import json, sys
event = "PreToolUse" if sys.argv[1] == "pre" else "PostToolUse"
p = {"session_id": "demo", "cwd": sys.argv[3], "hook_event_name": event,
     "tool_name": "Bash", "tool_input": {"command": sys.argv[2]}}
if event == "PostToolUse":
    p["tool_response"] = {"stdout": sys.argv[4], "stderr": "", "interrupted": False, "isImage": False}
print(json.dumps(p))' "$1" "$2" "$PWD" "${3:-}" | CONTEXERE_AGENT_ID=claude-code contexere "--$1-hook" >/dev/null || true
}
event() { printf '{"hook_event_name":"%s","session_id":"demo","cwd":"%s","reason":"exit"}' "$1" "$PWD" |
  CONTEXERE_AGENT_ID=claude-code contexere --hook >/dev/null || true; }
event SessionStart
hook post "cat .env" "$(cat .env)"
hook pre "cat ~/.contexere/vault/identity"
hook post "cargo test" "$(for i in $(seq 1 200); do echo "test case_$i ... ok"; done; echo "test result: ok. 200 passed; 0 failed")"
# The session ends, which is what the guard's session count reads.
event SessionEnd

app=$(mktemp -d)
cp -R "$repo/apps/desktop/src" "$repo/apps/desktop/fixtures" "$app/"
f="$app/fixtures/active"
contexere vault list --json > "$f/vault-list.json"
contexere doctor --json > "$f/doctor.json" || true
contexere stats --json > "$f/stats.json"
contexere query timeline today --json > "$f/timeline.json" || true

# From apps/desktop, so `import "playwright"` resolves to the app's own dependency.
cd "$repo/apps/desktop"
out="$repo/media" node --input-type=module -e '
import http from "node:http"; import fs from "node:fs"; import path from "node:path";
import { chromium } from "playwright";
const root = process.argv[1];
const types = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".json": "application/json", ".woff2": "font/woff2" };
const server = http.createServer((req, res) => {
  const file = path.join(root, decodeURIComponent(new URL(req.url, "http://x").pathname));
  if (!file.startsWith(root) || !fs.existsSync(file) || fs.statSync(file).isDirectory()) return res.writeHead(404).end();
  res.writeHead(200, { "content-type": types[path.extname(file)] ?? "application/octet-stream" });
  fs.createReadStream(file).pipe(res);
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const browser = await chromium.launch(process.env.CHROME ? { executablePath: process.env.CHROME } : {});
const page = await browser.newPage({ colorScheme: "dark", viewport: { width: 1280, height: 1200 }, deviceScaleFactor: 2 });
await page.goto(`http://127.0.0.1:${server.address().port}/src/index.html?fixture=active`);
await page.click(`[data-screen="vault"]`);
await page.mouse.move(1270, 1190); // off the rail, so no tooltip
await page.waitForTimeout(800);
// The Vault pane only: the sidebar and status bar read workspace and sync commands
// this binary does not have yet, so they would show the hand-written fixtures.
// Down to the end of the key table, above the help text the pane cuts mid-sentence.
const view = await page.locator("#view").boundingBox();
const table = await page.locator("#view table").boundingBox();
await page.screenshot({
  path: path.join(process.env.out, "demo-keys-vault.png"),
  clip: { x: view.x, y: view.y, width: view.width, height: table.y + table.height - view.y + 24 },
});
await browser.close(); server.close();
' "$app"
rm -rf "$app" "$demo_root"
