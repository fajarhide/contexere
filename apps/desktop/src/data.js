// @ts-check
// Where the screens get their data: the installed `contexere` binary through the
// Tauri shell, or, in a plain browser, the fixtures generated from a real binary
// (`fixtures/make-fixtures.sh`). Nothing on screen is typed in by hand.

/** A failure the screens explain in words, not a stack trace. */
export class DataError extends Error {
  /**
   * @param {"missing" | "outdated" | "unsupported" | "failed"} kind
   * @param {string} message
   */
  constructor(kind, message) {
    super(message);
    this.kind = kind;
  }
}

/** @typedef {{id: string, name: string, tier: string, present: boolean, ok: boolean, warnings: string[]}} Agent */
/** @typedef {{checks: {name: string, ok: boolean, message: string}[], agents: Agent[]}} Doctor */
/** @typedef {{label: string, commands: number, input_tokens: number, output_tokens: number, savings_pct: number, measurement_method: string}} Period */
/** @typedef {{command: string, count: number, savings_pct: number, bytes_saved: number}} CommandRow */
/** @typedef {{periods: Period[], commands: CommandRow[], agents: {agent: string, count: number, savings_pct: number}[]}} Stats */
/** @typedef {{timestamp: number, command: string, route: string, summary: string, input_bytes: number, output_bytes: number, handle?: string}} TimelineItem */

// The Workspace, sync and vault reads. The CLI prints exactly these shapes with
// "version": "1"; times are Unix seconds. No field ever carries a secret value.
/** @typedef {{id: string, name: string}} AgentRef */
/** @typedef {{name: string, updated: number, conflict: boolean}} NoteRef */
/** @typedef {{id: string, label: string, notes: NoteRef[]}} Section */
/** @typedef {{version: string, initialized: boolean, root: string | null, sections: Section[]}} WorkspaceList */
/** @typedef {{machine: string, text: string}} Side */
/** @typedef {{mine: Side, theirs: Side, resolve: string}} Conflict */
/** @typedef {{at: number, agent: AgentRef, machine: string, via: string, used: boolean}} Read */
/**
 * @typedef {{version: string, name: string, section: string, file: string, updated: number,
 *   machines: string[] | null, agents: AgentRef[], not_sent: AgentRef[], body: string,
 *   links_out: string[], links_in: string[], keys: {name: string, unlocked: boolean}[],
 *   outputs: {agent: AgentRef, file: string, text: string}[], conflict: Conflict | null,
 *   reads?: Read[]}} Note
 */
/** @typedef {{name: string, here: boolean, last_seen: number}} Machine */
/** @typedef {{version: string, state: "synced" | "never" | "conflict", last_sync: number | null, machines: Machine[], conflicts: string[]}} SyncStatus */
/** @typedef {{at: number, agent: AgentRef, machine: string, how: "run" | "mcp"}} KeyUse */
/**
 * @typedef {{name: string, note: string, used_by: string[], set_at: number,
 *   unlocked: Record<string, boolean>, last_use: KeyUse | null, uses_7d: number, uses: KeyUse[],
 *   seen: {at: number, agent: AgentRef, sessions: number, how: string}[]}} Key
 */
/** @typedef {{version: string, here: string, keys: Key[], guard: {held_30d: number, sessions_30d: number, last_held: {at: number, what: string} | null}}} VaultList */

const params = new URLSearchParams(location.search);
// `?fixture=empty|active|missing|outdated|old|unsynced|slow` picks a state in a browser.
// `old` is a Contexere without the Workspace, sync and vault commands.
const fixture = params.get("fixture") ?? "active";

/** What a feature is called on screen, by the command that reads it. */
const FEATURE = { workspace: "Workspace", sync: "Workspace", vault: "Vault" };

/** @returns {boolean} */
function inTauri() {
  return "__TAURI_INTERNALS__" in window;
}

/** @param {string[]} args */
function fixtureFile(args) {
  const [cmd, sub, name] = args;
  if (cmd === "doctor") return "doctor.json";
  if (cmd === "stats") return `stats.json?since=${args[3] ?? ""}`;
  if (cmd === "query") return "timeline.json";
  if (cmd === "workspace" && sub === "list") return "workspace-list.json";
  if (cmd === "workspace" && sub === "show") return `workspace-show/${name}.json`;
  if (cmd === "sync") return "sync-status.json";
  if (cmd === "vault") return "vault-list.json";
  return "retrieve.txt";
}

/**
 * Runs one allowed `contexere` call and returns its stdout.
 * @param {string[]} args
 * @returns {Promise<string>}
 */
async function run(args) {
  const feature = /** @type {Record<string, string>} */ (FEATURE)[args[0]];
  if (inTauri()) {
    // @ts-ignore: injected by the Tauri runtime
    const { invoke } = window.__TAURI_INTERNALS__;
    try {
      return await invoke("contexere", { args });
    } catch (e) {
      const text = String(e);
      if (text.startsWith("missing:")) throw new DataError("missing", text.slice(8));
      // An older binary answers "contexere: unknown command 'workspace'".
      if (feature && /unknown command/.test(text)) throw new DataError("unsupported", feature);
      throw new DataError("failed", text);
    }
  }
  if (fixture === "missing") {
    throw new DataError("missing", "No contexere binary found.");
  }
  if (fixture === "old" && feature) throw new DataError("unsupported", feature);
  if (fixture === "slow") await new Promise((r) => setTimeout(r, 1500));
  const file = fixtureFile(args);
  const dir = fixture === "empty" ? "empty" : fixture === "unsynced" && file === "sync-status.json" ? "unsynced" : "active";
  const res = await fetch(`../fixtures/${dir}/${file}`);
  if (!res.ok) throw new DataError("failed", `fixture ${dir}/${file}: ${res.status}`);
  return res.text();
}

/**
 * @param {string[]} args
 * @returns {Promise<any>}
 */
async function runJson(args) {
  const out = await run(args);
  try {
    return JSON.parse(out);
  } catch {
    throw new DataError("failed", `contexere ${args[0]} did not print JSON`);
  }
}

/** @returns {Promise<Doctor>} */
export async function doctor() {
  const d = await runJson(["doctor", "--json"]);
  // `agents` arrived in 0.9.0 (#1177); an older binary has only the flat list.
  if (!Array.isArray(d.agents) || fixture === "outdated") {
    const version = d.checks?.find((/** @type {any} */ c) => c.name === "binary")?.message;
    throw new DataError("outdated", version ?? "an older contexere");
  }
  return d;
}

/**
 * @param {"today" | "week" | "all"} since
 * @returns {Promise<Stats>}
 */
export function stats(since) {
  return runJson(["stats", "--json", "--since", since]);
}

/** @returns {Promise<TimelineItem[]>} */
export async function timeline() {
  const q = await runJson(["query", "timeline", "today", "--json"]);
  return Array.isArray(q.results) ? q.results : [];
}

/**
 * The original output behind a handle.
 * @param {string} handle
 * @returns {Promise<string>}
 */
export function original(handle) {
  return run(["retrieve", handle]);
}

/** @returns {Promise<WorkspaceList>} */
export function workspaceList() {
  return runJson(["workspace", "list", "--json"]);
}

/**
 * @param {string} name
 * @returns {Promise<Note>}
 */
export async function workspaceShow(name) {
  const n = await runJson(["workspace", "show", name, "--json"]);
  // The screens read these as lists; a CLI that leaves one out means "none".
  for (const k of ["agents", "not_sent", "keys", "outputs", "links_in", "links_out"]) n[k] ??= [];
  n.conflict ??= null;
  n.body ??= "";
  return n;
}

/** @returns {Promise<SyncStatus>} */
export function syncStatus() {
  return runJson(["sync", "status", "--json"]);
}

/**
 * Opens a note in the OS editor and returns its path in the Workspace; null in a
 * plain browser, where there is no editor to hand it to.
 * @param {string} name
 * @returns {Promise<string | null>}
 */
export async function openNote(name) {
  if (!inTauri()) return null;
  // @ts-ignore: injected by the Tauri runtime
  const { invoke } = window.__TAURI_INTERNALS__;
  try {
    return await invoke("open_note", { name });
  } catch (e) {
    throw new DataError("failed", String(e));
  }
}

/**
 * The app's own version from tauri.conf.json, or null in a browser.
 * @returns {Promise<string | null>}
 */
export async function appVersion() {
  if (!inTauri()) return null;
  // @ts-ignore: injected by the Tauri runtime
  const { invoke } = window.__TAURI_INTERNALS__;
  try {
    return await invoke("plugin:app|version");
  } catch {
    return null;
  }
}

/** @returns {Promise<VaultList>} */
export function vaultList() {
  return runJson(["vault", "list", "--json"]);
}
