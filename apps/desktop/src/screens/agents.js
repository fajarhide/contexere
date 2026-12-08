// @ts-check
// Agents: which agents on this computer run Contexere, and what to do about the rest.
import { doctor } from "../data.js";
import { el, prose, showLoading } from "../ui.js";

/** What each tier lets Contexere do, in a sentence a user can act on. */
const TIER = {
  Full: "Shortens command output before the agent reads it",
  "Handoff-first": "Shortens output when the agent runs commands through Contexere",
};
const tierText = (/** @type {string} */ t) =>
  /** @type {Record<string, string>} */ (TIER)[t] ?? "Memory and search through MCP";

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
      el("div", { class: "state" },
        el("h3", null, "No agent on this computer uses Contexere yet"),
        el("p", null, prose("Install an agent such as Claude Code or Codex, then run `contexere init` to connect it.")),
      ),
    );
    return;
  }

  const lead = el("p", { class: "lead" });
  lead.append(el("strong", null, `${working.length} of ${here.length}`), ` agents here run Contexere.`);
  const sub = attention.length
    ? el("p", { class: "muted" }, `${attention.length === 1 ? "One needs" : `${attention.length} need`} a look before it can.`)
    : el("p", { class: "muted" }, "Nothing needs your attention.");

  const nodes = [lead, sub];
  if (attention.length) {
    nodes.push(
      el("h2", null, "Needs a look"),
      el("div", { class: "attention" },
        ...attention.map((a) =>
          el("article", { class: "card" },
            el("h3", null, a.name),
            el("p", { class: "muted" }, tierText(a.tier)),
            el("ul", null, ...a.warnings.map((w) => el("li", null, prose(w)))),
          ),
        ),
      ),
    );
  }
  if (working.length) {
    nodes.push(
      el("h2", null, "Working"),
      el("ul", { class: "rows" },
        ...working.map((a) =>
          el("li", null, el("span", { class: "name" }, a.name), el("span", { class: "muted" }, tierText(a.tier))),
        ),
      ),
    );
  }
  if (away.length) {
    nodes.push(
      el("details", null,
        el("summary", null, `Not on this computer (${away.length})`),
        el("p", { class: "muted" }, away.map((a) => a.name).join(", ")),
        el("p", { class: "muted" }, prose("Install one of these and run `contexere init` to connect it.")),
      ),
    );
  }
  panel.replaceChildren(...nodes);
}
