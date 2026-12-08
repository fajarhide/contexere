// @ts-check
// The entry point: each screen registers with the shell, then the window opens on Agents.
import { registerScreen, go } from "./shell.js";
import { renderAgents } from "./screens/agents.js";
import { renderSavings } from "./screens/savings.js";
import { renderActivity } from "./screens/activity.js";

/** @param {string} name @param {(panel: HTMLElement) => Promise<void>} render */
const screen = (name, render) => ({ render, label: () => name, crumb: () => name });

registerScreen("agents", screen("Agents", renderAgents));
registerScreen("savings", screen("Savings", renderSavings));
registerScreen("activity", screen("Activity", renderActivity));

go({ kind: "screen", screen: "agents" });
