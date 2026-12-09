#!/usr/bin/env python3
"""Exercise stacked sidebar pairing (Projects on top, native GitGraph directly below)."""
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
    source = (Path(__file__).resolve().parent.parent / "lib/git-dock.luau").read_text()
    fixture = r'''
local assertions = 0
local function check(value, message)
    assert(value, message)
    assertions += 1
end

local PANEL = "tern-projects.panel"
local shared_kv = {}
local next_id = 900

local function make_env(win_key)
    local hooks, timers = {}, {}
    local panes, focused_id = {}, nil
    local toasts, closed, moves, opened = {}, {}, {}, {}
    local git_repo_behavior, git_open_behavior = nil, nil
    local deferred_opens = nil
    local layout_by_tab = {}
    local host_kind = "local"

    local function find(id)
        for i, p in panes do
            if p.pane == id then return p, i end
        end
        return nil, nil
    end

    local function remove(id)
        local _, i = find(id)
        if i then table.remove(panes, i) end
    end

    local cx
    cx = {
        window_key = function() return win_key end,
        hosts = { current = function() return { kind = host_kind } end },
        toast = function(_, level, text, sub) table.insert(toasts, { level = level, text = text, sub = sub }) end,
        session = {
            panes = function() return panes end,
            focused = function() return focused_id end,
            layout = function(_, tab) return layout_by_tab[tab] end,
        },
        layout = {
            focus = function(_, id) focused_id = id end,
            move = function(_, a, b, dir, reveal)
                table.insert(moves, { a = a, b = b, dir = dir, reveal = reveal })
                local p = find(b)
                if p and p.tab and dir == "down" then
                    layout_by_tab[p.tab] = { tab = p.tab, root = { split = "right", [1] = { pane = 10 }, [2] = { split = "down", [1] = { pane = b }, [2] = { pane = a } } } }
                end
                return true
            end,
            close = function(_, id)
                table.insert(closed, id)
                remove(id)
            end,
        },
        git = {
            repo = function(_, target)
                return {
                    next = function(_, fn)
                        local repo, err = git_repo_behavior(target)
                        fn(repo, err, cx)
                    end,
                }
            end,
            open = function(_, repo, opts)
                return {
                    next = function(_, fn)
                        local gid, err = git_open_behavior(repo, opts)
                        if deferred_opens then
                            table.insert(deferred_opens, function() fn(gid, err, cx) end)
                        else
                            fn(gid, err, cx)
                        end
                    end,
                }
            end,
        },
    }

    git_repo_behavior = function(target)
        if target == "/tmp/not-a-repo" or string.sub(target, 1, 12) == "/tmp/nogit/" then
            return nil, "not a git repository"
        end
        local root = string.match(target, "^(/repo/[^/]+)") or target
        return { root = root, branch = "main" }, nil
    end

    git_open_behavior = function(repo, opts)
        next_id += 1
        local gid = next_id
        local f = find(focused_id)
        local tab = f and f.tab or 1
        table.insert(opened, { git = gid, root = repo.root, how = opts and opts.how })
        table.insert(panes, { pane = gid, kind = "git", tab = tab, path = repo.root })
        focused_id = gid
        -- Simulate Tern placing it elsewhere initially so git-dock verifies and moves it directly below panel.
        layout_by_tab[tab] = { tab = tab, root = { split = "right", [1] = { pane = f and f.pane or 10 }, [2] = { pane = gid } } }
        return gid, nil
    end

    tern = {
        kv = {
            get = function(k) return shared_kv[k] end,
            set = function(k, v) shared_kv[k] = v end,
        },
        on = function(name, fn) hooks[name] = fn end,
        timer = function(_ms, fn) table.insert(timers, fn) end,
    }

    local mod = (function()
__SOURCE__
    end)()
    mod.start(PANEL)

    local function tick()
        local due = timers
        timers = {}
        for _, fn in due do fn(cx) end
    end

    return {
        mod = mod,
        cx = cx,
        hooks = hooks,
        tick = tick,
        panes = panes,
        find = find,
        toasts = toasts,
        closed = closed,
        moves = moves,
        opened = opened,
        set_focus = function(id) focused_id = id end,
        get_focus = function() return focused_id end,
        set_repo_behavior = function(fn) git_repo_behavior = fn end,
        set_open_behavior = function(fn) git_open_behavior = fn end,
        set_layout = function(tab, l) layout_by_tab[tab] = l end,
        defer_open_callbacks = function()
            deferred_opens = {}
            return function()
                while #deferred_opens > 0 do table.remove(deferred_opens, 1)() end
                deferred_opens = nil
            end
        end,
        git_open_raw = function(fn) cx.git.open = fn end,
    }
end

-- 1. auto_open opens GitGraph directly below Projects, moves it down if needed, and keeps focus on Projects.
local e = make_env("w1")
table.insert(e.panes, { pane = 10, kind = "terminal", tab = 1, cwd = "/repo/alpha" })
table.insert(e.panes, { pane = 11, kind = "plugin", block = PANEL, tab = 1, cwd = "/repo/alpha" })
e.set_focus(11)
e.tick()

e.mod.auto_open(e.cx, 11, "/repo/alpha", 10)
local g1 = e.mod.git_for(e.cx, 11)
check(g1 ~= nil, "auto_open paired a GitGraph below Projects")
check(e.mod.is_paired(g1) == true and e.mod.is_paired(10) == false, "is_paired flags only paired GitGraph")
check(#e.moves == 1 and e.moves[1].a == g1 and e.moves[1].b == 11 and e.moves[1].dir == "down", "moved GitGraph directly below Projects")
check(e.get_focus() == 11, "auto_open kept focus on Projects")
for _, p in e.panes do
    check(not p.parked and p.tab ~= nil, "zero parked panes exist")
end

-- 2. Explicit toggle on the SAME repo closes the paired GitGraph and returns focus to Projects.
e.mod.toggle(e.cx, 11, "/repo/alpha", 10)
check(e.find(g1) == nil and e.mod.git_for(e.cx, 11) == nil, "toggling same repo hides bottom GitGraph")
check(e.find(11) ~= nil and e.get_focus() == 11, "Projects stayed open and focused")

-- 3. Explicit toggle re-opens GitGraph below Projects and focuses GitGraph; retargeting to another repo replaces bottom GitGraph.
e.mod.toggle(e.cx, 11, "/repo/alpha", 10)
local g2 = e.mod.git_for(e.cx, 11)
check(g2 ~= nil and e.get_focus() == g2, "explicit toggle opens GitGraph below and focuses it")

e.mod.toggle(e.cx, 11, "/repo/beta", 10)
local g3 = e.mod.git_for(e.cx, 11)
check(g3 ~= nil and g3 ~= g2 and e.find(g2) == nil, "toggling a different repo replaces the bottom GitGraph")

-- 4. Closing Projects automatically closes its paired GitGraph.
e.cx.layout:close(11)
e.hooks.pane_closed({ pane = 11 }, e.cx)
check(e.find(g3) == nil and e.mod.is_paired(g3) == false, "closing Projects closes its paired GitGraph")

-- 5. Non-Git folder: auto_open stays silent, explicit toggle shows info toast.
table.insert(e.panes, { pane = 12, kind = "plugin", block = PANEL, tab = 1, cwd = "/tmp/not-a-repo" })
e.set_focus(12)
e.mod.auto_open(e.cx, 12, "/tmp/not-a-repo", 10)
check(#e.toasts == 0 and e.mod.git_for(e.cx, 12) == nil, "auto_open is silent on non-git folder")
e.mod.toggle(e.cx, 12, "/tmp/not-a-repo", 10)
check(#e.toasts == 1 and e.toasts[1].text == "Not a Git repository", "explicit toggle warns on non-git folder")

-- 6. Pre-existing manual GitGraph is never hijacked or closed.
table.insert(e.panes, { pane = 975, kind = "git", tab = 1, path = "/repo/alpha" })
e.set_open_behavior(function(_repo, _opts)
    e.set_focus(975)
    return 975, nil
end)
e.mod.auto_open(e.cx, 12, "/repo/alpha", 10)
check(e.mod.git_for(e.cx, 12) == nil and e.mod.is_paired(975) == false, "pre-existing manual GitGraph is not hijacked")

-- 7. Reload + multi-window KV isolation.
local w1 = make_env("winA")
table.insert(w1.panes, { pane = 101, kind = "terminal", tab = 1, cwd = "/repo/a" })
table.insert(w1.panes, { pane = 102, kind = "plugin", block = PANEL, tab = 1, cwd = "/repo/a" })
w1.set_focus(102)
w1.tick()
w1.mod.auto_open(w1.cx, 102, "/repo/a", 101)
local w1_git = w1.mod.git_for(w1.cx, 102)
check(w1_git ~= nil, "winA paired GitGraph")

local w2 = make_env("winB")
table.insert(w2.panes, { pane = 201, kind = "terminal", tab = 1, cwd = "/repo/b" })
w2.set_focus(201)
w2.tick()
check(shared_kv["git-dock:v1"] ~= nil and shared_kv["git-dock:v1"]["winA"] ~= nil, "winB prune preserves winA KV bucket")

local w1_reloaded = make_env("winA")
table.insert(w1_reloaded.panes, { pane = 101, kind = "terminal", tab = 1, cwd = "/repo/a" })
table.insert(w1_reloaded.panes, { pane = 102, kind = "plugin", block = PANEL, tab = 1, cwd = "/repo/a" })
table.insert(w1_reloaded.panes, { pane = w1_git, kind = "git", tab = 1, path = "/repo/a" })
w1_reloaded.tick()
check(w1_reloaded.mod.git_for(w1_reloaded.cx, 102) == w1_git and w1_reloaded.mod.is_paired(w1_git), "reload restores paired GitGraph tracking")
check(w1_reloaded.mod.close_for_panel(w1_reloaded.cx, 102) == true and w1_reloaded.find(w1_git) == nil, "close_for_panel closes paired GitGraph after reload")

-- 8. Terminal cd following: same repo subdir is no-op, different repo switches, non-git hides silently,
--    re-entering a repo reopens, and terminal focus is always preserved.
local f = make_env("wFollow")
table.insert(f.panes, { pane = 301, kind = "terminal", tab = 1, cwd = "/repo/alpha" })
table.insert(f.panes, { pane = 302, kind = "plugin", block = PANEL, tab = 1, cwd = "/repo/alpha" })
f.set_focus(302)
f.tick()
f.mod.auto_open(f.cx, 302, "/repo/alpha", 301)
local fg1 = f.mod.git_for(f.cx, 302)
check(fg1 ~= nil, "initial auto_open paired GitGraph for follow test")
f.set_focus(301)
local opens_before = #f.opened
f.mod.follow(f.cx, 302, "/repo/alpha/sub/dir", 301)
check(f.mod.git_for(f.cx, 302) == fg1 and #f.opened == opens_before and f.get_focus() == 301, "cd inside same repo keeps existing GitGraph and terminal focus")
f.mod.follow(f.cx, 302, "/repo/beta", 301)
local fg2 = f.mod.git_for(f.cx, 302)
check(fg2 ~= nil and fg2 ~= fg1 and f.find(fg1) == nil and f.get_focus() == 301, "cd to another repo swaps GitGraph and preserves terminal focus")
f.mod.follow(f.cx, 302, "/tmp/not-a-repo", 301)
check(f.mod.git_for(f.cx, 302) == nil and f.find(fg2) == nil and #f.toasts == 0 and f.get_focus() == 301, "cd to non-git folder silently closes GitGraph without stealing focus")
check(f.mod.is_dismissed(302) == false, "auto-closing on non-git folder does not mark panel dismissed")
f.mod.follow(f.cx, 302, "/repo/alpha", 301)
local fg3 = f.mod.git_for(f.cx, 302)
check(fg3 ~= nil and f.get_focus() == 301, "cd back into a git repo silently reopens GitGraph below Projects")

-- 9. Manual close or toggle-off marks panel dismissed so later cd/focus does not pop GitGraph back open.
f.cx.layout:close(fg3)
f.hooks.pane_closed({ pane = fg3 }, f.cx)
check(f.mod.is_dismissed(302) == true, "manually closing paired GitGraph marks panel dismissed")
f.mod.follow(f.cx, 302, "/repo/beta", 301)
check(f.mod.git_for(f.cx, 302) == nil, "follow respects manual dismissal")
f.mod.toggle(f.cx, 302, "/repo/beta", 301)
local fg4 = f.mod.git_for(f.cx, 302)
check(fg4 ~= nil and f.mod.is_dismissed(302) == false, "explicit toggle clears dismissal and reopens GitGraph")
f.set_focus(301)
f.mod.follow(f.cx, 302, "/repo/alpha", 301)
local fg5 = f.mod.git_for(f.cx, 302)
check(fg5 ~= nil and fg5 ~= fg4 and f.get_focus() == 301, "follow resumes after explicit toggle reopen")
f.mod.toggle(f.cx, 302, "/repo/alpha", 301)
check(f.mod.git_for(f.cx, 302) == nil and f.mod.is_dismissed(302) == true, "explicit toggle off marks panel dismissed")
f.mod.follow(f.cx, 302, "/repo/beta", 301)
check(f.mod.git_for(f.cx, 302) == nil, "follow respects toggle-off dismissal")

-- 10. Async race: cd to non-git while git:open is in flight closes the stale newly spawned GitGraph.
local r = make_env("wRace")
table.insert(r.panes, { pane = 401, kind = "terminal", tab = 1, cwd = "/tmp/not-a-repo" })
table.insert(r.panes, { pane = 402, kind = "plugin", block = PANEL, tab = 1, cwd = "/tmp/not-a-repo" })
r.set_focus(401)
r.tick()
local deferred_open = nil
r.git_open_raw(function(_, repo, opts)
    return {
        next = function(_, fn)
            deferred_open = function()
                next_id += 1
                local gid = next_id
                table.insert(r.panes, { pane = gid, kind = "git", tab = 1, path = repo.root })
                fn(gid, nil, r.cx)
                return gid
            end
        end,
    }
end)
r.mod.follow(r.cx, 402, "/repo/alpha", 401)
check(deferred_open ~= nil, "in-flight git:open captured")
r.mod.follow(r.cx, 402, "/tmp/not-a-repo", 401)
local stale_gid = deferred_open()
check(r.find(stale_gid) == nil and r.mod.git_for(r.cx, 402) == nil, "superseded git:open closes its stale pane instead of leaking")
check(r.get_focus() == 401, "focus restored to terminal after superseded open")

-- 11. In-place repo upgrade (e.g. `task init` / `git init` without changing cwd):
--     recheck detects the new repo and opens GitGraph while keeping terminal focus;
--     already-paired or manually dismissed panels are skipped with zero repo lookups.
local u = make_env("wInit")
table.insert(u.panes, { pane = 501, kind = "terminal", tab = 1, cwd = "/work/proj" })
table.insert(u.panes, { pane = 502, kind = "plugin", block = PANEL, tab = 1, cwd = "/work/proj" })
u.set_focus(501)
u.tick()
local initialized, repo_calls = false, 0
u.set_repo_behavior(function(target)
    repo_calls += 1
    if initialized then return { root = target, branch = "main" }, nil end
    return nil, "not a git repository"
end)
u.mod.auto_open(u.cx, 502, "/work/proj", 501, 501)
check(u.mod.git_for(u.cx, 502) == nil and #u.toasts == 0, "before task init: non-git stays silent")
u.mod.recheck(u.cx, 502, "/work/proj", 501)
check(u.mod.git_for(u.cx, 502) == nil, "recheck before init stays silent")
initialized = true
u.mod.recheck(u.cx, 502, "/work/proj", 501)
local ug1 = u.mod.git_for(u.cx, 502)
check(ug1 ~= nil and u.get_focus() == 501, "after task init: recheck opens GitGraph below Projects and preserves focus")
local calls_when_paired = repo_calls
u.mod.recheck(u.cx, 502, "/work/proj", 501)
check(repo_calls == calls_when_paired, "recheck is a zero-cost no-op once paired")
u.cx.layout:close(ug1)
u.hooks.pane_closed({ pane = ug1 }, u.cx)
local calls_when_dismissed = repo_calls
u.mod.recheck(u.cx, 502, "/work/proj", 501)
check(repo_calls == calls_when_dismissed and u.mod.git_for(u.cx, 502) == nil, "recheck respects manual dismissal")

-- 12. A manual command arriving before a same-repo follow open settles focuses that pane.
local a = make_env("wOverlap")
table.insert(a.panes, { pane = 601, kind = "terminal", tab = 1, cwd = "/repo/alpha" })
table.insert(a.panes, { pane = 602, kind = "plugin", block = PANEL, tab = 1 })
a.set_focus(601)
local settle_opens = a.defer_open_callbacks()
a.mod.follow(a.cx, 602, "/repo/alpha", 601)
a.mod.toggle(a.cx, 602, "/repo/alpha/subdir", 601)
check(#a.panes == 3, "overlapping opens never show two same-repo Git panes")
settle_opens()
local ag = a.mod.git_for(a.cx, 602)
check(ag ~= nil and a.get_focus() == ag and #a.panes == 3, "manual command focuses the one pending dock pane")
a.mod.toggle(a.cx, 602, "/repo/alpha", 601)
check(a.find(ag) == nil and a.get_focus() == 602, "next manual command closes the dock and focuses Projects")

-- 13. Reload after native placement but before the callback wrote the pair to KV.
local old = make_env("wDroppedCallback")
table.insert(old.panes, { pane = 701, kind = "terminal", tab = 1, cwd = "/repo/alpha" })
table.insert(old.panes, { pane = 702, kind = "plugin", block = PANEL, tab = 1 })
table.insert(old.panes, { pane = 703, kind = "git", tab = 1, path = "/repo/alpha" })
local restored_layout = { tab = 1, root = { split = "right",
    [1] = { split = "down", [1] = { pane = 702 }, [2] = { pane = 704 } },
    [2] = { split = "down", [1] = { pane = 701 }, [2] = { pane = 703 } },
} }
old.set_focus(701)
old.defer_open_callbacks()
old.set_open_behavior(function(repo)
    table.insert(old.panes, { pane = 704, kind = "git", tab = 1, path = repo.root })
    old.set_layout(1, restored_layout)
    return 704, nil
end)
old.mod.follow(old.cx, 702, "/repo/alpha", 701)

local restored = make_env("wDroppedCallback")
for _, pane in old.panes do table.insert(restored.panes, pane) end
restored.set_layout(1, restored_layout)
restored.set_focus(701)
restored.tick()
restored.mod.follow(restored.cx, 702, "/repo/alpha/subdir", 701)
check(restored.mod.git_for(restored.cx, 702) == 704 and #restored.panes == 4 and restored.get_focus() == 701,
    "reload reuses the already-stacked Git pane without opening another or stealing focus")
restored.mod.toggle(restored.cx, 702, "/repo/alpha", 701)
check(restored.find(704) == nil and restored.find(703) ~= nil and restored.get_focus() == 702,
    "toggle closes the restored dock, not the independent same-repo Git pane")

-- 14. A failed native open whose callback is dropped by reload leaves a marker.
local failed = make_env("wEmptyOpen")
table.insert(failed.panes, {pane = 801, kind = "terminal", tab = 1, cwd = "/repo/alpha"})
table.insert(failed.panes, {pane = 802, kind = "plugin", block = PANEL, tab = 1})
table.insert(failed.panes, {pane = 803, kind = "git", tab = 2, path = "/repo/other"})
failed.set_focus(801)
failed.tick()
failed.defer_open_callbacks()
failed.set_open_behavior(function() return nil, "cancelled" end)
failed.mod.follow(failed.cx, 802, "/repo/alpha", 801)
local empty = make_env("wEmptyOpen")
for _, pane in failed.panes do table.insert(empty.panes, pane) end
empty.set_focus(801)
empty.tick()
empty.mod.follow(empty.cx, 802, "/repo/alpha", 801)
check(#empty.panes == 3, "stale marker waits for a fresh pane census before retrying")
empty.tick()
local recovered = empty.mod.git_for(empty.cx, 802)
check(recovered ~= nil and #empty.panes == 4 and empty.find(803) ~= nil and empty.get_focus() == 801, "empty stale marker retries without stealing focus or closing independent panes")
check(shared_kv["git-dock-opening:v1:wEmptyOpen:802"] == nil, "successful recovery clears the marker")

-- A manual request during reconciliation keeps its latest repository and focus intent.
local queued = make_env("wQueuedOpen")
table.insert(queued.panes, {pane = 804, kind = "terminal", tab = 1, cwd = "/repo/alpha"})
table.insert(queued.panes, {pane = 805, kind = "plugin", block = PANEL, tab = 1})
queued.set_focus(804)
queued.tick()
shared_kv["git-dock-opening:v1:wQueuedOpen:805"] = {tab = 1, root = "/repo/alpha", preexisting = {804, 805}}
queued.mod.follow(queued.cx, 805, "/repo/alpha", 804)
queued.mod.toggle(queued.cx, 805, "/repo/beta", 804)
check(#queued.panes == 2, "manual request does not race a scheduled recovery")
queued.tick()
local requested = queued.mod.git_for(queued.cx, 805)
check(requested ~= nil and queued.find(requested).path == "/repo/beta" and queued.get_focus() == requested and #queued.panes == 3,
    "recovery opens the latest requested repository and honors explicit focus")

-- A pane appearing during reconciliation is adopted rather than opened again.
local late = make_env("wLateOpen")
table.insert(late.panes, {pane = 811, kind = "terminal", tab = 1, cwd = "/repo/alpha"})
table.insert(late.panes, {pane = 812, kind = "plugin", block = PANEL, tab = 1})
late.set_focus(811)
late.tick()
shared_kv["git-dock-opening:v1:wLateOpen:812"] = {tab = 1, root = "/repo/alpha", preexisting = {811, 812}}
late.mod.follow(late.cx, 812, "/repo/alpha", 811)
table.insert(late.panes, {pane = 813, kind = "git", tab = 1, path = "/repo/alpha"})
late.set_layout(1, {tab = 1, root = {split = "down", [1] = {pane = 812}, [2] = {pane = 813}}})
late.tick()
check(late.mod.git_for(late.cx, 812) == 813 and #late.panes == 3 and late.get_focus() == 811, "late Git pane is adopted without a duplicate")

-- A new independent Git pane makes ownership uncertain; do not close or duplicate it.
local uncertain = make_env("wUncertainOpen")
table.insert(uncertain.panes, {pane = 821, kind = "terminal", tab = 1, cwd = "/repo/alpha"})
table.insert(uncertain.panes, {pane = 822, kind = "plugin", block = PANEL, tab = 1})
uncertain.set_focus(821)
uncertain.tick()
shared_kv["git-dock-opening:v1:wUncertainOpen:822"] = {tab = 1, root = "/repo/alpha", preexisting = {821, 822}}
uncertain.mod.follow(uncertain.cx, 822, "/repo/alpha", 821)
table.insert(uncertain.panes, {pane = 823, kind = "git", tab = 2, path = "/repo/alpha"})
uncertain.tick()
check(uncertain.find(823) ~= nil and uncertain.mod.git_for(uncertain.cx, 822) == nil and #uncertain.panes == 3,
    "ambiguous new Git pane blocks retry and is never closed")
check(#uncertain.toasts == 1, "ambiguous recovery reports an actionable error")
uncertain.mod.follow(uncertain.cx, 822, "/repo/alpha", 821)
check(#uncertain.toasts == 1, "automatic follow does not repeat the same warning")

-- A newly created pane with unknown kind is not proof that no Git pane exists.
local unknown = make_env("wUnknownOpen")
table.insert(unknown.panes, {pane = 825, kind = "terminal", tab = 1, cwd = "/repo/alpha"})
table.insert(unknown.panes, {pane = 826, kind = "plugin", block = PANEL, tab = 1})
unknown.set_focus(825)
unknown.tick()
shared_kv["git-dock-opening:v1:wUnknownOpen:826"] = {tab = 1, root = "/repo/alpha", preexisting = {825, 826}}
unknown.mod.follow(unknown.cx, 826, "/repo/alpha", 825)
table.insert(unknown.panes, {pane = 827, tab = 1})
unknown.tick()
check(#unknown.panes == 3 and unknown.mod.git_for(unknown.cx, 826) == nil and #unknown.toasts == 1,
    "unknown new pane blocks recovery rather than risking a duplicate")

-- Closing the sidebar invalidates its scheduled recovery.
local cancelled = make_env("wCancelledOpen")
table.insert(cancelled.panes, {pane = 831, kind = "terminal", tab = 1, cwd = "/repo/alpha"})
table.insert(cancelled.panes, {pane = 832, kind = "plugin", block = PANEL, tab = 1})
cancelled.set_focus(831)
cancelled.tick()
shared_kv["git-dock-opening:v1:wCancelledOpen:832"] = {tab = 1, root = "/repo/alpha", preexisting = {831, 832}}
cancelled.mod.follow(cancelled.cx, 832, "/repo/alpha", 831)
cancelled.mod.close_for_panel(cancelled.cx, 832)
cancelled.cx.layout:close(832)
cancelled.tick()
check(#cancelled.panes == 1 and cancelled.mod.git_for(cancelled.cx, 832) == nil, "closed sidebar cancels stale recovery")

-- A stale marker for the old repository is reconciled before retargeting.
local retarget = make_env("wRetargetOpen")
table.insert(retarget.panes, {pane = 841, kind = "terminal", tab = 1, cwd = "/repo/beta"})
table.insert(retarget.panes, {pane = 842, kind = "plugin", block = PANEL, tab = 1})
table.insert(retarget.panes, {pane = 843, kind = "git", tab = 1, path = "/repo/alpha"})
retarget.set_layout(1, {tab = 1, root = {split = "down", [1] = {pane = 842}, [2] = {pane = 843}}})
retarget.set_focus(841)
retarget.tick()
shared_kv["git-dock-opening:v1:wRetargetOpen:842"] = {tab = 1, root = "/repo/alpha", preexisting = {841, 842}}
retarget.mod.follow(retarget.cx, 842, "/repo/beta", 841)
local replacement = retarget.mod.git_for(retarget.cx, 842)
check(replacement ~= nil and retarget.find(843) == nil and retarget.find(replacement).path == "/repo/beta",
    "reconciles an earlier repository before retargeting the dock")

-- An unreadable marker must not permit an unverified second pane.
local unreadable = make_env("wUnreadableOpen")
table.insert(unreadable.panes, {pane = 851, kind = "terminal", tab = 1, cwd = "/repo/alpha"})
table.insert(unreadable.panes, {pane = 852, kind = "plugin", block = PANEL, tab = 1})
unreadable.set_focus(851)
unreadable.tick()
local previous_get = tern.kv.get
tern.kv.get = function(key)
    if key == "git-dock-opening:v1:wUnreadableOpen:852" then error("unavailable") end
    return previous_get(key)
end
unreadable.mod.toggle(unreadable.cx, 852, "/repo/alpha", 851)
tern.kv.get = previous_get
check(#unreadable.panes == 2 and #unreadable.toasts == 1, "unreadable opening marker blocks duplicate and reports the failure")

print("Git dock: " .. tostring(assertions) .. " assertions passed (no window)")
'''.replace("__SOURCE__", source)
    with tempfile.TemporaryDirectory() as tmp:
        file = Path(tmp) / "test.luau"
        file.write_text(fixture)
        return subprocess.run([runtime, str(file)], check=False).returncode


if __name__ == "__main__":
    raise SystemExit(main())
