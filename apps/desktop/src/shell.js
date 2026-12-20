// @ts-check
// The window's frame, laid out like Obsidian's desktop app: a ribbon of screens, a
// file list on the left, open tabs with their own back and forward history, links
// and agents on the right, and a status bar. Screens plug in with registerScreen.
import { el, showError } from "./ui.js";

/** @typedef {{kind: "screen", screen: "agents" | "savings" | "activity"} | {kind: "note", name: string} | {kind: "vault", key: string | null}} Entry */
/**
 * @typedef {object} Screen
 * @property {(view: HTMLElement, e: Entry) => Promise<void>} render
 * @property {(e: Entry) => string} label
 * @property {(e: Entry) => string} crumb
 * @property {(e: Entry) => Node[]} [actions]
 * @property {() => Entry | Promise<Entry>} [entry] what its ribbon button opens, when that is not the screen itself
 */
/** @typedef {{entry: Entry, back: Entry[], fwd: Entry[], view: HTMLElement, shown: string | null}} Tab */

const $ = (/** @type {string} */ id) => /** @type {HTMLElement} */ (document.getElementById(id));
const phone = window.matchMedia("(max-width: 760px)");

/** @type {Map<string, Screen>} */
const screens = new Map();
const keyOf = (/** @type {Entry} */ e) => (e.kind === "screen" ? e.screen : e.kind);
const idOf = (/** @type {Entry} */ e) => JSON.stringify(e);
const same = (/** @type {Entry} */ a, /** @type {Entry} */ b) => idOf(a) === idOf(b);

const S = {
  /** @type {Tab[]} */ tabs: [],
  active: -1,
  left: true,
  right: true,
  /** @type {"left" | "right" | null} */ drawer: null,
  /** @type {"files" | "search"} */ lpane: "files",
  /** @type {"from" | "to" | "agents"} */ rpane: "from",
};

/** @type {((pane: HTMLElement, e: Entry | null) => void) | null} */
let leftRender = null;
/** @type {((pane: HTMLElement, e: Entry, which: "from" | "to" | "agents") => void) | null} */
let rightRender = null;
/** @type {((results: HTMLElement, query: string) => void) | null} */
let searchRender = null;
/** @type {(() => Promise<{name: string, hint: string}[]>) | null} */
let switcherSource = null;
/** @type {(e: Entry | null) => Node[]} */
let statusItems = () => [];
/** @type {(() => void)[]} */
const reloaders = [];

/** Runs before every Check again, so a screen can drop what it read. @param {() => void} cb */
export function onReload(cb) { reloaders.push(cb); }

/** @param {string} kind @param {Screen} s */
export function registerScreen(kind, s) {
  screens.set(kind, s);
  const b = document.querySelector(`.ribbon [data-screen="${kind}"]`);
  if (b) /** @type {HTMLElement} */ (b).hidden = false;
}

/** @param {(pane: HTMLElement, e: Entry | null) => void} render */
export function setLeft(render) { leftRender = render; }
/** @param {(pane: HTMLElement, e: Entry, which: "from" | "to" | "agents") => void} render */
export function setRight(render) { rightRender = render; }
/** Gives the left sidebar a Search tab. @param {(results: HTMLElement, query: string) => void} render */
export function setSearch(render) {
  searchRender = render;
  $("lt-search").hidden = false;
  render($("search-results"), "");
}
/** Gives the quick switcher (Ctrl or Cmd + O) its notes. @param {() => Promise<{name: string, hint: string}[]>} source */
export function setSwitcher(source) {
  switcherSource = source;
  /** @type {HTMLElement} */ (document.querySelector("[data-switcher]")).hidden = false;
}
/** @param {(e: Entry | null) => Node[]} items */
export function setStatus(items) { statusItems = items; }
/** Draws the status bar again, for data that arrives after the rest. */
export function refreshStatus() { renderStatus(); }

const current = () => S.tabs[S.active]?.entry ?? null;

/** Re-rendering replaces buttons, so focus goes back to the one that matches. @param {string} selector */
export function refocus(selector) {
  /** @type {HTMLElement | null} */ (document.querySelector(selector))?.focus();
}

/**
 * Opens an entry. It replaces the open tab, as a click does in Obsidian; newTab opens
 * a new one. An entry already open in a tab is switched to, and there is one Vault tab.
 * @param {Entry} e
 * @param {{newTab?: boolean}} [opts]
 */
export function go(e, { newTab = false } = {}) {
  const open = S.tabs.findIndex((t) => same(t.entry, e) || (e.kind === "vault" && t.entry.kind === "vault"));
  // There is one Vault tab, so Ctrl or Cmd switches to it instead of opening another.
  if (open >= 0 && (!newTab || e.kind === "vault")) S.active = open;
  else if (newTab || S.active < 0) {
    S.tabs.push({ entry: e, back: [], fwd: [], view: el("div", { class: "tabview", hidden: "" }), shown: null });
    S.active = S.tabs.length - 1;
  }
  const t = S.tabs[S.active];
  if (!same(t.entry, e)) { t.back.push(t.entry); t.fwd = []; t.entry = e; }
  S.drawer = null;
  render();
}

/** @param {-1 | 1} dir */
function step(dir) {
  const t = S.tabs[S.active];
  const from = dir < 0 ? t.back : t.fwd;
  const to = dir < 0 ? t.fwd : t.back;
  const e = from.pop();
  if (!e) return;
  to.push(t.entry);
  t.entry = e;
  render();
  // Stay on the button while there is more history; at its end the button is disabled.
  refocus(dir < 0 ? "[data-back]:not(:disabled)" : "[data-fwd]:not(:disabled)");
  if (document.activeElement === document.body) refocus("#view");
}

/** @param {number} i */
function closeTab(i) {
  S.tabs[i].view.remove();
  S.tabs.splice(i, 1);
  if (i < S.active || S.active >= S.tabs.length) S.active--;
  if (S.active < 0 && S.tabs.length) S.active = 0;
  render();
  refocus(S.tabs.length ? `[data-tab-i="${S.active}"]` : "#view");
}

/** Everything on screen is read again: every tab renders afresh when it is next shown. */
export function reload() {
  for (const cb of reloaders) cb();
  for (const t of S.tabs) t.shown = null;
  // An open search answers again from what was just read, not from the old notes.
  if (searchRender) searchRender($("search-results"), /** @type {HTMLInputElement} */ ($("search")).value.trim());
  render();
}

/** @param {"left" | "right"} side */
function toggleSide(side) {
  if (phone.matches) {
    S.drawer = S.drawer === side ? null : side;
    render();
    if (S.drawer) refocus(`#${side} button, #${side} input`);
  } else {
    S[side] = !S[side];
    render();
  }
}

function closeDrawer() {
  const side = S.drawer;
  if (!side) return;
  S.drawer = null;
  render();
  refocus(`[data-toggle="${side}"]`);
}

function renderTabs() {
  $("tabs").replaceChildren(...S.tabs.map((t, i) => {
    const s = screens.get(keyOf(t.entry));
    const label = s ? s.label(t.entry) : "";
    const go = el("button", { type: "button", class: "otab-go", "data-tab-i": String(i) }, label);
    if (i === S.active) go.setAttribute("aria-current", "page");
    return el("li", { class: i === S.active ? "otab on" : "otab" },
      go,
      el("button", { type: "button", class: "otab-x", "data-close-tab": String(i), "aria-label": `Close ${label}` }, "×"),
    );
  }));
  // The tab bar scrolls on its own; keep the open tab in view.
  $("tabs").querySelector(".otab.on")?.scrollIntoView({ block: "nearest", inline: "nearest" });
}

function renderHead() {
  const t = S.tabs[S.active];
  const head = $("viewhead");
  if (!t) { head.replaceChildren(); return; }
  const s = /** @type {Screen} */ (screens.get(keyOf(t.entry)));
  const back = el("button", { type: "button", class: "mini icon", "data-back": "", "aria-label": "Back" }, "‹");
  const fwd = el("button", { type: "button", class: "mini icon", "data-fwd": "", "aria-label": "Forward" }, "›");
  /** @type {HTMLButtonElement} */ (back).disabled = !t.back.length;
  /** @type {HTMLButtonElement} */ (fwd).disabled = !t.fwd.length;
  head.replaceChildren(
    el("div", { class: "nav" }, back, fwd),
    el("p", { class: "crumb" }, s.crumb(t.entry)),
    el("div", { class: "actions" }, ...(s.actions ? s.actions(t.entry) : [])),
  );
}

function renderViews() {
  const view = $("view");
  S.tabs.forEach((t, i) => {
    if (t.view.parentNode !== view) view.append(t.view);
    t.view.hidden = i !== S.active;
  });
  const t = S.tabs[S.active];
  if (!t || t.shown === idOf(t.entry)) return;
  const id = idOf(t.entry);
  t.shown = id;
  const s = /** @type {Screen} */ (screens.get(keyOf(t.entry)));
  // Each render draws into a fresh box. If the tab moves on before a slow read
  // returns, the late result lands in a box no longer on the page.
  const box = el("div");
  t.view.replaceChildren(box);
  s.render(box, t.entry).catch((err) => {
    // A failed read is tried again the next time the tab is shown.
    if (t.shown === id) t.shown = null;
    if (box.isConnected) showError(box, err);
  });
}

function renderSides() {
  const e = current();
  const left = $("pane-left");
  if (leftRender) leftRender(left, e);
  else if (!left.childNodes.length) left.append(el("p", { class: "pane-msg muted" }, "Workspace notes show up here."));
  const note = e?.kind === "note";
  if (note && rightRender && e) rightRender($("pane-right"), e, S.rpane);
}

function renderPaneTabs() {
  // Only the selected tab of each group is in the Tab order; arrows reach the others.
  for (const b of /** @type {NodeListOf<HTMLElement>} */ (document.querySelectorAll("[data-lpane]"))) {
    const on = b.dataset.lpane === S.lpane;
    b.setAttribute("aria-selected", String(on));
    b.tabIndex = on ? 0 : -1;
    $(/** @type {string} */ (b.getAttribute("aria-controls"))).hidden = !on;
  }
  for (const b of /** @type {NodeListOf<HTMLElement>} */ (document.querySelectorAll("[data-rpane]"))) {
    const on = b.dataset.rpane === S.rpane;
    b.setAttribute("aria-selected", String(on));
    b.tabIndex = on ? 0 : -1;
  }
  $("pane-right").setAttribute("aria-labelledby", `rt-${S.rpane}`);
}

/** Opens the file list on its Search tab and puts the cursor in the field. */
function openSearch() {
  if (!searchRender) return;
  S.lpane = "search";
  if (phone.matches) S.drawer = "left"; else S.left = true;
  render();
  $("search").focus();
}

// ---- Quick switcher --------------------------------------------------------

const sw = /** @type {HTMLDialogElement} */ ($("switcher"));
const swInput = /** @type {HTMLInputElement} */ ($("switcher-input"));
/** @type {{name: string, hint: string}[]} */
let swAll = [];
let swPick = 0;

const swHits = () => {
  const q = swInput.value.trim().toLowerCase();
  return swAll.filter((n) => !q || n.name.toLowerCase().includes(q)).slice(0, 8);
};

function drawSwitcher() {
  const hits = swHits();
  swPick = Math.min(swPick, Math.max(0, hits.length - 1));
  $("switcher-list").replaceChildren(...(hits.length
    ? hits.map((n, i) => {
      const li = el("li", { role: "option", id: `sw-${i}`, "aria-selected": String(i === swPick), "data-name": n.name },
        el("span", null, n.name), el("span", { class: "muted" }, n.hint));
      li.addEventListener("click", (ev) => { sw.close(); go({ kind: "note", name: n.name }, { newTab: ev.metaKey || ev.ctrlKey }); });
      return li;
    })
    : [el("li", { class: "muted sw-none" }, "No note with that name.")]));
  if (hits.length) swInput.setAttribute("aria-activedescendant", `sw-${swPick}`);
  else swInput.removeAttribute("aria-activedescendant");
}

async function openSwitcher() {
  if (!switcherSource || sw.open) return;
  swInput.value = "";
  swPick = 0;
  swAll = [];
  drawSwitcher();
  sw.showModal();
  swInput.focus();
  swAll = await switcherSource().catch(() => []);
  drawSwitcher();
}

swInput.addEventListener("input", () => { swPick = 0; drawSwitcher(); });
swInput.addEventListener("keydown", (ev) => {
  const hits = swHits();
  if (ev.key === "ArrowDown") { ev.preventDefault(); swPick = Math.min(swPick + 1, hits.length - 1); drawSwitcher(); }
  else if (ev.key === "ArrowUp") { ev.preventDefault(); swPick = Math.max(swPick - 1, 0); drawSwitcher(); }
  else if (ev.key === "Enter" && hits[swPick]) {
    ev.preventDefault();
    sw.close();
    go({ kind: "note", name: hits[swPick].name }, { newTab: ev.metaKey || ev.ctrlKey });
  }
});
// A click on the backdrop closes it, as Escape does.
sw.addEventListener("click", (ev) => { if (ev.target === sw) sw.close(); });
sw.querySelector("[data-switcher-close]")?.addEventListener("click", () => sw.close());
$("search").addEventListener("input", (ev) => {
  if (searchRender) searchRender($("search-results"), /** @type {HTMLInputElement} */ (ev.target).value.trim());
});

function renderStatus() {
  const items = statusItems(current());
  $("status").replaceChildren(...items);
  $("status").hidden = !items.length;
}

function render() {
  const shell = $("shell");
  const e = current();
  // The links and agents sidebar opens only for a note, and only once something fills it.
  const noteOpen = e?.kind === "note" && !!rightRender;
  shell.classList.toggle("no-left", !S.left);
  // The links and agents sidebar only has something to say about a note.
  shell.classList.toggle("no-right", !noteOpen || !S.right);
  shell.dataset.drawer = S.drawer ?? "";
  $("scrim").hidden = !S.drawer;
  // A closed drawer sits off screen; keep it out of the Tab order and the screen reader too.
  $("left").inert = phone.matches && S.drawer !== "left";
  $("right").inert = phone.matches && S.drawer !== "right";
  const lt = /** @type {HTMLButtonElement} */ (document.querySelector('[data-toggle="left"]'));
  const rt = /** @type {HTMLButtonElement} */ (document.querySelector('[data-toggle="right"]'));
  lt.setAttribute("aria-expanded", String(phone.matches ? S.drawer === "left" : S.left));
  rt.setAttribute("aria-expanded", String(phone.matches ? S.drawer === "right" : noteOpen && S.right));
  rt.disabled = !noteOpen;
  const on = e ? keyOf(e) : "";
  for (const b of document.querySelectorAll(".ribbon [data-screen]")) {
    b.setAttribute("aria-pressed", String(/** @type {HTMLElement} */ (b).dataset.screen === on));
  }
  renderTabs();
  renderHead();
  renderViews();
  renderPaneTabs();
  renderSides();
  renderStatus();
}

document.addEventListener("click", (ev) => {
  const b = /** @type {HTMLElement | null} */ (/** @type {HTMLElement} */ (ev.target).closest("button"));
  if (!b) return;
  const d = b.dataset;
  const newTab = ev.metaKey || ev.ctrlKey;
  if (d.screen) {
    const s = screens.get(d.screen);
    Promise.resolve(s?.entry ? s.entry() : /** @type {Entry} */ ({ kind: "screen", screen: /** @type {any} */ (d.screen) }))
      .then((e) => go(e, { newTab }));
  }
  else if (d.tabI !== undefined) { S.active = Number(d.tabI); render(); refocus(`[data-tab-i="${S.active}"]`); }
  else if (d.closeTab !== undefined) closeTab(Number(d.closeTab));
  else if (d.toggle) toggleSide(/** @type {"left" | "right"} */ (d.toggle));
  else if (d.lpane) {
    if (d.lpane === "search") openSearch();
    else { S.lpane = "files"; render(); refocus('[data-lpane="files"]'); }
  }
  else if (d.rpane) { S.rpane = /** @type {"from" | "to" | "agents"} */ (d.rpane); render(); refocus(`[data-rpane="${d.rpane}"]`); }
  else if (b.hasAttribute("data-switcher")) openSwitcher();
  else if (b.id === "scrim") closeDrawer();
  else if (b.id === "refresh") reload();
  else if (b.hasAttribute("data-back")) step(-1);
  else if (b.hasAttribute("data-fwd")) step(1);
});

document.addEventListener("keydown", (ev) => {
  const mod = ev.metaKey || ev.ctrlKey;
  if (mod && !ev.shiftKey && ev.key.toLowerCase() === "o") { ev.preventDefault(); openSwitcher(); }
  else if (mod && ev.shiftKey && ev.key.toLowerCase() === "f") { ev.preventDefault(); openSearch(); }
  else if (ev.key === "Escape" && S.drawer && !document.querySelector("dialog[open]")) closeDrawer();
});

// Sidebar tabs: Left and Right (Home, End) move along the group and select as they go.
for (const group of /** @type {NodeListOf<HTMLElement>} */ (document.querySelectorAll(".pane-tabs"))) {
  group.addEventListener("keydown", (ev) => {
    const tabs = /** @type {HTMLElement[]} */ ([...group.querySelectorAll('[role="tab"]:not([hidden])')]);
    const i = tabs.indexOf(/** @type {HTMLElement} */ (document.activeElement));
    if (i < 0) return;
    const next =
      ev.key === "ArrowRight" ? tabs[(i + 1) % tabs.length]
      : ev.key === "ArrowLeft" ? tabs[(i - 1 + tabs.length) % tabs.length]
      : ev.key === "Home" ? tabs[0]
      : ev.key === "End" ? tabs[tabs.length - 1]
      : null;
    if (!next) return;
    ev.preventDefault();
    if (next.dataset.lpane) S.lpane = /** @type {"files" | "search"} */ (next.dataset.lpane);
    if (next.dataset.rpane) S.rpane = /** @type {"from" | "to" | "agents"} */ (next.dataset.rpane);
    render();
    next.focus();
  });
}

// Arrow keys move along the ribbon, as well as Tab.
$("ribbon").addEventListener("keydown", (ev) => {
  const keys = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 };
  const step = /** @type {Record<string, number>} */ (keys)[ev.key];
  if (!step) return;
  const buttons = /** @type {HTMLElement[]} */ ([...$("ribbon").querySelectorAll("button")]).filter((b) => b.getClientRects().length); // CSS hides Find on a phone
  const i = buttons.indexOf(/** @type {HTMLElement} */ (document.activeElement));
  if (i < 0) return;
  ev.preventDefault();
  buttons[(i + step + buttons.length) % buttons.length].focus();
});

phone.addEventListener("change", () => { S.drawer = null; render(); });
