// @ts-check
// Workspace: the notes every agent gets, as a file tree and a reading view. Read only;
// changes happen in an editor or a terminal.
import { workspaceList, workspaceShow, DataError } from "../data.js";
import { el, prose, showLoading } from "../ui.js";
import { parseMarkdown } from "../markdown.js";
import { go, refocus, onReload } from "../shell.js";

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
/** The view each note was last drawn in, so Show as can redraw it. @type {Map<string, HTMLElement>} */
const views = new Map();

onReload(() => { listP = null; list = null; notes.clear(); });

/** @returns {Promise<WorkspaceList>} */
export function loadList() {
  if (!listP) {
    listP = workspaceList();
    listP.then((l) => { list = l; }, () => {});
  }
  return listP;
}

/** @param {string} name */
export function loadNote(name) {
  let p = notes.get(name);
  if (!p) { p = workspaceShow(name); notes.set(name, p); }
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

/** The agent Show as can keep for this note: the one picked, if the note is sent to it. @param {Note} n */
function effectiveAgent(n) {
  if (agentShown !== "Source" && !n.agents.some((a) => a.name === agentShown)) agentShown = "Source";
  return agentShown;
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
  loadList().then((l) => drawTree(pane, l, current), (err) => {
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
      const folder = el("button", { type: "button", class: "folder", "data-folder": s.id, "aria-expanded": String(open) },
        el("span", { class: "chev", "aria-hidden": "true" }, open ? "▾" : "▸"), s.id);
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
        el("span", { class: "mono" }, k.name), " ",
        el("span", { class: k.unlocked ? "lock ok" : "lock no" }, k.unlocked ? "unlocked here" : "locked here"),
      ])),
      row("file", el("code", { class: "whole" }, n.file)),
    ),
  );
  const out = agent === "Source" ? null : n.outputs.find((o) => o.agent.name === agent);
  view.replaceChildren(el("div", { class: "reading" },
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
  lastNote = n.name;
  views.set(n.name, view);
  draw(view, n);
  // Opening a note from the tree redraws the tree, so focus moves to the note's title.
  if (!view.hidden && (document.activeElement === document.body || !document.activeElement)) {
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
  select.addEventListener("change", async () => {
    agentShown = select.value;
    const view = views.get(name);
    if (view) draw(view, await loadNote(name));
  });
  return [el("label", { class: "showas" }, el("span", null, "Show as"), select)];
}

/** What the Workspace button in the ribbon opens: the last note read, or the first one. */
export async function workspaceEntry() {
  const l = await loadList().catch(() => null);
  const first = l?.sections.find((s) => s.notes.length)?.notes[0]?.name ?? "";
  return /** @type {Entry} */ ({ kind: "note", name: lastNote || first });
}

/** @param {Entry} e */
export function noteCrumb(e) {
  if (e.kind !== "note" || !e.name) return "Workspace";
  const s = sectionOf(e.name);
  return s ? `${s.id} / ${e.name}` : e.name;
}
