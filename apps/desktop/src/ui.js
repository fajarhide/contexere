// @ts-check
// Small helpers every screen uses. Text always goes into the page as text.
import { DataError } from "./data.js";

/**
 * Builds an element. Text always goes in as text, never as markup.
 * @param {string} tag
 * @param {Record<string, string> | null} [attrs]
 * @param {...(Node | string | null | false | undefined)} children
 * @returns {HTMLElement}
 */
export function el(tag, attrs, ...children) {
  const node = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs ?? {})) node.setAttribute(k, v);
  for (const c of children) if (c) node.append(c);
  return node;
}

/**
 * Copies text to the clipboard, falling back for restricted webviews.
 * @param {string} text
 * @returns {Promise<boolean>}
 */
export async function copyText(text) {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    try {
      const ta = document.createElement("textarea");
      ta.value = text;
      ta.setAttribute("readonly", "");
      ta.style.position = "fixed";
      ta.style.opacity = "0";
      // An open modal makes the rest of the page inert, so the textarea must live inside it.
      (document.querySelector("dialog[open]") ?? document.body).append(ta);
      ta.select();
      const ok = document.execCommand("copy");
      ta.remove();
      return ok;
    } catch {
      return false;
    }
  }
}

/**
 * A button that copies `text` and briefly confirms it.
 * @param {string} text
 * @param {string} [label]
 * @param {string} [cls]
 */
export function copyButton(text, label = "Copy", cls = "copy-btn") {
  const b = el("button", { type: "button", class: cls, "aria-label": `${label}: ${text}` }, label);
  /** @type {ReturnType<typeof setTimeout> | null} */
  let timer = null;
  b.addEventListener("click", async () => {
    const ok = await copyText(text);
    b.textContent = ok ? "Copied" : "Select text";
    b.classList.toggle("copied", ok);
    if (timer) clearTimeout(timer);
    timer = setTimeout(() => {
      b.textContent = label;
      b.classList.remove("copied");
    }, 1800);
  });
  return b;
}

/**
 * A copyable CLI command or MCP call box.
 * @param {string} command
 * @param {string} [label]
 */
export function cmdBox(command, label = "Copy") {
  return el("div", { class: "cmd-box" }, el("code", null, command), copyButton(command, label));
}

/**
 * Unique `contexere ...` commands mentioned in backticks inside CLI prose.
 * @param {string[]} lines
 * @returns {string[]}
 */
export function extractCommands(lines) {
  /** @type {string[]} */
  const out = [];
  for (const line of lines) {
    for (const m of line.matchAll(/`(contexere\s+[^`]+)`/g)) {
      const cmd = m[1].trim();
      if (!out.includes(cmd)) out.push(cmd);
    }
  }
  return out;
}

/**
 * A warning without its "Run `contexere ...`." sentence, for a card that shows the command in a copy box.
 * @param {string} line
 */
export function withoutRun(line) {
  // Only a sentence that ends at the command: "Run `x` in this project." keeps its where.
  return line.replace(/\s*Run `contexere\s+[^`]+`\.(?=\s|$)/g, "").trim();
}

/**
 * A sentence from the CLI with its `backticked` parts set as code.
 * @param {string} text
 */
export function prose(text) {
  const frag = document.createDocumentFragment();
  text.split(/(`[^`]+`)/).forEach((part) => {
    if (part.startsWith("`") && part.endsWith("`") && part.length > 2) {
      const code = part.slice(1, -1);
      // Up to 32 characters fits a phone line in Plex Mono; longer ones may wrap.
      frag.append(el("code", code.length <= 32 ? { class: "whole" } : null, code));
    } else if (part) {
      frag.append(part);
    }
  });
  return frag;
}

/** @param {number} n */
export const count = (n) => n.toLocaleString("en-US");

/** @param {number} n */
export function bytes(n) {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  return `${(n / 1024 / 1024).toFixed(1)} MB`;
}

/** The share of the original that reached the agent, as the motif bar. */
export function keptBar(/** @type {number} */ share, /** @type {string} */ label) {
  const pct = Math.max(0, Math.min(1, share)) * 100;
  const fill = el("span");
  fill.style.width = `${pct}%`;
  return el("div", { class: "kept", role: "img", "aria-label": label }, fill);
}

/** Compact two-swatch legend explaining the kept bar motif. */
export function keptLegend() {
  return el("div", { class: "kept-legend", "aria-hidden": "true" },
    el("span", null, el("i", { class: "sw-sent" }), "Sent to agent"),
    el("span", null, el("i", { class: "sw-saved" }), "Saved"),
  );
}

/**
 * Semantic status pill with dot and visible label (never color alone).
 * @param {"ok" | "warn" | "neutral"} kind
 * @param {string} text
 */
export function statusPill(kind, text) {
  return el("span", { class: `status-pill ${kind}` }, el("span", { class: "pill-dot", "aria-hidden": "true" }), text);
}

/**
 * Consistent screen header with condensed display title.
 * @param {string} title
 * @param {Node | null} [right]
 */
export function pageHead(title, right = null) {
  return el("div", { class: "page-head" }, el("h2", { class: "page-title" }, title), right);
}

/**
 * One real metric cell inside a hero summary card.
 * @param {string} value
 * @param {string} label
 * @param {"" | "accent" | "warn"} [tone]
 */
export function metric(value, label, tone = "") {
  return el("div", null,
    el("span", { class: tone ? `metric-val ${tone}` : "metric-val" }, value),
    el("span", { class: "metric-label" }, label),
  );
}

/** @param {HTMLElement} panel @param {string} what */
export function showLoading(panel, what) {
  panel.replaceChildren(
    el("div", { class: "state", "aria-busy": "true", role: "status" }, el("h3", null, what)),
  );
}

/** @param {HTMLElement} panel @param {unknown} err */
export function showError(panel, err) {
  const e = err instanceof DataError ? err : new DataError("failed", String(err));
  /** @type {string} */
  let title;
  /** @type {Node} */
  let body;
  /** @type {string | null} */
  let cmd = null;
  if (e.kind === "missing") {
    title = "This app can't find Contexere on this computer";
    body = prose("Install it with Homebrew, then click Refresh.");
    cmd = "brew install fajarhide/tap/contexere";
  } else if (e.kind === "outdated") {
    title = "This app needs Contexere 0.9.0 or newer";
    body = prose(`Found ${e.message}. Update Contexere, then click Refresh.`);
    cmd = "contexere update";
  } else if (e.kind === "unsupported") {
    title = `${e.message} needs a newer Contexere`;
    body = prose("This Contexere does not have it yet. Update Contexere, then click Refresh.");
    cmd = "contexere update";
  } else {
    title = "Contexere answered with an error";
    body = prose(e.message);
  }
  panel.replaceChildren(
    el("div", { class: "state failed", role: "alert" },
      el("h3", null, title),
      el("p", null, body),
      cmd && cmdBox(cmd),
    ),
  );
}
