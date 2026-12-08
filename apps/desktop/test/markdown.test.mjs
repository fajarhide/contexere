// The note Markdown subset (Workspace notes) parses into blocks, never into HTML.
//   node --test test/
import test from "node:test";
import assert from "node:assert/strict";
import { parseMarkdown, linksIn } from "../src/markdown.js";

test("paragraphs, lists and fenced code", () => {
  const b = parseMarkdown("Hello `x` and [[build-vm]].\n\n- one\n- two\n\n```\npodman build .\n```");
  assert.deepEqual(b.map((x) => x.t), ["p", "ul", "pre"]);
  assert.deepEqual(/** @type {any} */ (b[0]).lines[0], [
    { t: "text", v: "Hello " },
    { t: "code", v: "x" },
    { t: "text", v: " and " },
    { t: "link", name: "build-vm" },
    { t: "text", v: "." },
  ]);
  assert.equal(/** @type {any} */ (b[2]).v, "podman build .");
});

test("markup in a note stays text", () => {
  const b = parseMarkdown("<img src=x onerror=alert(1)>");
  assert.deepEqual(b, [{ t: "p", lines: [[{ t: "text", v: "<img src=x onerror=alert(1)>" }]] }]);
});

test("a fenced block keeps its blank lines", () => {
  const b = parseMarkdown("Run:\n\n```\nstep 1\n\nstep 2\n```\n\nDone.");
  assert.deepEqual(b.map((x) => x.t), ["p", "pre", "p"]);
  assert.equal(/** @type {any} */ (b[1]).v, "step 1\n\nstep 2");
});

test("links are unique and ordered", () => {
  assert.deepEqual(linksIn("[[a]] then [[b]] and [[a]]"), ["a", "b"]);
});
