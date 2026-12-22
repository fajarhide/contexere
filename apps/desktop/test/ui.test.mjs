// The Agents card shows each fix command once, in its copy box (#1323).
//   node --test test/
import test from "node:test";
import assert from "node:assert/strict";

// data.js reads the page's query string on load.
globalThis.location = /** @type {any} */ ({ search: "" });
const { withoutRun } = await import("../src/ui.js");

test("a warning loses its Run sentence and keeps the rest", () => {
  assert.equal(
    withoutRun("Cursor MCP server is not configured. Run `contexere init --cursor`."),
    "Cursor MCP server is not configured.",
  );
});

test("a Run sentence that goes on after the command stays whole", () => {
  const line = "Cursor rule missing here. Run `contexere init --cursor` in this project.";
  assert.equal(withoutRun(line), line);
});
