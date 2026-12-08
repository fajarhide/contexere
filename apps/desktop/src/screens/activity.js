// @ts-check
// Activity: today's commands, how much of each reached the agent, and the original behind each handle.
import { timeline, original } from "../data.js";
import { el, prose, count, bytes, keptBar, showLoading } from "../ui.js";

const dialog = /** @type {HTMLDialogElement} */ (document.getElementById("original"));
dialog.querySelector("[data-close]")?.addEventListener("click", () => dialog.close());

// Each opening gets a number, so a slow reply from an earlier one cannot land
// under a later command's heading.
let opening = 0;

/** @param {import("../data.js").TimelineItem} item @param {HTMLElement} opener */
async function showOriginal(item, opener) {
  const mine = ++opening;
  const body = /** @type {HTMLElement} */ (document.getElementById("original-body"));
  /** @type {HTMLElement} */ (document.getElementById("original-cmd")).replaceChildren(
    prose(`\`${item.command}\`, ${count(item.input_bytes)} bytes as printed`),
  );
  body.textContent = "Loading the original";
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
      el("div", { class: "state" },
        el("h3", null, "Nothing yet today"),
        el("p", null, "Commands your agents run show up here as Contexere handles them."),
      ),
    );
    return;
  }
  const shortened = items.filter((i) => i.output_bytes < i.input_bytes).length;
  const lead = el("p", { class: "lead" });
  lead.append(el("strong", null, `${shortened} of ${items.length}`), " commands today came back shorter.");
  const list = el("ul", { class: "events" },
    ...items.map((i) => {
      const t = new Date(i.timestamp * 1000);
      const time = el("time", { datetime: t.toISOString() },
        t.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" }));
      const what = el("div", { class: "what" },
        el("div", { class: "cmd" }, i.command),
        el("div", { class: "muted" }, i.handle && i.output_bytes < i.input_bytes
          ? `${bytes(i.input_bytes)} cut to ${bytes(i.output_bytes)}, original kept`
          : i.summary),
      );
      const li = el("li", null, time, what);
      if (i.input_bytes > 0) {
        li.append(keptBar(i.output_bytes / i.input_bytes, `${count(i.output_bytes)} of ${count(i.input_bytes)} bytes reached the agent`));
      }
      if (i.handle) {
        const b = el("button", { class: "link", type: "button" }, "Show original");
        b.setAttribute("aria-label", `Show the original output of ${i.command}`);
        b.addEventListener("click", () => showOriginal(i, b));
        li.append(b);
      }
      return li;
    }),
  );
  panel.replaceChildren(lead, el("p", { class: "muted" }, "Newest first. Each bar is what reached the agent, inside what the command printed."), list);
}
