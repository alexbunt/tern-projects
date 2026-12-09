#!/usr/bin/env python3
"""Exercise workspace removal with native panes in another folder."""
import argparse
from pathlib import Path
import shutil
import subprocess
import tempfile


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runtime", default="luau")
    runtime = shutil.which(parser.parse_args().runtime)
    if runtime is None:
        parser.error("Luau runtime not found")
    root = Path(__file__).resolve().parent.parent
    source = (root / "lib/git-workspace-window.luau").read_text()
    fmt = (root / "lib/fmt.luau").read_text()
    source = source.replace('local cli = require("./cli")', 'local cli = test_cli')
    source = source.replace('local fmt = require("./fmt")', 'local fmt = test_fmt')
    source = source.replace('local tern_executable = require("./tern-executable")', 'local tern_executable = function() return "tern" end')
    fixture = r'''
local test_fmt = (function()
__FMT__
end)()
local route, reply, preview_calls
local native = nil
local clients = {{kind = "window", window = ""}, {kind = "cli", window = ""}}
local inventory = {panes = {{pane = 2, cwd = "/outside"}}, clients = clients}
local null = {}
local cx = {
    window_key = function() return "" end,
    hosts = {current = function() return {kind = "local", state = "connected", id = 0, panes = {2}} end},
    session = {
        focused = function() return 1 end,
        panes = function()
            local p = {{pane = 1, tab = 1, block = "tern-projects.panel"}, {pane = 2, tab = 1, kind = "terminal", cwd = "/outside"}}
            if native then table.insert(p, native) end
            return p
        end,
        event = function(_, _, event) reply = event.value end,
    },
    sessions = {list = function() return {{id = 4, name = "Default", host = 0}} end},
    toast = function() end,
}
tern = {
    runtime = {os = "linux"},
    json = {null = null, array = function() return {} end, encode = function(value) return value end, decode = function() return inventory end},
    route = {link = function(fn) route = fn end},
    process = {run = function(_, _, callback) callback({status = 0, stdout = "inventory"}, cx) end},
}
local test_cli = {request = function(payload, callback)
    if payload.op == "git-workspace-get" then
        callback({workspace = {id = payload.id, state = "ready", session = null}}, nil, cx)
    elseif payload.op == "git-workspace-remove-preview" then
        preview_calls += 1
        for _, path in payload.live_cwds do
            if path:sub(1, 10) == "/worktree/" then
                callback({can_remove = false, live_error = "live pane uses workspace worktree"}, nil, cx)
                return
            end
        end
        callback({can_remove = true, confirmation = "safe"}, nil, cx)
    else
        error("unexpected request: " .. payload.op)
    end
end}
local module = (function()
__SOURCE__
end)()
module.start()
local function preview(p)
    native = p
    reply, preview_calls = nil, 0
    route({pane = 1, url = "tern-projects://gitworkspace?action=remove-status&id=workspace-1&nonce=test"}, cx)
    assert(reply, "preview did not reply")
    return reply
end
local function blocked(p, reason)
    local result = preview(p)
    assert(result.ok == false and result.error:find(reason, 1, true), result.error or "unsafe preview allowed")
end
blocked({pane = 3, tab = 1, kind = "file", cwd = "/outside", path = "/worktree/file name"}, "live pane uses workspace worktree")
blocked({pane = 3, tab = 1, kind = "git", cwd = "/outside", path = "/worktree/repo"}, "live pane uses workspace worktree")
blocked({pane = 3, tab = 1, kind = "browser", cwd = "/outside", url = "file:///worktree/file%20name"}, "live pane uses workspace worktree")
blocked({pane = 3, parked = true, kind = "file", cwd = "/outside", path = "/worktree/file name"}, "live pane uses workspace worktree")
blocked({pane = 3, tab = 1, kind = "browser", cwd = "/outside", url = "file://remote/worktree/file"}, "unknown workspace association")
assert(preview_calls == 0, "unresolvable file URL reached removal preview")
blocked({pane = 3, tab = 1, kind = "file", cwd = "/outside"}, "unknown workspace association")
assert(preview({pane = 3, tab = 1, kind = "browser", cwd = "/outside", url = "https://example.com"}).ok == true, "unrelated browser blocked removal")
table.insert(clients, {kind = "window", window = "another"})
blocked(nil, "Close other Tern windows")
print("Native pane removal: 8 cases passed")
'''.replace("__FMT__", fmt).replace("__SOURCE__", source)
    with tempfile.TemporaryDirectory() as temp:
        path = Path(temp) / "regression.luau"
        path.write_text(fixture)
        return subprocess.run([runtime, str(path)], check=False).returncode


if __name__ == "__main__":
    raise SystemExit(main())
