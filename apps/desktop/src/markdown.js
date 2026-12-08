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
  /** @type {Block[]} */
  const blocks = [];
  /** @type {string[]} */
  let para = [];
  const flush = () => {
    if (!para.length) return;
    blocks.push(para.every((l) => l.startsWith("- "))
      ? { t: "ul", items: para.map((l) => inline(l.slice(2))) }
      : { t: "p", lines: para.map(inline) });
    para = [];
  };
  const lines = text.split("\n");
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    // A fence runs to its closing fence, blank lines and all.
    if (line.startsWith("```")) {
      flush();
      /** @type {string[]} */
      const body = [];
      while (++i < lines.length && !lines[i].startsWith("```")) body.push(lines[i]);
      blocks.push({ t: "pre", v: body.join("\n") });
    } else if (!line.trim()) {
      flush();
    } else {
      para.push(line);
    }
  }
  flush();
  return blocks;
}

/**
 * The notes a text links to, each once, in the order they first appear.
 * @param {string} text
 * @returns {string[]}
 */
export function linksIn(text) {
  return [...new Set([...text.matchAll(/\[\[([^\]]+)\]\]/g)].map((m) => m[1]))];
}
