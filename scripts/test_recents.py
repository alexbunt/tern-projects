#!/usr/bin/env python3
"""Exercise the Projects Recents This folder/All scope and chat changes without a model or network."""
import argparse
from pathlib import Path
import shutil
import subprocess
import tempfile


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runtime", default="luau")
    args = parser.parse_args()
    runtime = shutil.which(args.runtime)
    if runtime is None:
        parser.error(f"Luau runtime not found: {args.runtime}")
    root = Path(__file__).resolve().parent.parent
    fixture = r'''
local assertions = 0
local function check(value, message)
    assert(value, message)
    assertions += 1
end
local function node(kind, props, children)
    return {kind = kind, props = props or {}, children = children or {}}
end
local kv = {}
local timers = {}
tern = {
    ui = {node = node, el = node, col = function(children) return node("col", nil, children) end, span = function(text) return node("span", {text = text}) end},
    json = {array = function(value) return value end, null = false, decode = function(value) return value end},
    fs = {exists = function() return true end, write = function() end},
    pane = {list = function() return {{pane = 1}} end},
    plugin = {data = "/tmp/recents-test/plugin"},
    runtime = {os = "linux"},
    getenv = function() return nil end,
    now = function() return 1 end,
    timer = function(ms, fn) table.insert(timers, {ms = ms, fn = fn}); return {cancel = function() end} end,
    kv = {get = function(key) return kv[key] end, set = function(key, value) kv[key] = value end},
}
local global_recent = {{uid = "all-1", title = "All one"}, {uid = "all-2", title = "All two"}}
local scoped_recent = {{uid = "repo-1", title = "Repo one"}}
local projects, snapshot_error = {}, nil
local git_workspaces = {}
local calls, pending = {}, {}
local modules = {picker = {}, resume = {}, ["tern-executable"] = function() return "tern" end}
modules.cli = {
    status = function() return nil end,
    run = function(_, _, cb) if cb then cb({}) end end,
    request = function(payload, cb) table.insert(calls, payload); table.insert(pending, {payload = payload, cb = cb}) end,
}
local function require(path)
    local name = string.match(path, "([^/]+)$")
    return assert(modules[name], "unknown fixture dependency: " .. path)
end
__MODULES__
local panel = modules.panel
local function answer(job)
    local p = job.payload
    if p.op == "snapshot" then
        if snapshot_error then job.cb(nil, snapshot_error); return end
        job.cb({projects = projects, settings = {}, pinned = {}, recent = if p.recent_cwd then table.clone(scoped_recent) else table.clone(global_recent)}, nil)
    elseif p.op == "git-workspace-list" then
        job.cb({workspaces = git_workspaces}, nil)
    elseif p.op == "git-workspace-create" then
        local w = {id = p.id, project_id = p.project_id, name = p.name, state = "incomplete", error = "Second Git worktree failed", chats = {}}
        table.insert(git_workspaces, w)
        job.cb({workspace = w}, nil)
    elseif p.op == "git-workspace-rename" or p.op == "git-workspace-retry" then
        for _, w in git_workspaces do
            if w.id == p.id then
                if p.name then w.name = p.name else w.state = "ready"; w.error = nil end
                job.cb({workspace = w}, nil); return
            end
        end
        error("Unknown workspace")
    elseif p.op == "git-workspace-launch-plan" then
        job.cb({cwd = "/worktree/site", command = "codex --cd '/worktree/site'", warnings = {}}, nil)
    elseif p.op == "git-workspace-resume-plan" then
        job.cb({cwd = "/worktree/site", command = "codex resume chat-a", warnings = {"Reduced scope warning"}}, nil)
    elseif p.op == "chat-rename" then
        job.cb({ok = true, title = if p.title ~= "" then p.title else nil}, nil)
    else
        job.cb({}, nil)
    end
end
local function settle()
    local job = table.remove(pending, 1)
    if job then answer(job) end
end
local function flush()
    local count = 0
    while #pending > 0 do
        count += 1
        assert(count < 200, "unexpected request loop")
        settle()
    end
end
local opened, runs, copied = {}, {}, {}
modules.cli.run = function(args, _, cb) table.insert(runs, args); if cb then cb({}) end end
local cx = {pane = 1, render = function() end, frame = function() end, toast = function() end, open = function(_, url) table.insert(opened, url) end, copy = function(_, text) table.insert(copied, text) end}
local function action(s, act, value)
    panel.event(s, {ev = "action", act = act, value = value}, cx)
end
local function last_snapshot()
    for i = #calls, 1, -1 do if calls[i].op == "snapshot" then return calls[i] end end
end
local function uids(list)
    local out = {}
    for _, chat in list do table.insert(out, chat.uid) end
    return table.concat(out, ",")
end
local function shows(s, uid) return s.rows["recent:" .. uid] ~= nil end
local function note(s, key) return s.rows[key] and s.rows[key].ref.label end
local function start(saved)
    return panel.init(cx, {"projects", "/tmp/recents/repo"}, saved)
end
-- A new panel waits for its first snapshot instead of showing the previous scope.
local s = start(nil)
check(s.recent_filter == "folder", "Recents defaults to This folder")
check(#s.recent == 0 and note(s, "recent:wait") == "Loading chats…", "a new panel shows a loading state")
flush()
check(last_snapshot().recent_cwd == "/tmp/recents/repo", "This folder scopes the snapshot to the panel path")
check(uids(s.recent) == "repo-1", "This folder shows only its chats")
check(shows(s, "repo-1") and not shows(s, "all-1"), "This folder rows come from the folder list")
-- Switching scope drops the old rows at once and shows the loading state.
action(s, "recent", "all")
check(#s.recent == 0 and note(s, "recent:wait") == "Loading chats…", "switching scope shows a loading state")
check(not shows(s, "repo-1"), "the previous scope's chats are not shown while loading")
flush()
check(s.recent_filter == "all", "All is selected")
check(last_snapshot().recent_cwd == nil, "All sends the global snapshot without a folder")
check(uids(s.recent) == "all-1,all-2", "All keeps the unchanged newest-first list")
check(shows(s, "all-1") and not shows(s, "repo-1"), "All replaces the folder rows")
check(kv["recents-filter:v2"] == "all", "the choice is remembered outside the panel state")
-- A reopened panel has no saved state and still keeps All.
local reopened = start(nil)
check(reopened.recent_filter == "all", "reopening the panel keeps All")
flush()
check(last_snapshot().recent_cwd == nil, "the reopened panel requests the global list")
check(uids(reopened.recent) == "all-1,all-2", "the reopened panel lists every folder")
-- Saved panel state still wins over the remembered choice.
local saved_folder = start({recents = "folder"})
check(saved_folder.recent_filter == "folder", "saved panel state restores its own scope")
flush()
check(last_snapshot().recent_cwd == "/tmp/recents/repo", "the restored scope decides the request")
-- Values written under the old All default are not read back.
kv["recents-filter:v2"] = nil
kv["recents-filter:v1"] = "all"
local legacy = start({recent_filter = "all"})
check(legacy.recent_filter == "folder", "old automatic All values fall back to This folder")
flush()
-- An empty folder says so instead of showing chats from elsewhere.
local folder = start({recents = "folder"})
check(#folder.recent == 0 and note(folder, "recent:wait") == "Loading chats…", "a restored folder waits for its own list")
flush()
scoped_recent = {}
action(folder, "reload"); flush()
check(note(folder, "recent:none") == "No chats in this folder yet", "an empty folder shows its empty state")
-- A different panel path follows the scope, and the saved state carries it across reload.
scoped_recent = {{uid = "other-1", title = "Other one"}}
action(folder, "open=projects:/tmp/recents/other")
check(#folder.recent == 0 and note(folder, "recent:wait") == "Loading chats…", "a new panel path drops the old folder's rows")
flush()
check(last_snapshot().recent_cwd == "/tmp/recents/other", "changing the panel path scopes This folder to it")
check(uids(folder.recent) == "other-1", "changing the panel path refreshes the folder list")
local carried = panel.save(folder)
check(carried.ctx_cwd == "/tmp/recents/other", "the panel saves the path it was retargeted to")
local retargeted = start(carried)
check(retargeted.ctx_cwd == "/tmp/recents/other", "a reloaded panel restores the retargeted path")
flush()
check(last_snapshot().recent_cwd == "/tmp/recents/other", "the restored path scopes the snapshot")
check(uids(retargeted.recent) == "other-1", "the restored path lists its own chats")
-- A superseded scope's response never replaces the current scope's rows.
action(retargeted, "recent", "all")          -- request 1: all
local stale = table.remove(pending, 1)
scoped_recent = {{uid = "fresh-1", title = "Fresh one"}}
action(retargeted, "recent", "folder")       -- request 2: folder
local fresh = table.remove(pending, 1)
stale.cb({projects = {}, settings = {}, pinned = {}, recent = {{uid = "stale-1"}}}, nil)
check(#retargeted.recent == 0 and not shows(retargeted, "stale-1"), "a superseded scope's response is ignored")
fresh.cb({projects = {}, settings = {}, pinned = {}, recent = {{uid = "fresh-1"}}}, nil)
check(uids(retargeted.recent) == "fresh-1", "the current scope's response applies")
-- Switching away and back before either answer lands stays loading through later rebuilds.
action(retargeted, "recent", "all")
action(retargeted, "recent", "folder")
action(retargeted, "mode", "projects")
check(note(retargeted, "recent:wait") == "Loading chats…", "switching back before either answer lands stays loading after a rebuild")
flush()
check(uids(retargeted.recent) == "fresh-1", "the folder's own answer then replaces the loading state")
-- A failed snapshot shows an error and never the previous list.
snapshot_error = "backend unavailable"
action(retargeted, "reload")
flush()
check(retargeted.error == "backend unavailable", "the failure is reported")
check(#retargeted.recent == 0 and not shows(retargeted, "fresh-1"), "a failed reload drops the old rows")
check(note(retargeted, "recent:wait") == "Couldn't load chats", "the recents area reports the failure instead of chats")
snapshot_error = nil
action(retargeted, "reload"); flush()
check(uids(retargeted.recent) == "fresh-1", "a later successful snapshot recovers")
-- Changing scope keeps the page that holds the Recents header and its toggle.
projects = {}
for i = 1, 160 do projects[i] = {id = tostring(i), name = "P" .. i, icon = "folder", folders = {"/tmp/p" .. i}, count = 0} end
action(retargeted, "reload"); flush()
local index = table.find(retargeted.order, "h:recent")
check(index ~= nil, "the Recents header is in the list")
local recents_page = math.floor((index - 1) / 150)
check(recents_page > 0, "the fixture puts Recents on a later page")
retargeted.page = recents_page
action(retargeted, "recent", if retargeted.recent_filter == "folder" then "all" else "folder")
check(retargeted.page == recents_page, "changing scope keeps the Recents page visible")
flush()
check(retargeted.page == recents_page, "the Recents page stays visible after the snapshot lands")
-- The followed terminal's folder retargets the panel in place.
local function follow(s, path) panel.event(s, {ev = "action", id = "main", act = "follow-cwd", value = path}, cx) end
if retargeted.recent_filter ~= "folder" then action(retargeted, "recent", "folder"); flush() end
scoped_recent = {{uid = "cd-1", title = "After cd"}}
retargeted.page = recents_page
retargeted.menu = {ids = {"refresh"}, selected = "refresh"}
retargeted.editor = modules["project-editor"].new({name = "", folders = {}})
follow(retargeted, "/tmp/recents/cd")
check(retargeted.ctx_cwd == "/tmp/recents/cd", "the followed terminal's folder retargets the panel")
check(retargeted.menu ~= nil and retargeted.mode == "projects", "following a folder keeps the open menu and the mode")
check(retargeted.editor ~= nil, "following a folder leaves an open dialog alone")
retargeted.editor = nil
flush()
check(last_snapshot().recent_cwd == "/tmp/recents/cd", "This folder follows the terminal's folder")
check(uids(retargeted.recent) == "cd-1", "the followed folder's chats replace the old ones")
check(retargeted.page == recents_page, "following a folder keeps the Recents page")
local count = #calls
follow(retargeted, "/tmp/recents/cd")
follow(retargeted, "")
check(#calls == count and retargeted.ctx_cwd == "/tmp/recents/cd", "the same or an unknown folder changes nothing")
-- A selected chat from the old folder and its row menu leave with it; the page stays.
check(retargeted.rows["recent:cd-1"] ~= nil, "the fixture shows the followed folder's chat")
retargeted.sel = "recent:cd-1"
retargeted.menu = {target = "recent:cd-1", ids = {"resume"}, selected = "resume"}
scoped_recent = {{uid = "cd-2", title = "Next folder"}}
follow(retargeted, "/tmp/recents/cd2")
check(retargeted.menu == nil and retargeted.sel == nil, "the old folder's selected chat and its row menu are dropped")
flush()
check(retargeted.page == recents_page and uids(retargeted.recent) == "cd-2", "a selected chat from the old folder does not move the page")
action(retargeted, "recent", "all"); flush()
count = #calls
follow(retargeted, "/tmp/recents/elsewhere")
check(retargeted.ctx_cwd == "/tmp/recents/elsewhere" and #calls == count, "with All the folder only relabels the panel")
check(panel.save(retargeted).ctx_cwd == "/tmp/recents/elsewhere", "a followed folder survives reload")
-- Search's folder scopes follow too, from their first page.
action(retargeted, "open=search:"); flush()
action(retargeted, "scope", "workspace"); flush()
retargeted.offset = 40
follow(retargeted, "/tmp/recents/search"); flush()
check(retargeted.offset == 0 and runs[#runs][5] == "/tmp/recents/search", "Worktree search follows the terminal's folder")
-- Refresh asks the window for the followed folder again.
table.clear(opened)
action(retargeted, "refresh"); flush()
check(table.find(opened, "tern-projects://follow?") ~= nil, "Refresh asks the window for the followed folder")
-- A chat change that lands quickly never flashes the busy banner above the list.
local function busy_banner(s)
    for _, child in panel.view(s, cx).main.children do
        if child.props.key == "busy" then return true end
    end
    return false
end
local function fire(list) for _, t in list do t.fn() end end
scoped_recent = {{uid = "keep-1", title = "Keep one"}}
local changes = start({recents = "folder"})
flush()
table.clear(timers)
action(changes, "archive", "recent:keep-1")
check(changes.busy and not busy_banner(changes), "a change in flight does not push the list down at once")
fire(timers)
check(busy_banner(changes), "a change still running after the delay shows the busy banner")
flush()
check(not changes.busy and not busy_banner(changes), "the banner leaves once the change lands")
table.clear(timers)
action(changes, "pin", "recent:keep-1")
flush()
local earlier = table.clone(timers)
action(changes, "unpin", "recent:keep-1")
fire(earlier)
check(changes.busy and not busy_banner(changes), "an earlier change's delay never shows the banner for the next change early")
flush()
-- F2 renames the selected chat: typing replaces the selected name, Enter saves it trimmed.
local function key(s, k) return panel.key(s, k, cx) end
local function renames()
    local out = {}
    for _, call in calls do if call.op == "chat-rename" then table.insert(out, call.uid .. "=" .. call.title) end end
    return table.concat(out, ",")
end
scoped_recent = {{uid = "name-1", agent = "omp", title = "Harness title"}}
local naming = start({recents = "folder"})
flush()
naming.sel = "recent:name-1"
key(naming, {name = "f2"})
check(naming.confirm and naming.confirm.kind == "rename" and naming.confirm.field.text == "Harness title", "F2 opens Rename with the chat's name")
check(#naming.confirm.buttons == 2, "a chat without a name of its own offers no original-name button")
key(naming, {name = "escape"})
check(naming.confirm == nil and renames() == "", "Esc closes Rename without saving")
key(naming, {name = "f2"})
key(naming, {name = "x", text = "  New"})
key(naming, {name = "space", text = " "})
key(naming, {name = "n", text = "name "})
check(naming.confirm.field.text == "  New name ", "typing replaces the selected name")
key(naming, {name = "enter"})
flush()
check(renames() == "name-1=New name", "Enter saves the trimmed name")
check(naming.confirm == nil, "the dialog closes once the name is saved")
-- A renamed chat can go back to its harness title; an unchanged name sends nothing.
scoped_recent = {{uid = "name-1", agent = "omp", title = "New name", original_title = "Harness title"}}
action(naming, "reload"); flush()
naming.sel = "recent:name-1"
action(naming, "rename…", modules.fmt.pct("recent:name-1"))
local reset = false
for _, b in naming.confirm.buttons do reset = reset or b.id == "rename-reset" end
check(reset, "a renamed chat offers Use original name")
key(naming, {name = "enter"})
check(naming.confirm == nil and renames() == "name-1=New name", "saving the same name sends nothing")
key(naming, {name = "f2"})
-- ⌃C and ⌃X take the selected name; ⌃V asks Tern to paste, which comes back as a paste key.
table.clear(opened)
key(naming, {name = "c", ctrl = true})
check(copied[#copied] == "New name" and naming.confirm.field.text == "New name", "⌃C copies the selected name")
key(naming, {name = "v", ctrl = true})
check(table.find(opened, "tern-projects://paste?") ~= nil and naming.confirm.field.text == "New name", "⌃V asks Tern to paste")
key(naming, {name = "paste", text = "Pasted"})
check(naming.confirm.field.text == "Pasted", "the paste replaces the selected name")
key(naming, {name = "a", ctrl = true})
key(naming, {name = "x", ctrl = true})
check(copied[#copied] == "Pasted" and naming.confirm.field.text == "", "⌃X cuts the selected name")
action(naming, "confirm", "rename-reset")
flush()
check(renames() == "name-1=New name,name-1=", "Use original name clears the name")

-- Workspace selection is navigation, not a harness launch or new tab.
projects = {{id = "p1", name = "Site", folders = {"/source/site"}}}
local w = {id = "ws-site-tree", project_id = "p1", name = "Website", state = "ready",
    primary_dir = "/worktree/site", mapped_dirs = {"/worktree/site"}, chats = {"chat-a"}}
git_workspaces = {w}
local tree = start(nil); flush()
local wk = "workspace:" .. w.id
local function bridge_reply(s, route, status)
    for i = #opened, 1, -1 do
        local url = opened[i]
        if string.find(url, "gitworkspace?action=" .. route .. "&", 1, true) then
            status.nonce = string.match(url, "nonce=([^&]+)")
            action(s, "git-workspace-result", status)
            return url
        end
    end
    error("Missing window action " .. route)
end
local function last_call(op)
    for i = #calls, 1, -1 do if calls[i].op == op then return calls[i] end end
end
check(tree.rows[wk].parent == "project:p1" and tree.rows[wk .. ":chat-a"] == nil, "Git workspace is nested under its project; chats start folded")
table.clear(opened)
local before = #calls
action(tree, "activate", wk)
check(#opened == 1 and string.find(opened[1], "action=switch", 1, true) and #calls == before, "single click sends switch alone")
bridge_reply(tree, "switch", {ok = true, workspace_id = w.id})
bridge_reply(tree, "status", {ok = true, active = true, workspace_id = w.id})
flush()
action(tree, "workspace-show-chats", wk)
local second = start(nil); flush()
check(second.rows[wk .. ":chat-a"] ~= nil, "new sidebar inherits workspace expansion")
action(tree, "workspace-hide-chats", wk)
action(second, "git-workspace-changed", {})
flush()
check(second.rows[wk .. ":chat-a"] == nil, "existing sidebar adopts shared workspace collapse")
action(tree, "workspace-create", "project:p1")
panel.event(tree, {ev = "edit", id = "layer.confirm:workspace-name.body.name", from = 0, to = 0, cursor = 10, text = "Experiment"}, cx)
action(tree, "confirm", "workspace-name-save")
flush()
local created = last_call("git-workspace-create")
check(created and created.project_id == "p1" and created.name == "Experiment" and created.id:match("^[a-z0-9-]+$"), "Create supplies project association and stable ID")
local created_key = "workspace:" .. created.id
check(tree.rows[created_key].ref.state == "incomplete", "partial create stays visible in the tree")
action(tree, "workspace-retry", created_key); flush()
check(last_call("git-workspace-retry").id == created.id and tree.rows[created_key].ref.state == "ready", "retry reuses the incomplete workspace identity")
action(tree, "workspace-rename", wk)
modules.textfield.set(tree.confirm.field, "Renamed")
action(tree, "confirm", "workspace-name-save"); flush()
check(last_call("git-workspace-rename").id == w.id and tree.rows[wk].ref.primary_dir == "/worktree/site" and tree.rows[wk].ref.name == "Renamed", "rename sends only ID and label, preserving worktree identity")
action(tree, "workspace-new-tab", wk)
check(string.find(opened[#opened], "action=new-tab", 1, true), "new tab delegates to native window route")
action(tree, "workspace-new-chat", wk)
tree.settings.default_harness = "codex"
bridge_reply(tree, "status", {ok = true, active = true, workspace_id = w.id})
check(last_call("git-workspace-launch-plan").id == w.id and last_call("git-workspace-launch-plan").cwd == nil, "workspace launch planning cannot substitute source cwd")
flush()
local function launch_claim()
    local token = string.match(opened[#opened], "/launch%?n=(.*)")
    return token and kv["launch:" .. token]
end
local claim = launch_claim()
check(claim and claim.git_workspace_id == w.id and claim.cwd == "/worktree/site", "window claim binds the launch to the workspace and mapped cwd")
action(tree, "workspace-focus", wk)
bridge_reply(tree, "status", {ok = true, active = true, workspace_id = w.id, panes = {{pane = 143, kind = "agent", title = "Live Codex", cwd = "/worktree/site"}}})
action(tree, "choose")
check(string.find(opened[#opened], "action=focus&", 1, true) and string.find(opened[#opened], "pane=143", 1, true), "focus targets the selected verified live pane")
action(tree, "workspace-resume", wk); action(tree, "choose")
bridge_reply(tree, "status", {ok = true, active = true, workspace_id = w.id, panes = {{pane = 143, kind = "agent"}}})
check(not last_call("git-workspace-resume-plan"), "a live agent blocks starting a potential duplicate")
action(tree, "workspace-resume", wk); action(tree, "choose")
bridge_reply(tree, "status", {ok = true, active = true, workspace_id = w.id, panes = {}})
flush()
check(last_call("git-workspace-resume-plan").uid == "chat-a" and tree.confirm.kind == "workspace-resume", "resume selects associated chat and warns before launch")
action(tree, "confirm", "workspace-resume-accept")
claim = launch_claim()
check(claim and claim.git_workspace_id == w.id and claim.resuming and claim.command == "codex resume chat-a", "resume uses the verified command unchanged")
w.session = {id = "7", name = "owned-session"}
action(tree, "workspace-close", wk)
action(tree, "confirm", "workspace-close-accept")
check(string.find(opened[#opened], "action=close&", 1, true) and string.find(opened[#opened], "confirmation=7%3Aowned-session", 1, true), "closing verifies exact session binding, independently of removal")
w.session = nil

local function has_text(nodes, phrase)
    for _, n in nodes or {} do
        local text = n.props and n.props.text
        if type(text) == "string" and string.find(text, phrase, 1, true) then return true end
        if has_text(n.children, phrase) then return true end
    end
    return false
end
local removal = {workspace = w, can_remove = true, repositories = {{
    path = "/worktree/site", branch = "workspace/site", dirty = false, commits_since_base = 3, outgoing = 2, publication = "unknown", ignored = 3,
}}}
action(tree, "workspace-remove", wk)
bridge_reply(tree, "remove-status", {ok = false, error = "A live pane uses this worktree", workspace_id = w.id, preview = removal})
check(#tree.confirm.buttons == 1 and has_text(tree.confirm.body, "A live pane"), "live pane refusal prevents removal confirmation")
action(tree, "confirm", "cancel")
action(tree, "workspace-remove", wk)
bridge_reply(tree, "remove-status", {ok = true, workspace_id = w.id, preview = removal, confirmation = "fresh value"})
check(has_text(tree.confirm.body, "not verified") and has_text(tree.confirm.body, "3 ignored files"), "confirmation warns about publication and ignored file loss")
check(has_text(tree.confirm.body, "3 commits since workspace base") and has_text(tree.confirm.body, "2 commits ahead of last fetched upstream"), "status distinguishes base commits from stale upstream comparison")
action(tree, "confirm", "workspace-remove-accept")
check(string.find(opened[#opened], "action=remove&", 1, true) and string.find(opened[#opened], "confirmation=fresh%20value", 1, true)
    and not last_call("git-workspace-remove"), "removal submits the fresh window token to the revalidation route, not to CLI")

print("Recents and Git workspace UI: " .. tostring(assertions) .. " assertions passed (no model or network)")
'''
    names = ("textfield", "fmt", "input", "ui", "project-editor", "picker", "resume", "chat-launch", "workspaces", "git-workspace-panel", "panel")
    modules = []
    for name in names:
        path = root / ("blocks/panel.luau" if name == "panel" else f"lib/{name}.luau")
        source = path.read_text(encoding="utf-8")
        modules.append(f'modules["{name}"] = (function()\n{source}\nend)()')
    fixture = fixture.replace("__MODULES__", "\n".join(modules))
    with tempfile.TemporaryDirectory(prefix="recents-") as directory:
        file = Path(directory) / "recents.luau"
        file.write_text(fixture, encoding="utf-8")
        return subprocess.run([runtime, str(file)], check=False).returncode


if __name__ == "__main__":
    raise SystemExit(main())
