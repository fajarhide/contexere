// @ts-check
// Savings: what Contexere kept out of the agents' context, by period, command and agent.
import { stats } from "../data.js";
import {
  el, count, bytes, keptBar, keptLegend, showLoading, pageHead, metric, statusPill,
} from "../ui.js";

const PERIOD_NAMES = { today: "Today", this_week: "This week", all_time: "All time" };
const PERIOD_PHRASE = { today: "today", this_week: "this week", all_time: "since you installed it" };
/** The `--since` window behind each period, so the tables cover what the card says. */
const SINCE = /** @type {const} */ ({ today: "today", this_week: "week", all_time: "all" });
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
  let s = await stats(SINCE[/** @type {keyof typeof SINCE} */ (period)] ?? "week");
  // Each switch gets a number, so a slow reply cannot paint over a later pick.
  let asked = 0;
  // Why the last switch did not land; the period and its report stay as they were.
  let failed = "";
  const all = s.periods.find((p) => p.label === "all_time");
  if (!all || all.commands === 0) {
    panel.replaceChildren(
      pageHead("Savings"),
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

    const buttons = el("div", { class: "segmented", role: "group", "aria-label": "Period" },
      ...s.periods.map((x) => {
        const b = el("button", { type: "button", "aria-pressed": String(x.label === p.label) },
          /** @type {Record<string, string>} */ (PERIOD_NAMES)[x.label] ?? x.label);
        b.addEventListener("click", async () => {
          const want = x.label;
          const mine = ++asked;
          let next;
          try {
            next = await stats(SINCE[/** @type {keyof typeof SINCE} */ (want)] ?? "all");
          } catch (err) {
            if (mine !== asked) return;
            failed = `Could not load ${(/** @type {Record<string, string>} */ (PERIOD_NAMES)[want] ?? want).toLowerCase()}: ${err instanceof Error ? err.message : String(err)}`;
            draw();
            return;
          }
          if (mine !== asked) return;
          // The period changes with its report, so a sort meanwhile never mixes the two.
          s = next;
          period = want;
          failed = "";
          draw();
          /** @type {HTMLElement | null} */ (panel.querySelector(`[aria-pressed="true"]`))?.focus();
        });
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
        : `${count(p.commands)} ${p.commands === 1 ? "command" : "commands"}, ${Math.round(p.savings_pct)}% less to read than the raw output.${p.measurement_method === "estimated" ? " Token counts are estimated." : ""}`,
    );

    const hero = el("section", { class: "hero-card" },
      el("div", { class: "hero-top" },
        el("div", null, lead, note),
        p.commands > 0 && statusPill("ok", `${Math.round(p.savings_pct)}% shorter`),
      ),
      p.commands > 0 && el("div", { class: "hero-metrics" },
        metric(count(p.commands), p.commands === 1 ? "Command" : "Commands"),
        metric(count(p.input_tokens), "Raw tokens"),
        metric(count(p.output_tokens), "Sent to agent", "accent"),
      ),
    );

    const order = SORTS[sort.key].by;
    const rows = [...s.commands].sort((a, b) =>
      (sort.desc ? order(b, a) : order(a, b)) || b.bytes_saved - a.bytes_saved);

    /** A header that sorts its column; pressed again, it reverses. */
    const header = (/** @type {keyof typeof SORTS} */ key) => {
      const col = SORTS[key];
      const active = sort.key === key;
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

    const table = el("div", { class: "table-card" },
      el("div", { class: "table-wrap" },
        el("table", null,
          el("thead", null, el("tr", null,
            header("command"),
            header("count"),
            header("saved"),
            header("pct"),
            el("th", { scope: "col", class: "bar" }, "Share sent"),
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
      ),
    );

    /** @type {Node[]} */
    const nodes = [pageHead("Savings", buttons)];
    if (failed) nodes.push(el("p", { class: "muted", role: "alert" }, failed));
    nodes.push(hero);
    if (s.commands.length) {
      nodes.push(el("div", { class: "section-head" }, el("h2", null, `By command, ${phrase}`), keptLegend()), table);
    }
    if (s.agents.length) {
      nodes.push(
        el("h2", null, `By agent, ${phrase}`),
        el("ul", { class: "rows" }, ...s.agents.map((a) =>
          el("li", null,
            el("div", { class: "row-main" },
              el("span", { class: "name" }, a.agent),
              el("span", { class: "row-sub" }, `${count(a.count)} ${a.count === 1 ? "command" : "commands"}, ${Math.round(a.savings_pct)}% shorter`),
            ),
            el("div", { class: "row-side" },
              el("div", { class: "agent-bar" }, keptBar(1 - a.savings_pct / 100, `${Math.round(100 - a.savings_pct)}% reached ${a.agent}`)),
            ),
          ),
        )),
      );
    }
    panel.replaceChildren(...nodes);
  };
  draw();
}
