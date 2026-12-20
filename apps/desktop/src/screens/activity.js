// @ts-check
// Activity: today's commands, how much of each reached the agent, and the original behind each handle.
import { timeline, original } from "../data.js";
import {
  el, prose, count, bytes, keptBar, keptLegend, showLoading, pageHead, metric, statusPill, copyText,
} from "../ui.js";

const dialog = /** @type {HTMLDialogElement} */ (document.getElementById("original"));
const copyBtn = /** @type {HTMLButtonElement | null} */ (document.getElementById("original-copy"));
dialog.querySelector("[data-close]")?.addEventListener("click", () => dialog.close());
dialog.addEventListener("click", (ev) => { if (ev.target === dialog) dialog.close(); });
/** @type {ReturnType<typeof setTimeout> | null} */
let copyTimer = null;
copyBtn?.addEventListener("click", async () => {
  const text = document.getElementById("original-body")?.textContent ?? "";
  if (!text) return;
  const ok = await copyText(text);
  copyBtn.textContent = ok ? "Copied" : "Select text";
  copyBtn.classList.toggle("copied", ok);
  if (copyTimer) clearTimeout(copyTimer);
  copyTimer = setTimeout(() => {
    copyBtn.textContent = "Copy output";
    copyBtn.classList.remove("copied");
  }, 1800);
});

// Each opening gets a number, so a slow reply from an earlier one cannot land
// under a later command's heading.
let opening = 0;
/** @type {"all" | "shortened" | "passed"} */
let filter = "all";

/** @param {import("../data.js").TimelineItem} item @param {HTMLElement} opener */
async function showOriginal(item, opener) {
  const mine = ++opening;
  const body = /** @type {HTMLElement} */ (document.getElementById("original-body"));
  /** @type {HTMLElement} */ (document.getElementById("original-cmd")).replaceChildren(
    prose(`\`${item.command}\`, ${count(item.input_bytes)} bytes as printed`),
  );
  body.textContent = "Loading the original";
  if (copyBtn) { copyBtn.textContent = "Copy output"; copyBtn.classList.remove("copied"); }
  dialog.showModal();
  dialog.addEventListener("close", () => opener.focus(), { once: true });
  let text;
  try {
    text = await original(/** @type {string} */ (item.handle));
  } catch (err) {
    text = err instanceof Error ? `Could not load it: ${err.message}` : "Could not load it.";
  }
  if (mine === opening) body.textContent = text;
}

/** @param {HTMLElement} panel */
export async function renderActivity(panel) {
  showLoading(panel, "Reading today's activity");
  const items = (await timeline()).slice().reverse();
  if (items.length === 0) {
    panel.replaceChildren(
      pageHead("Activity"),
      el("div", { class: "state" },
        el("h3", null, "Nothing yet today"),
        el("p", null, "Commands your agents run show up here as Contexere handles them."),
      ),
    );
    return;
  }

  const shortenedItems = items.filter((i) => i.output_bytes < i.input_bytes);
  const passedItems = items.filter((i) => i.output_bytes >= i.input_bytes);
  const totalSaved = items.reduce((sum, i) => sum + Math.max(0, i.input_bytes - i.output_bytes), 0);

  const draw = () => {
    const shown =
      filter === "shortened" ? shortenedItems
      : filter === "passed" ? passedItems
      : items;

    const filters = el("div", { class: "segmented", role: "group", "aria-label": "Filter commands" },
      ...([
        ["all", `All (${items.length})`],
        ["shortened", `Shortened (${shortenedItems.length})`],
        ["passed", `Unchanged (${passedItems.length})`],
      ]).map(([id, label]) => {
        const b = el("button", { type: "button", "aria-pressed": String(filter === id) }, label);
        b.addEventListener("click", () => {
          filter = /** @type {"all" | "shortened" | "passed"} */ (id);
          draw();
          /** @type {HTMLElement | null} */ (panel.querySelector(`[aria-pressed="true"]`))?.focus();
        });
        return b;
      }),
    );

    const lead = el("p", { class: "lead" });
    lead.append(el("strong", null, `${shortenedItems.length} of ${items.length}`), " commands today came back shorter.");

    const hero = el("section", { class: "hero-card" },
      el("div", { class: "hero-top" },
        el("div", null, lead, el("p", { class: "muted figure-note" }, "Newest first. Original outputs stay available for shortened commands.")),
        shortenedItems.length > 0 && statusPill("ok", `${bytes(totalSaved)} saved`),
      ),
      el("div", { class: "hero-metrics" },
        metric(count(shortenedItems.length), "Shortened", "accent"),
        metric(count(passedItems.length), "Passed through"),
        metric(bytes(totalSaved), "Saved today"),
      ),
    );

    const list = shown.length
      ? el("ul", { class: "events" },
          ...shown.map((i) => {
            const t = new Date(i.timestamp * 1000);
            const time = el("time", { datetime: t.toISOString() },
              t.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" }));
            const isShort = i.output_bytes < i.input_bytes;
            const pct = i.input_bytes > 0 ? Math.round((1 - i.output_bytes / i.input_bytes) * 100) : 0;
            const what = el("div", { class: "what" },
              el("div", { class: "cmd-row" },
                el("span", { class: "cmd" }, i.command),
                statusPill(isShort ? "ok" : "neutral", isShort ? `${pct}% shorter` : "Unchanged"),
              ),
              el("div", { class: "ev-meta" }, i.handle && isShort
                ? `${bytes(i.input_bytes)} cut to ${bytes(i.output_bytes)}, original kept`
                : i.summary),
              i.input_bytes > 0 && keptBar(i.output_bytes / i.input_bytes, `${count(i.output_bytes)} of ${count(i.input_bytes)} bytes reached the agent`),
            );
            const li = el("li", null, time, what);
            if (i.handle) {
              const b = el("button", { class: "link", type: "button" }, "Show original");
              b.setAttribute("aria-label", `Show the original output of ${i.command}`);
              b.addEventListener("click", () => showOriginal(i, b));
              li.append(b);
            }
            return li;
          }),
        )
      : el("div", { class: "state" },
          el("h3", null, "No matching commands"),
          el("p", null, "Pick another filter to see the rest of today's activity."),
        );

    panel.replaceChildren(
      pageHead("Activity", filters),
      hero,
      el("div", { class: "section-head" }, el("h2", null, "Today's commands"), keptLegend()),
      list,
    );
  };
  draw();
}
