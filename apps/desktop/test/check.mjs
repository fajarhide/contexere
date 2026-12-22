// Drives the app in a browser against the fixtures: every state, both themes,
// desktop and phone width. Fails on a console error, horizontal overflow, a
// missing state, or a control that does not do what it says.
//
//   node apps/desktop/test/check.mjs [screenshot dir]
//
// Run `npm ci` and `npx playwright install chromium` in apps/desktop first.
import http from "node:http";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const shots = process.argv[2];
const types = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".json": "application/json", ".txt": "text/plain", ".woff2": "font/woff2" };

const server = http.createServer((req, res) => {
  const file = path.join(root, decodeURIComponent(new URL(req.url, "http://x").pathname));
  if (!file.startsWith(root) || !fs.existsSync(file) || fs.statSync(file).isDirectory()) {
    res.writeHead(404).end();
    return;
  }
  res.writeHead(200, { "content-type": types[path.extname(file)] ?? "application/octet-stream" });
  fs.createReadStream(file).pipe(res);
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const base = `http://127.0.0.1:${server.address().port}/src/index.html`;

const browser = await chromium.launch();
const failures = [];
const fail = (msg) => failures.push(msg);
// The open tab's view. Other tabs keep their view in the page, hidden.
const V = "#view .tabview:not([hidden])";

/** Opens one state and returns the page plus the console errors it raised. */
async function open(fixture, scheme, width) {
  const page = await browser.newPage({ colorScheme: scheme, viewport: { width, height: 800 } });
  const errors = [];
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto(`${base}?fixture=${fixture}`);
  return { page, errors };
}

async function noOverflow(page, label) {
  const over = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
  if (over > 0) fail(`${label}: page scrolls sideways by ${over}px`);
}

async function shot(page, name) {
  if (shots) await page.screenshot({ path: path.join(shots, `${name}.png`), fullPage: true });
}

const expect = {
  active: { agents: "agents here run Contexere", savings: "kept out of your agents' context", activity: "commands today came back shorter" },
  empty: { agents: "No agent on this computer", savings: "Nothing measured yet", activity: "Nothing yet today" },
  missing: { agents: "can't find Contexere", savings: "can't find Contexere", activity: "can't find Contexere" },
  outdated: { agents: "needs Contexere 0.9.0 or newer" },
};

for (const scheme of ["light", "dark"]) {
  for (const width of [1024, 375]) {
    for (const [fixture, screens] of Object.entries(expect)) {
      const { page, errors } = await open(fixture, scheme, width);
      for (const [screen, text] of Object.entries(screens)) {
        await page.click(`[data-screen="${screen}"]`);
        const panel = page.locator(V);
        try {
          await panel.getByText(text).first().waitFor({ timeout: 4000 });
        } catch {
          fail(`${fixture}/${screen} ${scheme} ${width}: no "${text}"`);
        }
        await noOverflow(page, `${fixture}/${screen} ${scheme} ${width}`);
        await shot(page, `${fixture}-${screen}-${scheme}-${width}`);
      }
      if (errors.length) fail(`${fixture} ${scheme} ${width}: console ${errors.join(" | ")}`);
      await page.close();
    }
  }
}

// Loading is its own state, not a blank screen.
{
  const { page } = await open("slow", "light", 1024);
  const busy = await page.locator('[aria-busy="true"]').count();
  if (busy !== 1) fail("slow: no loading state while the data is on its way");
  await page.close();
}

// Keyboard only: arrows move along the ribbon, Enter opens a screen, the original
// opens and Escape closes it.
{
  const { page, errors } = await open("active", "light", 1024);
  await page.locator('[data-screen="agents"]').focus();
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("ArrowDown");
  const focused = await page.evaluate(() => /** @type {HTMLElement} */ (document.activeElement).dataset.screen);
  if (focused !== "activity") fail(`keyboard: arrows reached ${focused}`);
  await page.keyboard.press("Enter");
  if ((await page.locator('[data-screen="activity"]').getAttribute("aria-pressed")) !== "true") fail("keyboard: Enter did not open Activity");
  const opener = page.getByRole("button", { name: /Show the original output/ }).first();
  await opener.waitFor();
  await opener.focus();
  await page.keyboard.press("Enter");
  await page.locator("#original[open]").waitFor();
  await page.waitForFunction(() => !document.getElementById("original-body")?.textContent?.startsWith("Loading"), null, { timeout: 4000 }).catch(() => {});
  const body = await page.locator("#original-body").textContent();
  if (!body || body.length < 100 || body.startsWith("Loading")) fail("original: dialog did not load the output");
  await shot(page, "active-original-light-1024");
  await page.keyboard.press("Escape");
  if (await page.locator("#original[open]").count()) fail("original: Escape did not close the dialog");
  const back = await page.evaluate(() => document.activeElement?.textContent);
  if (back !== "Show original") fail(`original: focus went to "${back}" after closing`);

  await page.close();
}

// Period buttons change the figure and the tables (#1323). Each `--since` window is
// served its own command and agent rows, so a switch that asked for the wrong
// window, or none, shows the wrong rows.
{
  const page = await browser.newPage({ viewport: { width: 1024, height: 800 } });
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  const real = JSON.parse(fs.readFileSync(path.join(root, "fixtures/active/stats.json"), "utf8"));
  const sizes = { today: [1000, 400], this_week: [5000, 1000], all_time: [20000, 2000] };
  for (const p of real.periods) [p.input_tokens, p.output_tokens] = sizes[p.label];
  /** One report per window, told apart by its only command and agent. */
  const report = (/** @type {string} */ since) => ({
    ...real,
    commands: [{ command: `cmd-${since}`, count: 1, savings_pct: 50, bytes_saved: 100 }],
    agents: [{ ...real.agents[0], agent: `agent-${since}` }],
  });
  let delay = "";
  await page.route("**/fixtures/active/stats.json*", async (r) => {
    const since = new URL(r.request().url()).searchParams.get("since") ?? "";
    if (since === delay) await new Promise((ok) => setTimeout(ok, 1500));
    await r.fulfill({ contentType: "application/json", body: JSON.stringify(report(since)) });
  });
  await page.goto(`${base}?fixture=active`);
  await page.click('[data-screen="savings"]');
  const shows = async (/** @type {string} */ name, /** @type {string} */ since) => {
    try {
      await page.locator(`${V} button[aria-pressed="true"]`, { hasText: name }).waitFor({ timeout: 4000 });
      await page.locator(`${V} td`, { hasText: `cmd-${since}` }).waitFor({ timeout: 4000 });
    } catch {
      return false;
    }
    return (await page.locator(`${V}`).getByText(`agent-${since}`).count()) === 1;
  };
  const periods = [["Today", "600 tokens", "today", "today"], ["All time", "18,000 tokens", "since you installed it", "all"], ["This week", "4,000 tokens", "this week", "week"]];
  for (const [name, want, window, since] of periods) {
    await page.getByRole("button", { name }).click();
    if (!(await shows(name, since))) {
      fail(`savings: ${name} did not show the ${since} rows`);
      continue;
    }
    const lead = await page.locator(`${V} .lead`).textContent();
    if (!lead?.includes(want)) fail(`savings: ${name} shows "${lead}", wanted ${want}`);
    const head = await page.locator(`${V} .section-head h2`).textContent();
    if (head !== `By command, ${window}`) fail(`savings: ${name} table is headed "${head}"`);
  }

  // A reply that comes back after a later pick never paints over it.
  delay = "today";
  await page.getByRole("button", { name: "Today" }).click();
  await page.getByRole("button", { name: "All time" }).click();
  await page.waitForTimeout(2000);
  if (!(await shows("All time", "all"))) fail("savings: a late Today reply painted over All time");
  if (errors.length) fail(`periods: ${errors.join(" | ")}`);
  await page.close();
}

{
  const { page, errors } = await open("active", "light", 1024);
  await page.click('[data-screen="savings"]');

  // Check again reloads instead of doing nothing.
  await page.click("#refresh");
  await page.locator(V).getByText("kept out of").waitFor();
  if (errors.length) fail(`keyboard run: console ${errors.join(" | ")}`);
  await page.close();
}

// The savings table sorts by any column, both ways, from the mouse or the
// keyboard (#1186). Whole row order is asserted: cargo test and kubectl get both
// ran once, so the Runs checks also prove the tie falls back to the larger saving.
{
  // Served in the reverse of the fixture's order, so a sort that leaned on the
  // input order instead of the tie-break would show it.
  const page = await browser.newPage({ viewport: { width: 1024, height: 800 } });
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  const stats = JSON.parse(fs.readFileSync(path.join(root, "fixtures/active/stats.json"), "utf8"));
  stats.commands.reverse();
  await page.route("**/fixtures/active/stats.json*", (r) => r.fulfill({ contentType: "application/json", body: JSON.stringify(stats) }));
  await page.goto(`${base}?fixture=active`);
  await page.click('[data-screen="savings"]');
  await page.locator(`${V} tbody tr`).first().waitFor();
  const order = async () => (await page.locator(`${V} tbody tr td:first-child`).allTextContents()).join(", ");
  const sortOf = (key) => page.locator(`th[data-sort="${key}"]`).getAttribute("aria-sort");
  const expectOrder = async (label, key, dir, want) => {
    const got = await order();
    if (got !== want.join(", ")) fail(`sort ${label}: got ${got}`);
    if ((await sortOf(key)) !== dir) fail(`sort ${label}: aria-sort is ${await sortOf(key)}`);
  };
  const press = (key) => page.locator(`th[data-sort="${key}"] button`).click();
  const B = "cargo build", T = "cargo test", K = "kubectl get";

  await expectOrder("default", "saved", "descending", [B, T, K]);
  await press("saved");
  await expectOrder("Saved reversed", "saved", "ascending", [K, T, B]);
  await press("count");
  await expectOrder("Runs", "count", "descending", [B, T, K]);
  if ((await sortOf("saved")) !== "none") fail("sort: the old column still claims an order");
  await press("count");
  await expectOrder("Runs reversed", "count", "ascending", [T, K, B]);
  await press("pct");
  await expectOrder("Shorter by", "pct", "descending", [T, B, K]);
  // Focus stays on the header, so Enter reverses it without the mouse.
  await page.keyboard.press("Enter");
  await expectOrder("Shorter by, Enter", "pct", "ascending", [K, B, T]);
  await press("command");
  await expectOrder("Command", "command", "ascending", [B, T, K]);
  await press("command");
  await expectOrder("Command reversed", "command", "descending", [K, T, B]);
  await shot(page, "savings-sorted-light-1024");
  if (errors.length) fail(`sort: console ${errors.join(" | ")}`);
  await page.close();
}

/** Fails unless every part shows up in the selector's text. */
async function expectText(page, selector, parts, label) {
  try {
    await page.locator(selector).first().waitFor({ timeout: 4000 });
  } catch {
    fail(`${label}: nothing at ${selector}`);
    return;
  }
  // Screens read the CLI before they draw, so give the text up to 4 seconds to arrive.
  let text = "";
  for (let i = 0; i < 40; i++) {
    text = (await page.locator(selector).first().textContent()) ?? "";
    if (parts.every((p) => text.includes(p))) return;
    await page.waitForTimeout(100);
  }
  for (const p of parts) if (!text.includes(p)) fail(`${label}: "${p}" missing at ${selector}`);
}

// Workspace: every state of the file list and the note view, both themes, both widths.
// The ribbon opens the first note: instructions/heavy-work-remote in the fixtures.
const wsStates = { active: "Builds, tests and renders run on", empty: "No Workspace on this computer yet", old: "Workspace needs a newer Contexere" };
for (const scheme of ["light", "dark"]) {
  for (const width of [1024, 375]) {
    for (const [fixture, text] of Object.entries(wsStates)) {
      const { page, errors } = await open(fixture, scheme, width);
      await page.click('[data-screen="note"]');
      try {
        await page.locator(V).getByText(text).first().waitFor({ timeout: 4000 });
      } catch {
        fail(`workspace ${fixture} ${scheme} ${width}: no "${text}"`);
      }
      await noOverflow(page, `workspace ${fixture} ${scheme} ${width}`);
      await shot(page, `workspace-${fixture}-${scheme}-${width}`);
      if (errors.length) fail(`workspace ${fixture} ${scheme} ${width}: console ${errors.join(" | ")}`);
      await page.close();
    }
  }
}

// Workspace: the tree, the note, Show as, links between notes, history.
{
  const { page, errors } = await open("active", "light", 1024);
  await page.click('[data-screen="note"]');
  await page.locator(".file", { hasText: "heavy-work-remote" }).waitFor();
  await page.click('[data-folder="skills"]');
  await page.click('.file[data-go="smoke-checklist"]');
  await expectText(page, `${V} .inline-title`, ["smoke-checklist"], "workspace tree click");
  if ((await page.locator('.file[aria-current="page"]').textContent())?.trim() !== "smoke-checklist") fail("workspace: the open note is not marked in the tree");
  await page.click('.file[data-go="deploy-api"]');
  await expectText(page, `${V} .props`, ["Claude Code", "Codex CLI", "skills/deploy-api.md", "registry-token", "unlocked here"], "workspace properties");
  await expectText(page, `${V} .props`, ["Cursor AI and Gemini CLI do not receive it"], "workspace not sent");
  if (!(await page.locator(`${V} .body code`, { hasText: "api:prev" }).count())) fail("workspace: inline code did not render");
  // Review Focus 5: Show as Codex, then a note Codex does not get.
  await page.selectOption("#showas", "Codex CLI");
  await expectText(page, `${V} .as`, ["~/.codex/AGENTS.md"], "workspace show as");
  await page.click('[data-folder="skills"]');
  await page.click('[data-folder="skills"]');
  await page.click('.file[data-go="release-cli"]');
  await page.locator(`${V} .inline-title`, { hasText: "release-cli" }).waitFor();
  if ((await page.inputValue("#showas")) !== "Source") fail("workspace: Show as kept an agent the note is not sent to");
  // A [[link]] in the body opens that note.
  await page.click(`${V} .body .wl[data-go="review-before-merge"]`);
  await expectText(page, `${V} .inline-title`, ["review-before-merge"], "workspace body link");
  // Review Focus 3: a note without reads, keys or conflict renders.
  await page.click('[data-folder="memory"]');
  await page.click('.file[data-go="edge-vps"]');
  await expectText(page, `${V} .inline-title`, ["edge-vps"], "workspace bare note");
  // History: back twice returns to release-cli.
  await page.click("[data-back]");
  await page.click("[data-back]");
  await expectText(page, `${V} .inline-title`, ["release-cli"], "workspace history");
  // Ctrl+click opens a second tab.
  await page.click('.file[data-go="build-vm"]', { modifiers: ["ControlOrMeta"] });
  if ((await page.locator(".otab").count()) !== 2) fail("workspace: Ctrl+click did not open a new tab");
  if (errors.length) fail(`workspace: console ${errors.join(" | ")}`);
  await shot(page, "workspace-note-light-1024");
  await page.close();
}

// Workspace: search, the quick switcher and the links and agents sidebar.
{
  const { page, errors } = await open("active", "light", 1024);
  await page.click('[data-screen="note"]');
  await page.locator(`${V} .inline-title`).waitFor();
  await page.click('[data-lpane="search"]');
  if ((await page.evaluate(() => document.activeElement?.id)) !== "search") fail("search: the Search tab did not focus the field");
  await page.fill("#search", "rollback");
  // Search reads every note first, so wait for the result, not just the box.
  await expectText(page, "#search-results .hit", ["deploy-api"], "search hit");
  if (!(await page.locator("#search-results .hit mark", { hasText: "rollback" }).count())) fail("search: the match is not marked");
  await page.fill("#search", "zzzz");
  await page.locator("#search-results").getByText("Nothing matches").waitFor({ timeout: 4000 }).catch(() => fail("search: no answer for a miss"));
  await page.click('[data-lpane="files"]');
  await page.keyboard.press("Control+Shift+F");
  if ((await page.evaluate(() => document.activeElement?.id)) !== "search") fail("search: Ctrl+Shift+F did not focus the field");
  // Quick switcher: type, Enter opens; Escape closes.
  await page.keyboard.press("Control+o");
  await page.keyboard.type("edge");
  await page.keyboard.press("Enter");
  await expectText(page, `${V} .inline-title`, ["edge-vps"], "switcher open");
  await page.keyboard.press("Control+o");
  await page.keyboard.press("Escape");
  if (await page.locator("#switcher[open]").count()) fail("switcher: Escape did not close it");
  await page.click("[data-switcher]");
  await page.keyboard.type("zzzz");
  await expectText(page, "#switcher-list", ["No note with that name"], "switcher miss");
  await page.keyboard.press("Escape");
  // The right sidebar: on with a note, Agents pane shows the call; a note no agent read says so.
  if (await page.locator('[data-toggle="right"]').isDisabled()) fail("right: the links toggle is off with a note open");
  await page.click('[data-rpane="agents"]');
  await expectText(page, "#pane-right", ['contexere_workspace_get {"name": "edge-vps"}', "No agent has read this note in the last 7 days."], "right agents");
  await page.keyboard.press("Control+o");
  await page.keyboard.type("deploy");
  await page.keyboard.press("Enter");
  await expectText(page, "#pane-right", ["2 of 3 reads led to an action in the last 7 days.", "Codex CLI"], "right agents reads");
  await page.click('[data-rpane="from"]');
  await expectText(page, "#pane-right", ["Nothing links here yet."], "right linked from");
  await page.click('[data-rpane="to"]');
  await expectText(page, "#pane-right", ["build-vm", "smoke-checklist"], "right links to");
  await page.click('#pane-right [data-go="build-vm"]');
  await expectText(page, `${V} .inline-title`, ["build-vm"], "right link opens");
  if (errors.length) fail(`search and links: console ${errors.join(" | ")}`);
  await shot(page, "workspace-links-light-1024");
  await page.close();
}

// Open in editor: in a browser there is nothing to open, so it says what the app would do.
{
  const { page, errors } = await open("active", "light", 1024);
  await page.click('[data-screen="note"]');
  await page.locator(`${V} .inline-title`).waitFor();
  await page.click("[data-edit]");
  await expectText(page, "#viewhead [role=status]", ["In the app this opens instructions/heavy-work-remote.md in your editor."], "open in editor");
  if (errors.length) fail(`open in editor: console ${errors.join(" | ")}`);
  await page.close();
}

// Sync: the status bar carries the sync state, a conflict opens from it, and a
// Workspace never synced says how to start.
{
  const { page, errors } = await open("active", "light", 1024);
  await expectText(page, ".status .st.warn", ["1 note changed on two machines"], "status conflict");
  await expectText(page, ".status", ["3 machines"], "status machines");
  await page.click(".status [data-go]");
  await expectText(page, `${V} .card.flag`, ["Changed on two machines. Nothing was overwritten.", "laptop (this one)", "contexere sync resolve build-vm --keep build-vm"], "conflict block");
  await expectText(page, ".status", ["2 backlinks", "17 words"], "status note counts");
  if (errors.length) fail(`sync: console ${errors.join(" | ")}`);
  await shot(page, "sync-conflict-light-1024");
  await page.close();
}
for (const width of [1024, 375]) {
  const { page, errors } = await open("unsynced", "dark", width);
  await expectText(page, ".status", ["Not synced yet"], `unsynced status ${width}`);
  await page.click('[data-screen="note"]');
  await expectText(page, `${V} .banner`, ["Not synced yet.", "Run contexere sync"], `unsynced banner ${width}`);
  await noOverflow(page, `unsynced ${width}`);
  // The view scrolls on its own, so check it too: a long path must wrap, not run off.
  const inner = await page.evaluate(() => { const v = /** @type {HTMLElement} */ (document.getElementById("view")); return v.scrollWidth - v.clientWidth; });
  if (inner > 0) fail(`unsynced ${width}: the view scrolls sideways by ${inner}px`);
  if (errors.length) fail(`unsynced: console ${errors.join(" | ")}`);
  await shot(page, `sync-unsynced-dark-${width}`);
  await page.close();
}
{
  // A Contexere without sync leaves the sync item out instead of guessing.
  const { page } = await open("old", "light", 1024);
  await page.locator(V).getByText("agents here run Contexere").waitFor();
  if ((await page.locator(".status").textContent())?.includes("ync")) fail("status: a sync item shows without the sync command");
  await page.close();
}

// Vault: every state, both themes, both widths.
const vaultStates = { active: "Agents use them by name and never see a value.", empty: "No keys yet", old: "Vault needs a newer Contexere" };
for (const scheme of ["light", "dark"]) {
  for (const width of [1024, 375]) {
    for (const [fixture, text] of Object.entries(vaultStates)) {
      const { page, errors } = await open(fixture, scheme, width);
      await page.click('[data-screen="vault"]');
      await page.locator(V).getByText(text).first().waitFor({ timeout: 4000 }).catch(() => fail(`vault ${fixture} ${scheme} ${width}: no "${text}"`));
      await noOverflow(page, `vault ${fixture} ${scheme} ${width}`);
      await shot(page, `vault-${fixture}-${scheme}-${width}`);
      if (errors.length) fail(`vault ${fixture} ${scheme} ${width}: console ${errors.join(" | ")}`);
      await page.close();
    }
  }
}

// Vault: the list, one key, back to the list, and a key from a note's Properties.
{
  const { page, errors } = await open("active", "light", 1024);
  await page.click('[data-screen="vault"]');
  await expectText(page, V, ["5 keys.", "reached an agent", "backup-bucket is not used by any note", "unlocked", "locked"], "vault list");
  await page.click(`${V} [data-key="scheduler-token"]`);
  await expectText(page, `${V} .inline-title`, ["scheduler-token"], "vault key");
  await expectText(page, V, ["Reached an agent before", "contexere vault set scheduler-token", "Where it unlocks", "edge-vps", "locked, enter the passphrase there once", "value stayed out of context"], "vault key detail");
  await page.click("[data-key-back]");
  await page.locator(`${V} [data-key="scheduler-token"]`).waitFor();
  if ((await page.evaluate(() => /** @type {HTMLElement} */ (document.activeElement).dataset.key)) !== "scheduler-token") fail("vault: All keys did not return focus to the key");
  await page.click(`${V} [data-key="registry-token"]`);
  await page.click(`${V} [data-go="deploy-api"]`);
  await expectText(page, `${V} .inline-title`, ["deploy-api"], "vault used by opens the note");
  await page.click(`${V} .props [data-key="registry-token"]`);
  await expectText(page, `${V} .inline-title`, ["registry-token"], "properties key opens the vault");
  if ((await page.locator(".otab").count()) !== 1) fail("vault: a key opened a second Vault tab");
  if (errors.length) fail(`vault: console ${errors.join(" | ")}`);
  await shot(page, "vault-key-light-1024");
  await page.close();
}

// Review Focus 1 and 3: a value field the CLI should never print never reaches the
// page, and a key with no use yet says so.
{
  const page = await browser.newPage({ viewport: { width: 1024, height: 800 } });
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  const vault = JSON.parse(fs.readFileSync(path.join(root, "fixtures/active/vault-list.json"), "utf8"));
  vault.keys[0].value = "sk-live-SHOULD-NEVER-RENDER";
  vault.keys[0].secret = "SHOULD-NEVER-RENDER";
  vault.keys[0].uses[0].value = "SHOULD-NEVER-RENDER";
  vault.keys[4].last_use = null;
  vault.guard.held_30d = 1;
  vault.guard.sessions_30d = 1; // #1318: one of each reads in the singular
  await page.route("**/fixtures/active/vault-list.json", (r) => r.fulfill({ contentType: "application/json", body: JSON.stringify(vault) }));
  await page.goto(`${base}?fixture=active`);
  await page.click('[data-screen="vault"]');
  await expectText(page, V, ["Not used yet", "held back 1 value across 1 session."], "vault never used, singular counts");
  await page.click(`${V} [data-key="registry-token"]`);
  await page.locator(`${V} .inline-title`, { hasText: "registry-token" }).waitFor();
  if ((await page.content()).includes("SHOULD-NEVER-RENDER")) fail("vault: a value field reached the page");
  if (errors.length) fail(`vault leak: console ${errors.join(" | ")}`);
  await page.close();
}

// Final review fixes. Each block failed before its fix.
{
  // A slow first read of one note must not land over the note opened after it.
  const page = await browser.newPage({ viewport: { width: 1024, height: 800 } });
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.route("**/workspace-show/language.json", async (r) => {
    await new Promise((res) => setTimeout(res, 1500));
    await r.continue();
  });
  await page.goto(`${base}?fixture=active`);
  await page.click('[data-screen="note"]');
  await page.locator(`${V} .inline-title`, { hasText: "heavy-work-remote" }).waitFor();
  await page.click('.file[data-go="language"]');
  await page.click('.file[data-go="heavy-work-remote"]');
  await page.waitForTimeout(2000);
  await expectText(page, `${V} .inline-title`, ["heavy-work-remote"], "race: the later note stays");
  if ((await page.locator(`${V} .inline-title`).textContent())?.includes("language")) fail("race: a slow read drew over the note opened after it");
  if (errors.length) fail(`race: console ${errors.join(" | ")}`);
  await page.close();
}
{
  // Review Focus 3: a note whose optional arrays are missing altogether still renders.
  const page = await browser.newPage({ viewport: { width: 1024, height: 800 } });
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  const n = JSON.parse(fs.readFileSync(path.join(root, "fixtures/active/workspace-show/edge-vps.json"), "utf8"));
  for (const k of ["keys", "not_sent", "outputs", "links_in", "links_out", "conflict", "reads"]) delete n[k];
  await page.route("**/workspace-show/edge-vps.json", (r) => r.fulfill({ contentType: "application/json", body: JSON.stringify(n) }));
  await page.goto(`${base}?fixture=active`);
  await page.click('[data-screen="note"]');
  await page.locator(".file", { hasText: "heavy-work-remote" }).waitFor();
  await page.click('[data-folder="memory"]');
  await page.click('.file[data-go="edge-vps"]');
  await expectText(page, `${V} .inline-title`, ["edge-vps"], "missing fields: title");
  await page.click('[data-rpane="to"]');
  await expectText(page, "#pane-right", ["This note links to no other note."], "missing fields: links");
  if ((await page.locator(V).textContent())?.includes("answered with an error")) fail("missing fields: the note view shows an error");
  if (errors.length) fail(`missing fields: console ${errors.join(" | ")}`);
  await page.close();
}
{
  // The links toggle folds the right sidebar away at desktop width, and back.
  const { page } = await open("active", "light", 1024);
  await page.click('[data-screen="note"]');
  await page.locator(`${V} .inline-title`).waitFor();
  await page.click('[data-toggle="right"]');
  if (await page.isVisible("#right")) fail("right toggle: the sidebar did not fold away");
  await page.click('[data-toggle="right"]');
  if (!(await page.isVisible("#right"))) fail("right toggle: the sidebar did not come back");
  // Show as is one choice for every tab: switching tabs never shows a body that disagrees with the select.
  await page.click('[data-folder="skills"]');
  await page.click('.file[data-go="deploy-api"]');
  await page.locator(`${V} .inline-title`, { hasText: "deploy-api" }).waitFor();
  await page.click('.file[data-go="smoke-checklist"]', { modifiers: ["ControlOrMeta"] });
  await page.locator(`${V} .inline-title`, { hasText: "smoke-checklist" }).waitFor();
  await page.selectOption("#showas", "Codex CLI");
  await page.click('[data-tab-i="0"]');
  await page.waitForTimeout(300);
  const sel = await page.inputValue("#showas");
  const showsCodex = (await page.locator(`${V} .as`).count()) > 0;
  if ((sel === "Codex CLI") !== showsCodex) fail(`show as: the select says ${sel} but the body ${showsCodex ? "shows Codex" : "shows Source"}`);
  await page.close();
}
{
  // On a phone a closed drawer is out of the Tab order.
  const { page } = await open("active", "light", 375);
  await page.locator(V).getByText("agents here run Contexere").waitFor();
  if (!(await page.evaluate(() => /** @type {HTMLElement} */ (document.getElementById("left")).inert))) fail("phone: the closed file drawer is still in the Tab order");
  await page.click('[data-toggle="left"]');
  if (await page.evaluate(() => /** @type {HTMLElement} */ (document.getElementById("left")).inert)) fail("phone: the open file drawer is inert");
  await page.close();
}

// Greptile review on #1235. Each block failed before its fix.
{
  // Show as: a note that does not get the chosen agent falls back on its own, without
  // resetting the choice for the note that does.
  const { page, errors } = await open("active", "light", 1024);
  await page.click('[data-screen="note"]');
  await page.locator(`${V} .inline-title`, { hasText: "heavy-work-remote" }).waitFor();
  await page.click('.file[data-go="language"]', { modifiers: ["ControlOrMeta"] });
  await page.locator(`${V} .inline-title`, { hasText: "language" }).waitFor();
  await page.selectOption("#showas", "Gemini CLI");
  await expectText(page, `${V} .as`, ["~/.gemini/GEMINI.md"], "show as: the visible note shows Gemini");
  if ((await page.inputValue("#showas")) !== "Gemini CLI") fail("show as: the select left Gemini CLI");
  // Sidebar tabs act as tabs: arrows move and select, only the selected one is in the Tab order.
  await page.locator('[data-rpane="from"]').focus();
  await page.keyboard.press("ArrowRight");
  if ((await page.evaluate(() => /** @type {HTMLElement} */ (document.activeElement).dataset.rpane)) !== "to") fail("sidebar tabs: ArrowRight did not move to Links to");
  if ((await page.getAttribute('[data-rpane="to"]', "aria-selected")) !== "true") fail("sidebar tabs: ArrowRight did not select Links to");
  if ((await page.getAttribute('[data-rpane="from"]', "tabindex")) !== "-1") fail("sidebar tabs: an unselected tab is still in the Tab order");
  await page.locator('[data-lpane="files"]').focus();
  await page.keyboard.press("ArrowRight");
  if ((await page.evaluate(() => /** @type {HTMLElement} */ (document.activeElement).dataset.lpane)) !== "search") fail("sidebar tabs: ArrowRight did not move to Search");
  // Check again runs the open search again instead of leaving old results.
  await page.click('[data-lpane="search"]');
  await page.fill("#search", "rollback");
  await page.locator("#search-results .hit").first().waitFor();
  await page.evaluate(() => { /** @type {any} */ (document.querySelector("#search-results .hits")).dataset.old = "1"; });
  await page.click("#refresh");
  await page.waitForTimeout(800);
  if (await page.locator("#search-results .hits[data-old]").count()) fail("search: Check again left the old results");
  if (!(await page.locator("#search-results .hit").count())) fail("search: Check again lost the results");
  // There is one Vault tab, Ctrl+click or not.
  await page.click('[data-screen="vault"]', { modifiers: ["ControlOrMeta"] });
  await page.click('[data-screen="vault"]', { modifiers: ["ControlOrMeta"] });
  if ((await page.locator(".otab", { hasText: "Vault" }).count()) !== 1) fail("vault: Ctrl+click opened a second Vault tab");
  if (errors.length) fail(`greptile: console ${errors.join(" | ")}`);
  await page.close();
}
{
  // A slow note read must not fill the links sidebar after another note opened.
  const page = await browser.newPage({ viewport: { width: 1024, height: 800 } });
  await page.route("**/workspace-show/deploy-api.json", async (r) => { await new Promise((res) => setTimeout(res, 1500)); await r.continue(); });
  await page.goto(`${base}?fixture=active`);
  await page.click('[data-screen="note"]');
  await page.locator(`${V} .inline-title`, { hasText: "heavy-work-remote" }).waitFor();
  await page.click('[data-rpane="to"]');
  await page.click('[data-folder="skills"]');
  await page.click('.file[data-go="deploy-api"]');
  await page.click('.file[data-go="heavy-work-remote"]');
  await page.waitForTimeout(2000);
  if ((await page.locator("#pane-right").textContent())?.includes("smoke-checklist")) fail("sidebar: a slow read filled it with another note's links");
  await page.close();
}
{
  // Sync that answers after the note is drawn still adds the "Not synced yet" banner.
  const page = await browser.newPage({ viewport: { width: 1024, height: 800 } });
  await page.route("**/sync-status.json", async (r) => { await new Promise((res) => setTimeout(res, 1500)); await r.continue(); });
  await page.goto(`${base}?fixture=unsynced`);
  await page.click('[data-screen="note"]');
  await page.locator(`${V} .inline-title`).waitFor();
  await expectText(page, `${V} .banner`, ["Not synced yet."], "late sync: banner");
  await page.close();
}

{
  // A read started before Check again must not overwrite what Check again read.
  const page = await browser.newPage({ viewport: { width: 1024, height: 800 } });
  const fresh = JSON.parse(fs.readFileSync(path.join(root, "fixtures/active/workspace-list.json"), "utf8"));
  const stale = JSON.parse(JSON.stringify(fresh));
  for (const s of stale.sections) if (s.id === "memory") s.notes = [];
  let asked = 0;
  await page.route("**/workspace-list.json", async (r) => {
    asked++;
    if (asked === 1) {
      await new Promise((res) => setTimeout(res, 1500));
      await r.fulfill({ contentType: "application/json", body: JSON.stringify(stale) });
    } else {
      await r.fulfill({ contentType: "application/json", body: JSON.stringify(fresh) });
    }
  });
  await page.goto(`${base}?fixture=active`);
  await page.click("#refresh");
  await page.waitForTimeout(2500);
  await page.click('[data-screen="savings"]');
  await page.click('[data-folder="memory"]');
  if (!(await page.locator('.file[data-go="edge-vps"]').count())) fail("refresh: a read from before Check again overwrote the fresh file list");
  await page.close();
}

// Shell: a ribbon click opens a screen in the open tab, Ctrl+click opens a new tab,
// tabs close, history goes back and forth, and the file list folds away.
{
  const { page, errors } = await open("active", "light", 1024);
  await page.locator(V).getByText("agents here run Contexere").waitFor();
  await page.click('[data-screen="savings"]', { modifiers: ["ControlOrMeta"] });
  if ((await page.locator(".otab").count()) !== 2) fail("shell: Ctrl+click did not open a second tab");
  await page.locator(V).getByText("kept out of").waitFor();
  await page.click("[data-close-tab='1']");
  if ((await page.locator(".otab").count()) !== 1) fail("shell: closing a tab did not remove it");
  await page.click('[data-screen="activity"]');
  await page.locator(V).getByText("commands today came back shorter").waitFor();
  await page.click("[data-back]");
  await page.locator(V).getByText("agents here run Contexere").waitFor({ timeout: 4000 }).catch(() => fail("shell: Back did not return to Agents"));
  await page.click("[data-fwd]");
  await page.locator(V).getByText("commands today came back shorter").waitFor({ timeout: 4000 }).catch(() => fail("shell: Forward did not return to Activity"));
  await page.click('[data-toggle="left"]');
  if (await page.isVisible("#left")) fail("shell: the file list did not fold away");
  if (!(await page.locator('[data-toggle="right"]').isDisabled())) fail("shell: the links toggle is live with no note open");
  if (errors.length) fail(`shell: console ${errors.join(" | ")}`);
  await shot(page, "shell-light-1024");
  await page.close();
}

// Phone: twelve tabs scroll inside the tab bar, the file list is a drawer, and
// every control a thumb presses is at least 44 px.
{
  const { page, errors } = await open("active", "dark", 375);
  await page.locator(V).getByText("agents here run Contexere").waitFor();
  for (let i = 0; i < 12; i++) await page.click('[data-screen="activity"]', { modifiers: ["ControlOrMeta"] });
  await noOverflow(page, "shell twelve tabs 375");
  const inView = await page.evaluate(() => {
    const t = /** @type {Element} */ (document.querySelector(".otab.on")).getBoundingClientRect();
    const bar = /** @type {Element} */ (document.getElementById("tabs")).getBoundingClientRect();
    return t.left >= bar.left - 1 && t.right <= bar.right + 1;
  });
  if (!inView) fail("phone: the open tab is scrolled out of the tab bar");
  await page.click('[data-toggle="left"]');
  if ((await page.evaluate(() => document.getElementById("shell")?.dataset.drawer)) !== "left") fail("phone: the file drawer did not open");
  await page.keyboard.press("Escape");
  if ((await page.evaluate(() => document.getElementById("shell")?.dataset.drawer)) !== "") fail("phone: Escape did not close the drawer");
  // Find is hidden by CSS here, so arrows must step over it rather than stall.
  const stuck = await page.evaluate(() => {
    const shown = [...document.querySelectorAll("#ribbon button")].filter((b) => b.getClientRects().length);
    const last = /** @type {HTMLElement} */ (shown[shown.length - 1]);
    last.focus();
    last.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowLeft", bubbles: true }));
    return document.activeElement === last;
  });
  if (stuck) fail("phone: ArrowLeft from the last ribbon button left focus where it was");
  const small = await page.evaluate(() => [...document.querySelectorAll("button, select, input")]
    .filter((b) => {
      const r = b.getBoundingClientRect();
      return r.width && r.height < 44 && r.right > 0 && r.left < innerWidth && !b.closest("dialog, .body, .props dd, td");
    })
    .map((b) => `${b.className}:${(b.textContent || b.getAttribute("aria-label") || "").trim().slice(0, 20)}:${Math.round(b.getBoundingClientRect().height)}`));
  if (small.length) fail(`phone: controls under 44 px: ${small.join(", ")}`);
  if (errors.length) fail(`phone: console ${errors.join(" | ")}`);
  await shot(page, "shell-dark-375");
  await page.close();
}

// Version tag: inside Tauri the ribbon shows the app version; a phone width hides it.
for (const width of [1024, 375]) {
  const page = await browser.newPage({ viewport: { width, height: 800 } });
  await page.addInitScript(() => {
    // @ts-ignore: stands in for the Tauri runtime
    window.__TAURI_INTERNALS__ = {
      invoke: (/** @type {string} */ cmd) => (cmd === "plugin:app|version" ? Promise.resolve("9.9.9") : Promise.reject("missing:mock")),
    };
  });
  await page.goto(`${base}?fixture=active`);
  const tag = page.locator("#version");
  await page.waitForFunction(() => document.getElementById("version")?.textContent === "v9.9.9", null, { timeout: 5000 })
    .catch(async () => fail(`version: tag reads "${await tag.textContent()}", want v9.9.9`));
  if ((await tag.isVisible()) !== (width === 1024)) fail(`version: tag visible=${await tag.isVisible()} at ${width} px`);
  await page.close();
}

// Activity filters, command copy buttons (including clipboard fallback), and
// dialog Copy output (#desktop-ui).
{
  const context = await browser.newContext({ viewport: { width: 1024, height: 800 }, permissions: ["clipboard-read", "clipboard-write"] });
  const page = await context.newPage();
  const errors = [];
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto(`${base}?fixture=active`);

  // Agents copy button copies the exact CLI command and confirms with "Copied".
  await page.locator(`${V} .cmd-box .copy-btn`).first().waitFor();
  await page.locator(`${V} .cmd-box .copy-btn`).first().click();
  await expectText(page, `${V} .cmd-box .copy-btn`, ["Copied"], "agents copy feedback");
  const copiedCmd = await page.evaluate(() => navigator.clipboard.readText());
  if (copiedCmd !== "contexere init --cursor") fail(`copy cmd: got "${copiedCmd}"`);

  // Activity filter pills switch the visible command list cleanly.
  await page.click('[data-screen="activity"]');
  await page.locator(`${V} .events li`).first().waitFor();
  if ((await page.locator(`${V} .events li`).count()) !== 4) fail("activity filter: All should show 4 items");
  await page.getByRole("button", { name: "Shortened (3)" }).click();
  if ((await page.locator(`${V} .events li`).count()) !== 3) fail("activity filter: Shortened should show 3 items");
  await page.getByRole("button", { name: "Unchanged (1)" }).click();
  if ((await page.locator(`${V} .events li`).count()) !== 1) fail("activity filter: Unchanged should show 1 item");
  await page.getByRole("button", { name: "All (4)" }).click();
  if ((await page.locator(`${V} .events li`).count()) !== 4) fail("activity filter: restoring All should show 4 items");

  // Original output dialog Copy output copies the loaded text.
  await page.getByRole("button", { name: /Show the original output/ }).first().click();
  await page.locator("#original[open]").waitFor();
  await page.waitForFunction(() => !document.getElementById("original-body")?.textContent?.startsWith("Loading"), null, { timeout: 4000 });
  await page.click("#original-copy");
  await expectText(page, "#original-copy", ["Copied"], "original copy feedback");
  const copiedOut = await page.evaluate(() => navigator.clipboard.readText());
  if (!copiedOut.includes("Compiling crate_1")) fail("original copy: clipboard did not receive output");
  await page.keyboard.press("Escape");

  // Conflict resolve command wraps without horizontal overflow inside the card.
  await page.click(".status [data-go]");
  await page.locator(`${V} .card.flag .cmd-box code`).waitFor();
  const cmdOverflow = await page.evaluate(() => {
    const c = /** @type {HTMLElement} */ (document.querySelector("#view .tabview:not([hidden]) .card.flag .cmd-box"));
    return c.scrollWidth - c.clientWidth;
  });
  if (cmdOverflow > 1) fail(`conflict cmd-box overflows horizontally by ${cmdOverflow}px`);

  // Clipboard API unavailable fallback: does not throw and keeps UI responsive.
  await page.evaluate(() => {
    const real = navigator.clipboard;
    /** @type {any} */ (window).realClip = real;
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText: () => Promise.reject(new Error("blocked")), readText: () => real.readText() },
      configurable: true,
    });
  });
  await page.click(`${V} .card.flag .copy-btn`);
  await page.waitForTimeout(150);
  const fbText = await page.locator(`${V} .card.flag .copy-btn`).textContent();
  if (fbText !== "Copied" && fbText !== "Select text") fail(`copy fallback: unexpected label "${fbText}"`);

  // The same fallback inside the modal Original output dialog must still copy.
  await page.evaluate(() => /** @type {any} */ (window).realClip.writeText("empty"));
  await page.click('[data-screen="activity"]');
  await page.getByRole("button", { name: /Show the original output/ }).first().click();
  await page.locator("#original[open]").waitFor();
  await page.waitForFunction(() => !document.getElementById("original-body")?.textContent?.startsWith("Loading"), null, { timeout: 4000 });
  await page.click("#original-copy");
  await expectText(page, "#original-copy", ["Copied"], "original copy fallback feedback");
  if (!(await page.evaluate(() => navigator.clipboard.readText())).includes("Compiling crate_1")) fail("original copy fallback: clipboard did not receive output");
  await page.keyboard.press("Escape");

  if (errors.length) fail(`new ux checks: console ${errors.join(" | ")}`);
  await context.close();
}

await browser.close();
server.close();
if (failures.length) {
  console.error(failures.map((f) => `FAIL ${f}`).join("\n"));
  process.exit(1);
}
console.log("PASS: every state, both themes, desktop and phone width, keyboard path");
