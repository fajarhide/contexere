// @ts-check
// Vault: the keys agents use, by name only. There is no value anywhere on this
// screen: it reads named fields of each key and nothing else, so a field the CLI
// should never print still never reaches the page. No reveal, no copy.
import { vaultList } from "../data.js";
import {
  el, prose, showLoading, pageHead, metric, statusPill, cmdBox,
} from "../ui.js";
import { go, onReload } from "../shell.js";

/** @typedef {import("../data.js").VaultList} VaultList */
/** @typedef {import("../data.js").Key} Key */
/** @typedef {import("../shell.js").Entry} Entry */

/** @type {Promise<VaultList> | null} */
let vaultP = null;
/** The key the All keys button came from, to put focus back on it. */
let returnTo = "";

onReload(() => { vaultP = null; });

const load = () => (vaultP ??= vaultList());

/** @param {number} at */
const day = (at) => new Date(at * 1000).toLocaleDateString("en-US", { month: "short", day: "numeric" });
/** @param {number} at */
const when = (at) => new Date(at * 1000).toLocaleString("en-US", { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });
/** @param {number} at */
const daysAgo = (at) => {
  const d = Math.max(0, Math.round((Date.now() / 1000 - at) / 86400));
  return d === 0 ? "today" : d === 1 ? "1 day ago" : `${d} days ago`;
};
/** @param {"run" | "mcp"} how */
const through = (how) => (how === "run" ? prose("`contexere run`") : "the MCP launcher");

/** @param {string} name @param {string} [cls] */
function keyButton(name, cls = "wl mono") {
  const b = el("button", { type: "button", class: cls, "data-key": name }, name);
  b.addEventListener("click", (ev) => go({ kind: "vault", key: name }, { newTab: ev.metaKey || ev.ctrlKey }));
  return b;
}

/** @param {string} name */
function noteButton(name) {
  const b = el("button", { type: "button", class: "wl", "data-go": name }, name);
  b.addEventListener("click", (ev) => go({ kind: "note", name }, { newTab: ev.metaKey || ev.ctrlKey }));
  return b;
}

/** What deserves a look, worst first: a key an agent already saw, then keys nothing uses. @param {Key[]} keys */
function attention(keys) {
  /** @type {HTMLElement[]} */
  const out = [];
  for (const k of keys) {
    for (const s of k.seen) {
      out.push(el("div", { class: "card warn-card" },
        el("div", { class: "card-head" },
          el("h3", null, el("span", { class: "mono" }, k.name), " reached an agent before"),
          statusPill("warn", "Rotate key"),
        ),
        el("p", { class: "muted" }, `${s.agent.name}, ${s.sessions} ${s.sessions === 1 ? "session" : "sessions"} on ${day(s.at)}: ${s.how}. Found by `, el("code", { class: "whole" }, "contexere scan"), "."),
        el("ul", null,
          el("li", null, "Rotate it at the provider. Contexere does not rotate keys for you."),
          el("li", null, "Then store the new one with the command below.")),
        cmdBox(`contexere vault set ${k.name}`),
      ));
    }
  }
  for (const k of keys) {
    if (!k.used_by.length && k.uses_7d === 0) {
      out.push(el("div", { class: "card" },
        el("div", { class: "card-head" },
          el("h3", null, el("span", { class: "mono" }, k.name), " is not used by any note"),
          statusPill("neutral", "Unused"),
        ),
        el("p", { class: "muted" },
          k.last_use ? `Last used ${day(k.last_use.at)} on ${k.last_use.machine}. ` : "Never used. ",
          "If nothing needs it, remove it from a terminal."),
        cmdBox(`contexere vault rm ${k.name}`),
      ));
    }
  }
  return out;
}

/** @param {VaultList} v */
function list(v) {
  const g = v.guard;
  const cards = attention(v.keys);
  const exposed = v.keys.filter((k) => k.seen.length > 0).length;
  const unlockedHere = v.keys.filter((k) => !!k.unlocked[v.here]).length;

  const hero = el("section", { class: exposed ? "hero-card has-warn" : "hero-card" },
    el("div", { class: "hero-top" },
      el("div", null,
        el("p", { class: "lead" },
          el("strong", null, `${v.keys.length} ${v.keys.length === 1 ? "key" : "keys"}.`),
          " Agents use them by name and never see a value."),
        el("p", { class: "muted figure-note" },
          `In the last 30 days the guard held back ${g.held_30d} ${g.held_30d === 1 ? "value" : "values"} across ${g.sessions_30d} ${g.sessions_30d === 1 ? "session" : "sessions"}.`,
          g.last_held ? ` Last one: ${day(g.last_held.at)}, ${g.last_held.what}.` : ""),
      ),
      statusPill(exposed ? "warn" : "ok", exposed ? `${exposed} need rotation` : "Names only"),
    ),
    el("div", { class: "hero-metrics" },
      metric(String(unlockedHere), "Unlocked here", "accent"),
      metric(String(g.held_30d), "Held back (30d)"),
      metric(String(g.sessions_30d), "Sessions checked"),
    ),
  );

  return el("div", { class: "reading" },
    pageHead("Vault"),
    hero,
    cards.length > 0 && el("h2", null, "Needs a look"),
    cards.length > 0 && el("div", { class: "attention" }, ...cards),
    el("h2", null, "All keys"),
    el("div", { class: "table-card" },
      el("div", { class: "table-wrap" }, el("table", { class: "keys-table" },
        el("thead", null, el("tr", null,
          el("th", { scope: "col" }, "Name"),
          el("th", { scope: "col" }, "Used by"),
          el("th", { scope: "col" }, "Last used"),
          el("th", { scope: "col" }, "This machine"),
          el("th", { scope: "col", class: "num" }, "Set"))),
        el("tbody", null, ...v.keys.map((k) => {
          const ok = !!k.unlocked[v.here];
          return el("tr", null,
            el("td", null,
              keyButton(k.name),
              k.seen.length > 0 && el("br"),
              k.seen.length > 0 && el("span", { class: "badge" }, "reached an agent")),
            el("td", null, k.used_by.length ? k.used_by.join(", ") : el("span", { class: "muted" }, "nothing")),
            el("td", null, ...(k.last_use
              ? [day(k.last_use.at), el("br"), el("span", { class: "muted" }, k.last_use.agent.name)]
              : [el("span", { class: "muted" }, "Not used yet")])),
            el("td", null, statusPill(ok ? "ok" : "warn", ok ? "unlocked" : "locked")),
            el("td", { class: "num" }, daysAgo(k.set_at)));
        })),
      )),
    ),
    el("p", { class: "muted foot" }, "Add or change a key from a terminal. It asks for the value without echoing it. This window can neither read nor write a value."),
    cmdBox("contexere vault set <name>"),
  );
}

/** @param {VaultList} v @param {Key} k */
function one(v, k) {
  const machines = Object.keys(k.unlocked);
  return el("div", { class: "reading" },
    el("span", { class: "note-eyebrow" }, "Vault key"),
    el("h2", { class: "inline-title mono-title", "data-title": "", tabindex: "-1" }, k.name),
    el("p", { class: "muted" }, `${k.note} Set ${daysAgo(k.set_at)}.`),
    k.seen.length > 0 && el("div", { class: "card warn-card flag" },
      el("div", { class: "card-head" },
        el("h3", null, "Reached an agent before"),
        statusPill("warn", "Rotate key"),
      ),
      ...k.seen.map((s) => el("p", { class: "muted" }, `${s.agent.name}, ${s.sessions} ${s.sessions === 1 ? "session" : "sessions"} on ${day(s.at)}: ${s.how}.`)),
      el("p", null, "Rotate it at the provider, then store the new value below."),
      cmdBox(`contexere vault set ${k.name}`),
    ),
    el("h2", null, "Used by"),
    k.used_by.length
      ? el("ul", { class: "linkrow" }, ...k.used_by.map((n) => el("li", null, noteButton(n))))
      : el("p", { class: "muted" }, "No note refers to this key."),
    el("h2", null, "Where it unlocks"),
    el("ul", { class: "linkrow keyrow" }, ...machines.map((m) => el("li", null,
      el("span", null, m === v.here ? `${m} (this one)` : m),
      statusPill(k.unlocked[m] ? "ok" : "warn", k.unlocked[m] ? "unlocked" : "locked, enter the passphrase there once")))),
    el("h2", null, "Used by agents"),
    el("p", { class: "muted" }, prose("An agent sees this key only as a name, through `contexere_vault_list`, and uses it with `contexere_run`. The value goes into the process, never into the agent's context.")),
    k.uses.length
      ? el("ul", { class: "reads" }, ...k.uses.map((u) => el("li", null,
        el("span", { class: "when" }, when(u.at)),
        el("span", null, el("strong", null, u.agent.name), el("span", { class: "muted" }, ` on ${u.machine}, through `), through(u.how)),
        statusPill("ok", "value stayed out of context"))))
      : el("p", { class: "muted" }, "No agent used this key in the last 7 days."),
    el("p", { class: "muted" }, `${k.uses_7d} ${k.uses_7d === 1 ? "use" : "uses"} in the last 7 days.`),
    el("p", { class: "muted foot" }, "There is no reveal or copy of secret values here on purpose."),
    el("div", { class: "cmd-list" },
      cmdBox(`contexere vault set ${k.name}`),
      cmdBox(`contexere vault rm ${k.name}`),
    ),
  );
}

/** @param {HTMLElement} view @param {Entry} e */
export async function renderVault(view, e) {
  if (e.kind !== "vault") return;
  showLoading(view, "Reading the vault");
  const v = await load();
  if (!v.keys.length) {
    view.replaceChildren(
      pageHead("Vault"),
      el("div", { class: "state" },
        el("h3", null, "No keys yet"),
        el("p", null, "Add one from a terminal. It asks for the value without echoing it, and agents then use the key by name."),
        cmdBox("contexere vault set <name>"),
      ),
    );
    return;
  }
  const k = e.key ? v.keys.find((x) => x.name === e.key) : null;
  if (e.key && !k) {
    view.replaceChildren(el("div", { class: "state" }, el("h3", null, `No key named ${e.key} in this vault`)));
    return;
  }
  view.replaceChildren(k ? one(v, k) : list(v));
  if (!k && returnTo) {
    /** @type {HTMLElement | null} */ (view.querySelector(`[data-key="${CSS.escape(returnTo)}"]`))?.focus();
    returnTo = "";
  } else if (!view.closest("[hidden]") && (document.activeElement === document.body || !document.activeElement)) {
    /** @type {HTMLElement | null} */ (view.querySelector("[data-title]"))?.focus();
  }
}

/** All keys, in the view header of one key. @param {Entry} e */
export function vaultActions(e) {
  if (e.kind !== "vault" || !e.key) return [];
  const from = e.key;
  const b = el("button", { type: "button", class: "quiet", "data-key-back": "" }, "All keys");
  b.addEventListener("click", () => { returnTo = from; go({ kind: "vault", key: null }); });
  return [b];
}

export { keyButton };
