// @ts-check
// Workspace: the notes every agent gets, as a file tree and a reading view. Read only;
// changes happen in an editor or a terminal.
import { workspaceList, workspaceShow, syncStatus, openNote, DataError } from "../data.js";
import { el, prose, showLoading, cmdBox, statusPill } from "../ui.js";
import { parseMarkdown } from "../markdown.js";
import { go, refocus, onReload, refreshStatus } from "../shell.js";
import { keyButton } from "./vault.js";

/** @typedef {import("../data.js").WorkspaceList} WorkspaceList */
/** @typedef {import("../data.js").Note} Note */
/** @typedef {import("../shell.js").Entry} Entry */
/** @typedef {import("../markdown.js").Inline} Inline */

/** @type {Promise<WorkspaceList> | null} */
let listP = null;
/** @type {WorkspaceList | null} */
let list = null;
/** @type {Map<string, Promise<Note>>} */
const notes = new Map();
/** @type {Set<string>} */
const folders = new Set();
let openedFor = "";
let lastNote = "";
let agentShown = "Source";
/** Where each note is drawn, so a Show as change redraws every open copy. @type {Map<string, Set<HTMLElement>>} */
const views = new Map();

/** @type {import("../data.js").SyncStatus | null} */
let sync = null;
/** Notes already read, so the status bar can count them without waiting. @type {Map<string, Note>} */
const ready = new Map();

/** Counts Check again presses; a reply from an earlier count is too old to keep. */
let gen = 0;

onReload(() => { gen++; listP = null; list = null; notes.clear(); ready.clear(); sync = null; loadSync(); });

/** Reads sync status once, then redraws the status bar. A Contexere without it shows no sync item. */
export function loadSync() {
  const mine = gen;
  syncStatus().then(
    (s) => { if (mine !== gen) return; sync = s; refreshStatus(); redrawAll(); },
    () => { if (mine !== gen) return; sync = null; refreshStatus(); },
  );
}

/** Draws every open note again, for a change that applies to all of them. */
async function redrawAll() {
  for (const [name, set] of views) {
    for (const v of set) {
      if (!v.isConnected) { set.delete(v); continue; }
      draw(v, await loadNote(name));
    }
  }
}

/** Forgets note views that are no longer on the page (replaced, closed or reloaded). */
function pruneViews() {
  for (const [name, set] of views) {
    for (const v of set) if (!v.isConnected) set.delete(v);
    if (!set.size) views.delete(name);
  }
}

/** @returns {Promise<WorkspaceList>} */
export function loadList() {
  if (!listP) {
    const mine = gen;
    listP = workspaceList();
    listP.then((l) => { if (mine === gen) list = l; }, () => {});
  }
  return listP;
}

/** @param {string} name */
export function loadNote(name) {
  let p = notes.get(name);
  if (!p) {
    const mine = gen;
    p = workspaceShow(name);
    notes.set(name, p);
    p.then((n) => { if (mine !== gen) return; ready.set(name, n); refreshStatus(); }, () => {});
  }
  return p;
}

/** @param {string} name */
const sectionOf = (name) => list?.sections.find((s) => s.notes.some((n) => n.name === name));
/** @param {string} name */
const exists = (name) => !!sectionOf(name);

/** "Cursor AI", "Cursor AI and Gemini CLI", "A, B and C". @param {string[]} names */
function andList(names) {
  return names.length < 2 ? names.join("") : `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
}

/** @param {number} at */
const day = (at) => new Date(at * 1000).toLocaleDateString("en-US", { month: "short", day: "numeric" });

/**
 * What Show as means for this note: the agent picked, if the note is sent to it, else
 * Source. The fallback is per note; the choice itself stays for notes that do get it.
 * @param {Note} n
 */
function effectiveAgent(n) {
  return agentShown === "Source" || n.agents.some((a) => a.name === agentShown) ? agentShown : "Source";
}

/** Opens a note from a click: a new tab with Ctrl, Cmd or the middle button. @param {HTMLElement} b @param {string} name */
function opener(b, name) {
  b.addEventListener("click", (ev) => go({ kind: "note", name }, { newTab: ev.metaKey || ev.ctrlKey }));
  b.addEventListener("auxclick", (ev) => { if (ev.button === 1) { ev.preventDefault(); go({ kind: "note", name }, { newTab: true }); } });
  return b;
}

// ---- File tree ------------------------------------------------------------

/** @param {HTMLElement} pane @param {Entry | null} e */
export function renderTree(pane, e) {
  const current = e?.kind === "note" ? e.name : "";
  if (list) { drawTree(pane, list, current); return; }
  pane.replaceChildren(el("p", { class: "pane-msg muted", role: "status" }, "Reading the Workspace"));
  const mine = gen;
  loadList().then((l) => { if (mine === gen) drawTree(pane, l, current); }, (err) => {
    if (mine !== gen) return;
    const kind = err instanceof DataError ? err.kind : "failed";
    pane.replaceChildren(el("p", { class: "pane-msg muted" },
      kind === "unsupported" ? "Workspace needs a newer Contexere."
      : kind === "missing" ? "Contexere is not installed on this computer."
      : "The file list could not be read."));
  });
}

/** @param {HTMLElement} pane @param {WorkspaceList} l @param {string} current */
function drawTree(pane, l, current) {
  if (!l.initialized) {
    pane.replaceChildren(el("p", { class: "pane-msg muted" }, "No Workspace on this computer yet."));
    return;
  }
  // The folder of a note that just opened unfolds once; after that the person decides.
  if (current && current !== openedFor) {
    openedFor = current;
    const s = sectionOf(current);
    if (s) folders.add(s.id);
  }
  const collapse = el("button", { type: "button", class: "mini", "aria-label": "Collapse all folders" }, "Collapse");
  collapse.addEventListener("click", () => { folders.clear(); drawTree(pane, l, current); refocus(".pane-head .mini"); });
  pane.replaceChildren(
    el("div", { class: "pane-head" }, el("h2", null, "Workspace"), collapse),
    el("ul", { class: "tree" }, ...l.sections.map((s) => {
      const open = folders.has(s.id);
      const hasConflict = s.notes.some((n) => n.conflict);
      const folder = el("button", { type: "button", class: "folder", "data-folder": s.id, "aria-expanded": String(open) },
        el("span", { class: "chev", "aria-hidden": "true" }, open ? "▾" : "▸"),
        el("span", { class: "folder-name" }, s.id),
        hasConflict && el("span", { class: "folder-warn", title: "Has a note with a conflict", "aria-label": "has conflict" }),
        el("span", { class: "folder-count" }, String(s.notes.length)));
      folder.addEventListener("click", () => {
        if (folders.has(s.id)) folders.delete(s.id); else folders.add(s.id);
        drawTree(pane, l, current);
        refocus(`[data-folder="${s.id}"]`);
      });
      return el("li", null, folder, open && el("ul", { class: "files" }, ...s.notes.map((n) => {
        const b = opener(el("button", { type: "button", class: "file", "data-go": n.name }, n.name,
          n.conflict && " ", n.conflict && el("span", { class: "tag-warn" }, "conflict")), n.name);
        if (n.name === current) b.setAttribute("aria-current", "page");
        return el("li", null, b);
      })));
    })),
  );
}

// ---- Note view ------------------------------------------------------------

/** @param {Inline[]} parts */
function inlines(parts) {
  return parts.map((p) => {
    if (p.t === "text") return p.v;
    if (p.t === "code") return el("code", null, p.v);
    return exists(p.name)
      ? opener(el("button", { type: "button", class: "wl", "data-go": p.name }, p.name), p.name)
      : el("span", { class: "wl missing", title: "No note with this name yet" }, p.name);
  });
}

/** @param {string} text */
function body(text) {
  return el("div", { class: "body" }, ...parseMarkdown(text).map((b) => {
    if (b.t === "pre") return el("pre", null, b.v);
    if (b.t === "ul") return el("ul", null, ...b.items.map((i) => el("li", null, ...inlines(i))));
    return el("p", null, ...b.lines.flatMap((line, i) => (i ? [el("br"), ...inlines(line)] : inlines(line))));
  }));
}

/** @param {string} term @param {...(Node | string | null | false)} value */
const row = (term, ...value) => el("div", null, el("dt", null, term), el("dd", null, ...value));

/** @param {HTMLElement} view @param {Note} n */
function draw(view, n) {
  const agent = effectiveAgent(n);
  const label = list?.sections.find((s) => s.id === n.section)?.label ?? n.section;
  const props = el("details", { class: "props", open: "" },
    el("summary", null, "Properties"),
    el("dl", null,
      row("type", label),
      row("agents", ...n.agents.map((a) => el("span", { class: "chip" }, a.name)),
        n.not_sent.length > 0 && el("span", { class: "muted not-sent" },
          `${andList(n.not_sent.map((a) => a.name))} ${n.not_sent.length === 1 ? "does" : "do"} not receive it`)),
      row("machines", n.machines ? n.machines.join(", ") : "all machines"),
      row("updated", day(n.updated)),
      n.keys.length > 0 && row("keys", ...n.keys.flatMap((k, i) => [
        i ? el("br") : "",
        keyButton(k.name), " ",
        el("span", { class: k.unlocked ? "lock ok" : "lock no" }, k.unlocked ? "unlocked here" : "locked here"),
      ])),
      row("file", el("code", null, n.file)),
    ),
  );
  const out = agent === "Source" ? null : n.outputs.find((o) => o.agent.name === agent);
  const here = sync?.machines.find((m) => m.here)?.name ?? "this machine";
  view.replaceChildren(el("div", { class: "reading" },
    sync?.state === "never" && el("div", { class: "banner", role: "status" },
      prose(`Not synced yet. These notes are only on ${here}. Run \`contexere sync\` to share them with your other machines.`)),
    // A conflict is the one thing on a note that needs the person, so it comes first.
    n.conflict && el("div", { class: "card warn-card flag" },
      el("h3", null, "Changed on two machines. Nothing was overwritten."),
      el("div", { class: "pair" },
        el("div", null, el("p", { class: "muted who" }, `${n.conflict.mine.machine} (this one)`), el("pre", null, n.conflict.mine.text)),
        el("div", null, el("p", { class: "muted who" }, n.conflict.theirs.machine), el("pre", null, n.conflict.theirs.text)),
      ),
      el("p", { class: "fix" }, prose("Keep one with the command below, or edit the file and run `contexere sync`.")),
      cmdBox(n.conflict.resolve),
    ),
    el("span", { class: "note-eyebrow" }, label),
    el("h2", { class: "inline-title", "data-title": "", tabindex: "-1" }, n.name),
    props,
    ...(out
      ? [el("p", { class: "muted as" }, prose(`What ${agent} reads, in \`${out.file}\``)), el("div", { class: "body" }, el("pre", null, out.text))]
      : [body(n.body)]),
  ));
}

/** @param {HTMLElement} view @param {Entry} e */
export async function renderNote(view, e) {
  if (e.kind !== "note") return;
  showLoading(view, "Reading the Workspace");
  const l = await loadList();
  if (!l.initialized) {
    view.replaceChildren(el("div", { class: "state" },
      el("h3", null, "No Workspace on this computer yet"),
      el("p", null, prose("Create one with `contexere workspace init`, then check again. Your instructions, skills and memory become notes you can read here.")),
    ));
    return;
  }
  if (!e.name) {
    view.replaceChildren(el("div", { class: "state" }, el("h3", null, "Pick a note in the file list")));
    return;
  }
  const n = await loadNote(e.name);
  // The tab moved on while the note was read: this box is no longer on the page.
  if (!view.isConnected) return;
  lastNote = n.name;
  pruneViews();
  if (!views.has(n.name)) views.set(n.name, new Set());
  /** @type {Set<HTMLElement>} */ (views.get(n.name)).add(view);
  draw(view, n);
  // Opening a note from the tree redraws the tree, so focus moves to the note's title.
  if (!view.closest("[hidden]") && (document.activeElement === document.body || !document.activeElement)) {
    /** @type {HTMLElement | null} */ (view.querySelector("[data-title]"))?.focus();
  }
}

/** The Show as choice in the view header. @param {Entry} e */
export function noteActions(e) {
  if (e.kind !== "note" || !e.name) return [];
  const name = e.name;
  const select = /** @type {HTMLSelectElement} */ (el("select", { id: "showas" }, el("option", null, "Source")));
  loadNote(name).then((n) => {
    select.replaceChildren(...["Source", ...n.agents.map((a) => a.name)].map((a) => el("option", null, a)));
    select.value = effectiveAgent(n);
  }, () => {});
  // Show as is one choice for the whole window, so every open note follows it.
  select.addEventListener("change", () => {
    agentShown = select.value;
    redrawAll();
  });
  const status = el("span", { class: "muted edit-status", role: "status" });
  const edit = el("button", { type: "button", class: "quiet", "data-edit": "" }, "Open in editor");
  edit.addEventListener("click", async () => {
    try {
      const file = await openNote(name);
      if (file) status.textContent = `Opened ${file} in your editor.`;
      else status.textContent = `In the app this opens ${(await loadNote(name)).file} in your editor.`;
    } catch (err) {
      status.textContent = `Could not open it: ${err instanceof Error ? err.message : String(err)}`;
    }
  });
  return [el("label", { class: "showas" }, el("span", null, "Show as"), select), edit, status];
}

/** What the Workspace button in the ribbon opens: the last note read, or the first one. */
export async function workspaceEntry() {
  const l = await loadList().catch(() => null);
  const first = l?.sections.find((s) => s.notes.length)?.notes[0]?.name ?? "";
  return /** @type {Entry} */ ({ kind: "note", name: lastNote || first });
}

// ---- Search ---------------------------------------------------------------

let searching = 0;

/**
 * Every note whose name or text holds the query, with the words around the first match.
 * @param {HTMLElement} results
 * @param {string} query
 */
export async function renderSearch(results, query) {
  const mine = ++searching;
  const q = query.toLowerCase();
  if (!q) {
    results.replaceChildren(el("p", { class: "pane-msg muted" }, "Search looks in note names and text."));
    return;
  }
  let all;
  try {
    const l = await loadList();
    all = await Promise.all(l.sections.flatMap((s) => s.notes.map((n) => loadNote(n.name))));
  } catch {
    if (mine === searching) results.replaceChildren(el("p", { class: "pane-msg muted" }, "Search needs the Workspace, which could not be read."));
    return;
  }
  // A slower answer for an older query never replaces a newer one.
  if (mine !== searching) return;
  const hits = all.filter((n) => n.name.toLowerCase().includes(q) || n.body.toLowerCase().includes(q));
  if (!hits.length) {
    results.replaceChildren(el("p", { class: "pane-msg muted", role: "status" }, `Nothing matches “${query}”.`));
    return;
  }
  results.replaceChildren(
    el("p", { class: "pane-msg muted", role: "status" }, `${hits.length} ${hits.length === 1 ? "note" : "notes"}`),
    el("ul", { class: "hits" }, ...hits.map((n) => {
      const text = n.body.replace(/\s+/g, " ");
      const at = text.toLowerCase().indexOf(q);
      const from = Math.max(0, at - 40);
      const snip = at < 0 ? text.slice(0, 90) : text.slice(from, at + q.length + 50);
      const i = at < 0 ? -1 : at - from;
      const shown = i < 0 ? [snip] : [snip.slice(0, i), el("mark", null, snip.slice(i, i + q.length)), snip.slice(i + q.length)];
      return el("li", null, opener(el("button", { type: "button", class: "hit", "data-go": n.name },
        el("span", { class: "hit-name" }, n.name), el("span", { class: "hit-snip" }, ...shown)), n.name));
    })),
  );
}

// ---- Links and agents sidebar ----------------------------------------------

/** @param {string[]} names @param {string} empty */
function sideList(names, empty) {
  if (!names.length) return el("p", { class: "pane-msg muted" }, empty);
  return el("ul", { class: "side-list" }, ...names.map((name) => el("li", null,
    exists(name)
      ? opener(el("button", { type: "button", class: "side-link", "data-go": name }, name), name)
      : el("span", { class: "muted" }, `${name} (no note yet)`))));
}

let rightAsked = 0;

/**
 * @param {HTMLElement} pane
 * @param {Entry} e
 * @param {"from" | "to" | "agents"} which
 */
export function renderRightPane(pane, e, which) {
  // Only the latest request may fill the pane; a slower one for an earlier note is dropped.
  const mine = ++rightAsked;
  if (e.kind !== "note" || !e.name) { pane.replaceChildren(); return; }
  loadNote(e.name).then((n) => {
    if (mine !== rightAsked) return;
    if (which === "from") { pane.replaceChildren(sideList(n.links_in, "Nothing links here yet.")); return; }
    if (which === "to") { pane.replaceChildren(sideList(n.links_out, "This note links to no other note.")); return; }
    // "used" means the agent's next action drew on what it read, which is how memory reads are judged worth keeping.
    const reads = n.reads ?? [];
    const used = reads.filter((r) => r.used).length;
    pane.replaceChildren(
      el("p", { class: "pane-msg muted" }, "An agent asks for this note with this call and gets the Source text."),
      cmdBox(`contexere_workspace_get {"name": "${n.name}"}`),
      ...(reads.length
        ? [
          el("ul", { class: "side-reads" }, ...reads.map((r) => el("li", null,
            el("span", { class: "when" }, new Date(r.at * 1000).toLocaleString("en-US", { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" })),
            el("span", null, el("strong", null, r.agent.name), el("span", { class: "muted" }, ` on ${r.machine}`)),
            el("code", { class: "whole" }, r.via),
            statusPill(r.used ? "ok" : "neutral", r.used ? "used in the next step" : "not used")))),
          el("p", { class: "pane-msg muted" }, `${used} of ${reads.length} reads led to an action in the last 7 days.`),
        ]
        : [el("p", { class: "pane-msg muted" }, "No agent has read this note in the last 7 days.")]),
    );
  }, () => { if (mine === rightAsked) pane.replaceChildren(el("p", { class: "pane-msg muted" }, "This note could not be read.")); });
}

// ---- Status bar -------------------------------------------------------------

/** Words in a note's text, leaving out fenced code. @param {string} text */
const words = (text) => text.replace(/```[\s\S]*?```/g, " ").split(/\s+/).filter(Boolean).length;

/** @param {number} at */
const when = (at) => new Date(at * 1000).toLocaleString("en-US", { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });

/**
 * Counts for the open note, the machines, and the sync state, as Obsidian's bottom right.
 * @param {Entry | null} e
 * @returns {Node[]}
 */
export function statusItems(e) {
  /** @type {Node[]} */
  const items = [el("span", { class: "st-gap" })];
  const n = e?.kind === "note" ? ready.get(e.name) : undefined;
  if (n) {
    const b = n.links_in.length;
    const w = words(n.body);
    items.push(el("span", { class: "st wide" }, `${b} ${b === 1 ? "backlink" : "backlinks"}`), el("span", { class: "st wide" }, `${w} ${w === 1 ? "word" : "words"}`));
  }
  if (!sync) return items.length > 1 ? items : [];
  const list = sync.machines.map((m) => `${m.name}${m.here ? " (this one)" : ""}, seen ${when(m.last_seen)}`).join("; ");
  items.push(el("span", { class: "st wide", title: list, "aria-label": `${sync.machines.length} machines: ${list}` }, `${sync.machines.length} machines`));
  const dot = () => el("span", { class: "dot", "aria-hidden": "true" });
  if (sync.state === "conflict" && sync.conflicts.length) {
    const c = sync.conflicts.length;
    items.push(opener(el("button", { type: "button", class: "st warn", "data-go": sync.conflicts[0] },
      dot(), `${c} ${c === 1 ? "note" : "notes"} changed on two machines`), sync.conflicts[0]));
  } else if (sync.state === "never") {
    items.push(el("span", { class: "st warn" }, dot(), "Not synced yet"));
  } else {
    items.push(el("span", { class: "st" }, dot(), sync.last_sync ? `Synced ${when(sync.last_sync)}` : "Synced"));
  }
  return items;
}

/** Every note name for the quick switcher, with its folder. */
export async function switcherNotes() {
  const l = await loadList();
  return l.sections.flatMap((s) => s.notes.map((n) => ({ name: n.name, hint: s.id })));
}

/** @param {Entry} e */
export function noteCrumb(e) {
  if (e.kind !== "note" || !e.name) return "Workspace";
  const s = sectionOf(e.name);
  return s ? `${s.id} / ${e.name}` : e.name;
}
