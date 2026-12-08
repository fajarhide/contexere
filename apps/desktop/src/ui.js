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

/** @param {HTMLElement} panel @param {string} what */
export function showLoading(panel, what) {
  panel.replaceChildren(
    el("div", { class: "state", "aria-busy": "true", role: "status" }, el("h3", null, what)),
  );
}

/** @param {HTMLElement} panel @param {unknown} err */
export function showError(panel, err) {
  const e = err instanceof DataError ? err : new DataError("failed", String(err));
  /** @type {[string, Node]} */
  const [title, body] =
    e.kind === "missing"
      ? [
          "This app can't find Contexere on this computer",
          prose(
            "Install it with `brew install fajarhide/tap/contexere`, or `curl -fsSL omni.weekndlabs.com/install | bash`, then check again.",
          ),
        ]
      : e.kind === "outdated"
        ? [
            "This app needs Contexere 0.9.0 or newer",
            prose(`Found ${e.message}. Run \`contexere update\`, then check again.`),
          ]
        : e.kind === "unsupported"
          ? [`${e.message} needs a newer Contexere`, prose("This Contexere does not have it yet. Run `contexere update`, then check again.")]
          : ["Contexere answered with an error", prose(e.message)];
  panel.replaceChildren(
    el("div", { class: "state failed", role: "alert" }, el("h3", null, title), el("p", null, body)),
  );
}
