// @ts-check
// The entry point: each screen registers with the shell, then the window opens on Agents.
import { registerScreen, go, setLeft, setRight, setSearch, setSwitcher, setStatus } from "./shell.js";
import { renderAgents } from "./screens/agents.js";
import { renderSavings } from "./screens/savings.js";
import { renderActivity } from "./screens/activity.js";
import {
  renderTree, renderNote, noteActions, noteCrumb, workspaceEntry, renderSearch, renderRightPane, switcherNotes,
  statusItems, loadSync,
} from "./screens/workspace.js";
import { renderVault, vaultActions } from "./screens/vault.js";
import { appVersion } from "./data.js";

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
registerScreen("vault", {
  render: renderVault,
  label: (e) => (e.kind === "vault" && e.key) || "Vault",
  crumb: (e) => (e.kind === "vault" && e.key ? `Vault / ${e.key}` : "Vault"),
  actions: vaultActions,
  entry: () => ({ kind: "vault", key: null }),
});
setLeft(renderTree);
setRight(renderRightPane);
setSearch(renderSearch);
setSwitcher(switcherNotes);
setStatus(statusItems);
loadSync();
appVersion().then((v) => {
  const tag = /** @type {HTMLElement} */ (document.getElementById("version"));
  if (!v) return;
  tag.textContent = `v${v}`;
  tag.title = `Contexere desktop ${v}`;
  tag.hidden = false;
});

go({ kind: "screen", screen: "agents" });
