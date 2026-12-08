// @ts-check
// The Markdown subset a Workspace note uses: paragraphs, "- " lists, fenced code,
// `code` and [[links]]. It parses into blocks the screens build with DOM calls, so
// nothing in a note on disk ever reaches the page as markup.

/** @typedef {{t: "text", v: string} | {t: "code", v: string} | {t: "link", name: string}} Inline */
/** @typedef {{t: "p", lines: Inline[][]} | {t: "ul", items: Inline[][]} | {t: "pre", v: string}} Block */

/**
 * @param {string} line
 * @returns {Inline[]}
 */
function inline(line) {
  /** @type {Inline[]} */
  const out = [];
  // Code spans first, so a [[name]] inside backticks stays code.
  line.split(/(`[^`]+`)/).forEach((part) => {
    if (part.length > 2 && part.startsWith("`") && part.endsWith("`")) {
      out.push({ t: "code", v: part.slice(1, -1) });
      return;
    }
    part.split(/(\[\[[^\]]+\]\])/).forEach((bit) => {
      if (bit.startsWith("[[") && bit.endsWith("]]")) out.push({ t: "link", name: bit.slice(2, -2) });
      else if (bit) out.push({ t: "text", v: bit });
    });
  });
  return out;
}

/**
 * @param {string} text
 * @returns {Block[]}
 */
export function parseMarkdown(text) {
  return text
    .split(/\n\s*\n/)
    .filter((block) => block.trim())
    .map((block) => {
      const lines = block.split("\n");
      if (lines[0].startsWith("```")) {
        const body = lines.slice(1);
        if (body.length && body[body.length - 1].startsWith("```")) body.pop();
        return /** @type {Block} */ ({ t: "pre", v: body.join("\n") });
      }
      if (lines.every((l) => l.startsWith("- "))) {
        return /** @type {Block} */ ({ t: "ul", items: lines.map((l) => inline(l.slice(2))) });
      }
      return /** @type {Block} */ ({ t: "p", lines: lines.map(inline) });
    });
}

/**
 * The notes a text links to, each once, in the order they first appear.
 * @param {string} text
 * @returns {string[]}
 */
export function linksIn(text) {
  return [...new Set([...text.matchAll(/\[\[([^\]]+)\]\]/g)].map((m) => m[1]))];
}
