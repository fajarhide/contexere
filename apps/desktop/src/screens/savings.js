// @ts-check
// Savings: what Contexere kept out of the agents' context, by period, command and agent.
import { stats } from "../data.js";
import { el, count, bytes, keptBar, showLoading } from "../ui.js";

const PERIOD_NAMES = { today: "Today", this_week: "This week", all_time: "All time" };
const PERIOD_PHRASE = { today: "today", this_week: "this week", all_time: "since you installed it" };
let period = "this_week";

/** @typedef {import("../data.js").CommandRow} CommandRow */
/** How each column orders rows. Ties fall back to the larger saving. */
const SORTS = {
  command: { label: "Command", num: false, by: (/** @type {CommandRow} */ a, /** @type {CommandRow} */ b) => a.command.localeCompare(b.command) },
  count: { label: "Runs", num: true, by: (/** @type {CommandRow} */ a, /** @type {CommandRow} */ b) => a.count - b.count },
  saved: { label: "Saved", num: true, by: (/** @type {CommandRow} */ a, /** @type {CommandRow} */ b) => a.bytes_saved - b.bytes_saved },
  pct: { label: "Shorter by", num: true, by: (/** @type {CommandRow} */ a, /** @type {CommandRow} */ b) => a.savings_pct - b.savings_pct },
};
/** @type {{key: keyof typeof SORTS, desc: boolean}} */
let sort = { key: "saved", desc: true };

/** @param {HTMLElement} panel */
export async function renderSavings(panel) {
  showLoading(panel, "Adding up what Contexere saved");
  const s = await stats();
  const all = s.periods.find((p) => p.label === "all_time");
  if (!all || all.commands === 0) {
    panel.replaceChildren(
      el("div", { class: "state" },
        el("h3", null, "Nothing measured yet"),
        el("p", null, "Savings show up here after your agent runs its first command through Contexere."),
      ),
    );
    return;
  }

  const draw = () => {
    const p = s.periods.find((x) => x.label === period) ?? all;
    const saved = Math.max(0, p.input_tokens - p.output_tokens);
    const phrase = /** @type {Record<string, string>} */ (PERIOD_PHRASE)[p.label] ?? "";

    const buttons = el("div", { class: "periods", role: "group", "aria-label": "Period" },
      ...s.periods.map((x) => {
        const b = el("button", { class: "quiet", type: "button", "aria-pressed": String(x.label === p.label) },
          /** @type {Record<string, string>} */ (PERIOD_NAMES)[x.label] ?? x.label);
        b.addEventListener("click", () => { period = x.label; draw(); /** @type {HTMLElement | null} */ (panel.querySelector(`[aria-pressed="true"]`))?.focus(); });
        return b;
      }),
    );

    const lead = el("p", { class: "lead" });
    if (p.commands === 0) {
      lead.append(`No commands ${phrase}.`);
    } else {
      lead.append(el("strong", null, `${count(saved)} tokens`), ` kept out of your agents' context ${phrase}.`);
    }
    const note = el("p", { class: "muted figure-note" },
      p.commands === 0
        ? "Pick a longer period to see earlier savings."
        : `${count(p.commands)} commands, ${Math.round(p.savings_pct)}% less to read than the raw output. ${p.measurement_method === "estimated" ? "Token counts are estimated." : ""}`,
    );

    const order = SORTS[sort.key].by;
    const rows = [...s.commands].sort((a, b) =>
      (sort.desc ? order(b, a) : order(a, b)) || b.bytes_saved - a.bytes_saved);

    /** A header that sorts its column; pressed again, it reverses. */
    const header = (/** @type {keyof typeof SORTS} */ key) => {
      const col = SORTS[key];
      const active = sort.key === key;
      // The arrow sits on the inner side, so a number column's label stays flush
      // with its right-aligned figures.
      const arrow = active && el("span", { class: "arrow", "aria-hidden": "true" }, sort.desc ? "↓" : "↑");
      const b = col.num
        ? el("button", { class: "sort", type: "button" }, arrow, col.label)
        : el("button", { class: "sort", type: "button" }, col.label, arrow);
      b.addEventListener("click", () => {
        sort = active ? { key, desc: !sort.desc } : { key, desc: col.num };
        draw();
        /** @type {HTMLElement | null} */ (panel.querySelector(`th[data-sort="${key}"] button`))?.focus();
      });
      return el("th", {
        scope: "col",
        class: col.num ? "num" : "",
        "data-sort": key,
        "aria-sort": active ? (sort.desc ? "descending" : "ascending") : "none",
      }, b);
    };

    const table = el("div", { class: "table-wrap" },
      el("table", null,
        el("thead", null, el("tr", null,
          header("command"),
          header("count"),
          header("saved"),
          header("pct"),
          el("th", { scope: "col", class: "bar" }, el("span", { class: "muted" }, "What reached the agent")),
        )),
        el("tbody", null, ...rows.map((c) =>
          el("tr", null,
            el("td", { class: "mono" }, c.command),
            el("td", { class: "num" }, count(c.count)),
            el("td", { class: "num" }, bytes(c.bytes_saved)),
            el("td", { class: "num" }, c.savings_pct > 0 ? `${Math.round(c.savings_pct)}%` : "passed through"),
            el("td", { class: "bar" }, keptBar(1 - c.savings_pct / 100, `${Math.round(100 - c.savings_pct)}% of the output reached the agent`)),
          ),
        )),
      ),
    );

    const nodes = [buttons, lead, note, el("h2", null, "By command, all time"), table];
    if (s.agents.length) {
      nodes.push(
        el("h2", null, "By agent, all time"),
        el("ul", { class: "rows" }, ...s.agents.map((a) =>
          el("li", null, el("span", { class: "name" }, a.agent),
            el("span", { class: "muted" }, `${count(a.count)} commands, ${Math.round(a.savings_pct)}% shorter`)),
        )),
      );
    }
    panel.replaceChildren(...nodes);
  };
  draw();
}
