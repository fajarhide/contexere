// @ts-check
// Agents: which agents on this computer run Contexere, and what to do about the rest.
import { doctor } from "../data.js";
import {
  el, prose, showLoading, pageHead, metric, statusPill, cmdBox, extractCommands,
} from "../ui.js";

/** What each tier lets Contexere do, in a sentence a user can act on. */
const TIER = {
  Full: "Shortens command output before the agent reads it",
  "Handoff-first": "Shortens output when the agent runs commands through Contexere",
};
const TIER_SHORT = {
  Full: "Full",
  "Handoff-first": "Handoff",
};
const tierText = (/** @type {string} */ t) =>
  /** @type {Record<string, string>} */ (TIER)[t] ?? "Memory and search through MCP";
const tierShort = (/** @type {string} */ t) =>
  /** @type {Record<string, string>} */ (TIER_SHORT)[t] ?? "MCP";

/** @param {HTMLElement} panel */
export async function renderAgents(panel) {
  showLoading(panel, "Checking your agents");
  const d = await doctor();
  const here = d.agents.filter((a) => a.present);
  const working = here.filter((a) => a.ok);
  const attention = here.filter((a) => !a.ok);
  const away = d.agents.filter((a) => !a.present);

  if (here.length === 0) {
    panel.replaceChildren(
      pageHead("Agents"),
      el("div", { class: "state" },
        el("h3", null, "No agent on this computer uses Contexere yet"),
        el("p", null, prose("Install an agent such as Claude Code or Codex, then run the setup command below.")),
        cmdBox("contexere init"),
      ),
    );
    return;
  }

  const lead = el("p", { class: "lead" });
  lead.append(el("strong", null, `${working.length} of ${here.length}`), " agents here run Contexere.");
  const sub = attention.length
    ? el("p", { class: "muted figure-note" },
        `${attention.length === 1 ? "One needs" : `${attention.length} need`} a look before ${attention.length === 1 ? "it" : "they"} can.`)
    : el("p", { class: "muted figure-note" }, "Every installed agent is connected and ready.");

  const healthBar = el("div", {
    class: "health-bar",
    role: "img",
    "aria-label": `${working.length} working, ${attention.length} need a look`,
  });
  if (working.length) {
    const seg = el("span", { class: "seg-ok" });
    seg.style.flexGrow = String(working.length);
    healthBar.append(seg);
  }
  if (attention.length) {
    const seg = el("span", { class: "seg-warn" });
    seg.style.flexGrow = String(attention.length);
    healthBar.append(seg);
  }

  const hero = el("section", { class: attention.length ? "hero-card has-warn" : "hero-card" },
    el("div", { class: "hero-top" },
      el("div", null, lead, sub),
      statusPill(attention.length ? "warn" : "ok", attention.length ? `${attention.length} need setup` : "All ready"),
    ),
    healthBar,
    el("div", { class: "hero-metrics" },
      metric(String(working.length), "Working", "accent"),
      metric(String(attention.length), "Need a look", attention.length ? "warn" : ""),
      metric(String(away.length), "Not installed"),
    ),
  );

  /** @type {Node[]} */
  const nodes = [pageHead("Agents"), hero];

  if (attention.length) {
    nodes.push(
      el("h2", null, "Needs a look"),
      el("div", { class: "attention" },
        ...attention.map((a) => {
          const cmds = extractCommands(a.warnings);
          return el("article", { class: "card" },
            el("div", { class: "card-head" },
              el("h3", null, a.name),
              statusPill("warn", tierShort(a.tier)),
            ),
            el("p", { class: "muted" }, tierText(a.tier)),
            el("ul", null, ...a.warnings.map((w) => el("li", null, prose(w)))),
            cmds.length > 0 && el("div", { class: "cmd-list" }, ...cmds.map((c) => cmdBox(c))),
          );
        }),
      ),
    );
  }

  if (working.length) {
    nodes.push(
      el("h2", null, "Working"),
      el("ul", { class: "rows" },
        ...working.map((a) =>
          el("li", null,
            el("div", { class: "row-main" },
              el("span", { class: "name" }, a.name),
              el("span", { class: "row-sub" }, tierText(a.tier)),
            ),
            el("div", { class: "row-side" },
              statusPill("neutral", tierShort(a.tier)),
              statusPill("ok", "Ready"),
            ),
          ),
        ),
      ),
    );
  }

  if (away.length) {
    nodes.push(
      el("details", { class: "away-box" },
        el("summary", null, `Not on this computer (${away.length})`),
        el("ul", { class: "chip-grid" }, ...away.map((a) => el("li", null, a.name))),
        el("p", { class: "muted" }, "Install any of these, then run the command below to connect it."),
        cmdBox("contexere init"),
      ),
    );
  }

  panel.replaceChildren(...nodes);
}
