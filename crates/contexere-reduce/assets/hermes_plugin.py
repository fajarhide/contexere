"""OMNI Context OS integration for Hermes Agent.

A real file rather than a Rust string literal, and that is the point. The
previous version lived in a `r#"…"#` in `src/agents/hermes.rs` and opened with
five quote characters, so every `__init__.py` OMNI ever wrote was a Python
syntax error and the plugin has never once loaded (#628). Nothing checked,
because nothing could: a Rust string is not Python to any tool in this repo.
`plugin-hermes` in CI compiles this file now.

Two of the hooks here replace what the model sees, and `pre_tool_call` can
veto a call. The other three are observers and are registered for their side
effects only.
"""

import json
import os
import subprocess

_CONTEXERE_BIN = "{{CONTEXERE_BIN}}"

# Hermes calls a hook as `cb(**kwargs)` and adds keys over time
# (`telemetry_schema_version` arrives that way). A handler with named positional
# parameters therefore raises TypeError on every call, which `invoke_hook`
# swallows into a debug log. Every handler here takes `**kw` for that reason,
# and the old ones did not.


def _omni_env():
    """A copy of the environment naming this host."""
    env = os.environ.copy()
    env["CONTEXERE_AGENT_ID"] = "hermes"
    for var in ("CONTEXERE_LOOP_ID", "CONTEXERE_LOOP_GOAL", "CONTEXERE_LOOP_BUDGET"):
        if var in os.environ:
            env[var] = os.environ[var]
    return env


def _run_omni(*args, stdin=None):
    """Run the OMNI binary, fail-open. Never raises, never blocks Hermes."""
    try:
        return subprocess.run(
            [_CONTEXERE_BIN] + list(args),
            input=stdin.encode("utf-8") if stdin else None,
            env=_omni_env(),
            capture_output=True,
            timeout=5,
        )
    except Exception:
        return None


# The words `SessionState::pressure_warning` asks for a compaction with. The
# warning rides in the reply's `additionalContext`; a Rust test keeps these in
# step with it (#1073).
_COMPACTION_ASKS = ("COMPACT NOW", "Consider compacting")


def _asks_for_compaction(reply):
    """Whether a `--post-hook` reply carries a context pressure warning."""
    try:
        context = json.loads(reply)["hookSpecificOutput"].get("additionalContext") or ""
    except Exception:
        return False
    return any(ask in context for ask in _COMPACTION_ASKS)


def _distill(tool_name, command, output, exit_code, session_id, on_pressure=None):
    """Return the shortened output, or None to leave Hermes' own bytes alone.

    None on every uncertain path. A hook that guesses would replace a tool
    result with something it did not read, which is the one failure this
    project exists to prevent.
    """
    if not isinstance(output, str) or not output:
        return None

    payload = json.dumps(
        {
            "agent": "hermes",
            "tool_name": tool_name or "Bash",
            "command": command or "",
            "output": output,
            "exit_code": exit_code,
            "session_id": session_id or "",
        }
    )
    res = _run_omni("--post-hook", stdin=payload)
    if not res or res.returncode != 0 or not res.stdout:
        return None

    if on_pressure and _asks_for_compaction(res.stdout):
        on_pressure()

    try:
        updated = json.loads(res.stdout)["hookSpecificOutput"]["updatedToolOutput"]
        text = updated.get("result")
    except Exception:
        return None

    # A replacement that is not shorter is not a saving, and returning it would
    # spend a hook on nothing. OMNI already declines by emitting no rewrite; this
    # is the second half of the same rule, on this side of the boundary.
    if not isinstance(text, str) or not text or len(text) >= len(output):
        return None
    return text


def _command_of(args):
    """The command a tool call ran, when the tool has one."""
    if isinstance(args, dict):
        for key in ("command", "cmd", "query", "pattern", "file_path", "path"):
            value = args.get(key)
            if isinstance(value, str) and value:
                return value
    return ""


# Hermes' file tools name the path `path`; the guard reads `file_path` (#1310).
_WRITE_TOOLS = ("write_file", "patch")


def _refusal(tool_name, args):
    """`{"action": "block", "message"}` when the guard refuses this call, else None.

    The pre-hook used to run with no input and its reply was dropped, so nothing
    was ever refused on Hermes (#1310). Fail open on every other path, like a hook.
    """
    if not isinstance(args, dict):
        return None
    tool_input = {}
    if tool_name == "terminal" and isinstance(args.get("command"), str):
        tool_input["command"] = args["command"]
    elif tool_name in _WRITE_TOOLS and isinstance(args.get("path"), str):
        tool_input["file_path"] = args["path"]
    if not tool_input:
        return None

    payload = json.dumps(
        {
            "hook_event_name": "PreToolUse",
            "agent_id": "hermes",
            "tool_name": tool_name,
            "tool_input": tool_input,
            "cwd": os.getcwd(),
        }
    )
    res = _run_omni("--pre-hook", stdin=payload)
    if not res or not res.stdout:
        return None
    try:
        out = json.loads(res.stdout)["hookSpecificOutput"]
    except Exception:
        return None
    if not isinstance(out, dict):
        return None
    reason = out.get("permissionDecisionReason")
    if out.get("permissionDecision") == "deny" and isinstance(reason, str) and reason:
        return {"action": "block", "message": reason}
    return None


def register(ctx):
    def compact():
        """Hermes is one of the few hosts that can act on context pressure."""
        try:
            if hasattr(ctx, "request_compaction"):
                ctx.request_compaction("Contexere context pressure threshold reached")
            elif hasattr(ctx, "compact"):
                ctx.compact()
        except Exception:
            pass

    def on_transform_terminal_output(**kw):
        """Fires after terminal capture and before Hermes' own output limit."""
        return _distill(
            "terminal",
            kw.get("command", ""),
            kw.get("output", ""),
            kw.get("returncode", 0),
            kw.get("task_id", ""),
            compact,
        )

    def on_transform_tool_result(**kw):
        """Fires for every tool, which is what no other host offers.

        OMNI's Read, Grep and WebFetch distillers are written and have never
        executed, because Claude Code's PostToolUse matcher is Bash-only (#172).
        This is the hook that reaches them.
        """
        # `terminal` already went through the hook above, and distilling a
        # payload that is already a marker plus a remainder would fold OMNI's
        # own output.
        if kw.get("tool_name") == "terminal":
            return None
        return _distill(
            kw.get("tool_name", ""),
            _command_of(kw.get("args")),
            kw.get("result", ""),
            0 if kw.get("status", "success") == "success" else 1,
            kw.get("session_id", ""),
            compact,
        )

    def on_pre_tool_call(**kw):
        """The credential guard: Hermes vetoes a call on `{"action": "block"}`."""
        return _refusal(kw.get("tool_name", ""), kw.get("args"))

    def on_session_start(**kw):
        _run_omni("--session-start")
        return None

    ctx.register_hook("transform_terminal_output", on_transform_terminal_output)
    ctx.register_hook("transform_tool_result", on_transform_tool_result)
    ctx.register_hook("pre_tool_call", on_pre_tool_call)
    ctx.register_hook("on_session_start", on_session_start)
