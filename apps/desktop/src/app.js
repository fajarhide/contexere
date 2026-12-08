// @ts-check
// The entry point: each screen registers with the shell, then the window opens on Agents.
import { registerScreen, go, setLeft, setRight, setSearch, setSwitcher } from "./shell.js";
import { renderAgents } from "./screens/agents.js";
import { renderSavings } from "./screens/savings.js";
import { renderActivity } from "./screens/activity.js";
import { renderTree, renderNote, noteActions, noteCrumb, workspaceEntry, renderSearch, renderRightPane, switcherNotes } from "./screens/workspace.js";

/** @param {string} name @param {(panel: HTMLElement) => Promise<void>} render */
const screen = (name, render) => ({ render, label: () => name, crumb: () => name });

registerScreen("agents", screen("Agents", renderAgents));
registerScreen("savings", screen("Savings", renderSavings));
registerScreen("activity", screen("Activity", renderActivity));
registerScreen("note", {
  render: renderNote,
  label: (e) => (e.kind === "note" && e.name) || "Workspace",
  crumb: noteCrumb,
  actions: noteActions,
  entry: workspaceEntry,
});
setLeft(renderTree);
setRight(renderRightPane);
setSearch(renderSearch);
setSwitcher(switcherNotes);

go({ kind: "screen", screen: "agents" });
