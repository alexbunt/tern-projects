--!strict
local cli = require("./cli")
local fmt = require("./fmt")
local tern_executable = require("./tern-executable")
local M = {}
local KIND = "tern-projects.panel"
local PREFIX = "git-workspace-"
local NULL = tern.json and tern.json.null
local busy: {[string]: boolean} = {}

local function valid_id(id: any): boolean
	return type(id) == "string" and #id >= 8 and #id <= 64 and id:match("^[a-z0-9-]+$") ~= nil
end

local function prefix(id: string): string
	return PREFIX .. id .. "--"
end

local function owned(name: any, id: string): boolean
	local p = prefix(id)
	return type(name) == "string" and name:sub(1, #p) == p
		and #name == #p + 32 and name:sub(#p + 1):match("^[0-9a-f]+$") ~= nil
end

local function nonce(): string
	return string.format("%08x%08x%08x%08x", math.random(0, 0x3fffffff), math.random(0, 0x3fffffff),
		math.random(0, 0x3fffffff), math.random(0, 0x3fffffff))
end


local function workspace_id(name: string): string?
	local id = name:match("^git%-workspace%-([a-z0-9-]+)%-%-[0-9a-f]+$")
	return if id and valid_id(id) and owned(name, id) then id else nil
end
local function session_id(row: any): string
	return string.format("%.0f", row.id)
end

local function pane(cx: WindowCx, id: number?): PaneInfo?
	for _, p in cx.session:panes() do if p.pane == id then return p end end
	return nil
end

local function local_host(cx: WindowCx): ManagedHost?
	local host = cx.hosts:current()
	return if host.kind == "local" and host.state == "connected" then host else nil
end

-- A missing row and an id/name collision are different: only the former may be
-- explicitly unbound. Never infer ownership from a native name alone.
local function resolve(cx: WindowCx, host: ManagedHost, id: string, binding: any): (ManagedSession?, string?)
	if type(binding) ~= "table" or type(binding.id) ~= "string" or not owned(binding.name, id) then
		return nil, "Invalid workspace session binding."
	end
	local found: ManagedSession? = nil
	for _, row in cx.sessions:list() do
		if row.host == host.id then
			if session_id(row) == binding.id and row.name == binding.name and not found then
				found = row
			elseif session_id(row) == binding.id or owned(row.name, id) then
				return nil, "Ambiguous Tern session identity; no session was changed."
			end
		elseif session_id(row) == binding.id or row.name == binding.name then
			return nil, "Session identity also exists on another attached host."
		end
	end
	return found, nil
end

local function unbound(cx: WindowCx, host: ManagedHost, id: string): boolean
	for _, row in cx.sessions:list() do
		if row.host == host.id and owned(row.name, id) then return false end
	end
	return true
end

local function with_window(cb: (any, string?, WindowCx) -> (), data: any, err: string?, cx: WindowCx?)
	if cx then cb(data, err, cx)
	else tern.timer(0, function(win: WindowCx?) if win then cb(data, err, win) end end) end
end

local function request(action: string, id: string, args: any, cb: (any, string?, WindowCx) -> ())
	args.op = "git-workspace-" .. action
	args.id = id
	cli.request(args, function(data, err, cx) with_window(cb, data, err, cx) end)
end

local function live_panes(cx: WindowCx, row: ManagedSession): {any}
	local tabs = {}
	for _, tab in cx.session:tabs() do if tab.session == row.id then tabs[tab.id] = true end end
	local out = tern.json.array()
	for _, p in cx.session:panes() do
		if p.tab and tabs[p.tab] and p.exited == nil and (p.kind == "terminal" or p.kind == "agent") then
			table.insert(out, {pane = p.pane, tab = p.tab, title = p.title, cwd = p.cwd, kind = p.kind})
		end
	end
	return out
end

local function send(cx: WindowCx, pane_id: number, action: string, payload: any)
	cx.session:event(pane_id, {ev = "action", id = "main", act = action, value = tern.json.encode(payload)})
end

local function changed(cx: WindowCx, id: string?)
	for _, p in cx.session:panes() do
		if p.block == KIND and p.tab then send(cx, p.pane, "git-workspace-changed", {workspace_id = id}) end
	end
end

function M.activate(cx: WindowCx, tab: number)
	for _, p in cx.session:panes() do
		if p.block == KIND and p.tab == tab then
			send(cx, p.pane, "git-workspace-changed", {})
			return
		end
	end
end

local function native_tab(cx: WindowCx, row: ManagedSession, root: string): string?
	if not row.current then return "Switch to the workspace before opening a tab." end
	local ok, failure = pcall(function()
		if cx.settings:get("new_blocks") == "Shell" then
			assert(cx.layout:new_tab({cwd = root}), "Tern did not open the terminal.")
			return
		end
		-- Tern's native chooser and agent command do not accept a cwd argument.
		-- Use an existing root pane as their origin, without writing global settings.
		if cx.settings:get("new_tabs") ~= "Focused" then
			error("Set Tern's new-tab directory to the current folder to open its chooser or agent at the workspace root.", 0)
		end
		local origin = pane(cx, cx.session:focused())
		if not origin or origin.cwd ~= root then
			local root_pane = nil
			for _, p in live_panes(cx, row) do
				if p.cwd == root then root_pane = p.pane; break end
			end
			if not root_pane then error("Focus a pane at the workspace root before opening a native chooser or agent tab.", 0) end
			cx.layout:focus(root_pane)
		end
		cx:command("new_tab")
	end)
	return if ok then nil else tostring(failure)
end

function M.authorize_chat(id: any, origin: number, cwd: string, resuming: boolean, cb: (WindowCx, boolean, string?) -> ())
	if not valid_id(id) then return end
	request("inspect", id, {}, function(data, err, cx)
		local host = local_host(cx)
		local p = pane(cx, origin)
		if not host or not p or p.block ~= KIND or cx.session:focused() ~= origin then return end
		local w = data and data.workspace
		if not w or w.state ~= "ready" or data.primary_available ~= true or w.primary_dir ~= cwd
			or type(w.session) ~= "table" or type(w.session_claim) == "string" then
			cb(cx, false, err or "Workspace root or session is no longer available.")
			return
		end
		local row, problem = resolve(cx, host, id, w.session)
		if not row or not row.current then
			cb(cx, false, problem or "Switch to this workspace before opening its chat.")
			return
		end
		if resuming then
			for _, p in live_panes(cx, row) do
				if p.kind == "agent" then cb(cx, false, "An agent is already live here. Use Focus Live Pane."); return end
			end
			-- Parked agents have no tab, so we cannot prove which workspace owns them.
			for _, agent in cx.agents:list() do
				local p = pane(cx, agent.pane)
				if agent.state ~= "exited" and (not p or not p.tab) then
					cb(cx, false, "A parked agent may already own this chat. Find it in Tern before resuming."); return
				end
			end
		end
		cb(cx, true, nil)
	end)
end

local function file_url_path(url: string): string?
	local path = url:sub(6)
	if path:sub(1, 2) == "//" then
		local authority, local_path = path:match("^//([^/]*)(/.*)$")
		if not authority or not local_path or (authority ~= "" and authority:lower() ~= "localhost") then return nil end
		path = local_path
	end
	if path:sub(1, 1) ~= "/" or path:sub(1, 2) == "//" or path:find("[%s%c?#\\]")
		or (path:gsub("%%%x%x", "")):find("%%") or path:find("%%2[fF]") or path:find("%%5[cC]") then
		return nil
	end
	path = fmt.unpct(path)
	-- The browser can normalize dot segments before the filesystem sees them.
	if not utf8.len(path) or path:find("%c") or path:find("/%.%.?/") or path:find("/%.%.?$") then return nil end
	if tern.runtime.os == "windows" then
		return if path:match("^/%a:/") then path:sub(2) else nil
	end
	return path
end

local function host_cwds(cx: WindowCx, cb: (WindowCx, {string}?, string?) -> ())
	local window_key = cx:window_key()
	local done = false
	local started, err = pcall(function()
		tern.process.run({tern_executable(), "inspect", "--window", window_key, "--json"}, {timeout_ms = 5000}, function(result, win)
			done = true
			if not win then return end
			local ok, inventory = pcall(tern.json.decode, result.stdout)
			if result.status ~= 0 or not ok or type(inventory) ~= "table" or type(inventory.panes) ~= "table" or type(inventory.clients) ~= "table" then
				cb(win, nil, "Cannot verify the local Tern daemon's complete pane inventory.")
				return
			end
			local matched_window = false
			for _, client in inventory.clients do
				if client.kind ~= "cli" then
					if client.kind ~= "window" or client.window ~= window_key or matched_window then
						cb(win, nil, "Close other Tern windows and clients before removing this workspace."); return
					end
					matched_window = true
				end
			end
			if not matched_window then cb(win, nil, "The Tern daemon did not confirm this window's identity."); return end
			local cwds, seen, inspected = tern.json.array(), {}, {}
			local function include(cwd: any): boolean
				if type(cwd) ~= "string" or cwd == "" then return false end
				if not seen[cwd] then seen[cwd] = true; table.insert(cwds, cwd) end
				return true
			end
			local function native_paths(p: any): boolean
				if p.path ~= nil and p.path ~= NULL then
					if not include(p.path) then return false end
				elseif p.kind == "git" or p.kind == "file" then return false end
				if p.url == nil or p.url == NULL then return p.kind ~= "browser" end
				local scheme = if type(p.url) == "string" then p.url:match("^([%a][%w+%.%-]*):") else nil
				return scheme ~= nil and (scheme:lower() ~= "file" or include(file_url_path(p.url)))
			end
			for _, p in inventory.panes do
				if type(p) ~= "table" or type(p.pane) ~= "number" or (p.exited ~= nil and p.exited ~= NULL and type(p.exited) ~= "number") then
					cb(win, nil, "Unknown pane in the local Tern daemon inventory."); return
				end
				inspected[p.pane] = true
				if type(p.exited) ~= "number" then
					if not native_paths(p) then cb(win, nil, "A live Tern block has an unknown workspace association."); return end
					if not include(p.cwd) and p.kind ~= "file" and p.kind ~= "git" and p.kind ~= "browser" then
						cb(win, nil, "A live Tern pane has an unknown working directory."); return
					end
				end
			end
			local host = local_host(win)
			if not host then cb(win, nil, "Local host no longer available."); return end
			local local_panes = {}
			for _, id in host.panes do local_panes[id] = true end
			-- Window-only native blocks can be parked outside the host's pane list.
			for _, p in win.session:panes() do
				inspected[p.pane] = true
				if p.block ~= KIND and p.exited == nil then
					if p.kind == "terminal" or p.kind == "agent" or p.kind == "plugin" then
						if local_panes[p.pane] and not include(p.cwd) then
							cb(win, nil, "A live Tern pane has an unknown working directory."); return
						end
					else
						include(p.cwd)
						if p.kind == nil or not native_paths(p) then
							cb(win, nil, "A live Tern block has an unknown workspace association."); return
						end
					end
				end
			end
			for id in local_panes do
				if not inspected[id] then cb(win, nil, "Tern did not report the workspace association of a live pane."); return end
			end
			cb(win, cwds, nil)
		end)
	end)
	if not started and not done then cb(cx, nil, "Cannot inspect Tern panes: " .. tostring(err)) end
end


local function create_terminal(cx: WindowCx, name: string, cwd: string, cb: (any, string?, WindowCx) -> ())
	-- The in-VM create API honors New Blocks settings and can launch an agent.
	-- The explicit CLI launch with no command always starts a plain terminal.
	local started, failure = pcall(function()
		tern.process.run({tern_executable(), "new", "session", name, "--cwd", cwd, "--window", cx:window_key(), "--json"},
			{timeout_ms = 10000}, function(result, win)
				if not win then return end
				local ok, value = pcall(tern.json.decode, result.stdout)
				if result.status ~= 0 or not ok or type(value) ~= "table" or type(value.session) ~= "number" or type(value.block) ~= "number" then
					cb(nil, if result.stderr ~= "" then result.stderr else "Tern did not return a session and terminal id.", win)
					return
				end
				cb(value, nil, win)
			end)
	end)
	if not started then cb(nil, tostring(failure), cx) end
end
function M.start()
	if not tern.json then return end -- Window-only API in Tern, absent in standalone tools.
	if tern.override then
		tern.override("new_tab", function(cx: WindowCx)
			local host = local_host(cx)
			local row = if host then cx.sessions:current() else nil
			local id = if row then workspace_id(row.name) else nil
			if not id or not row then return false end
			local expected = {id = session_id(row), name = row.name}
			local origin = cx.session:focused()
			request("inspect", id, {}, function(data, err, win)
				local local_now = local_host(win)
				if not local_now or win.session:focused() ~= origin then return end
				local w = data and data.workspace
				local binding = w and w.session
				if not w or w.state ~= "ready" or data.primary_available ~= true or type(w.session_claim) == "string"
					or type(binding) ~= "table" or binding.id ~= expected.id or binding.name ~= expected.name then
					win:toast("error", "Workspace tab not opened", err or "Workspace worktree or session identity is unavailable.")
					return
				end
				local confirmed, problem = resolve(win, local_now, id, binding)
				local failure = if confirmed then native_tab(win, confirmed, w.primary_dir) else problem or "Workspace session is missing."
				if failure then win:toast("error", "Workspace tab not opened", failure) end
			end)
			return true
		end)
	end
	tern.route.link(function(link: LinkRequest, cx: WindowCx)
		local q = link.url:match("^tern%-projects://gitworkspace%?(.*)$")
		if q == nil then return nil end
		local handled = {handled = true}
		local args = {}
		for field in q:gmatch("[^&]+") do
			local key, value = field:match("^([a-z]+)=(.*)$")
			if not key or args[key] then return handled end
			args[key] = fmt.unpct(value)
		end
		local action, id = args.action, args.id
		if id == "" then id = nil end
		if id and not valid_id(id) then return handled end
		local origin = pane(cx, link.pane)
		if not origin or origin.block ~= KIND or not origin.tab then return handled end
		if action == "changed" then changed(cx, id); return handled end
		if action ~= "switch" and action ~= "status" and action ~= "close" and action ~= "remove" and action ~= "remove-status"
			and action ~= "focus" and action ~= "new-tab" then
			return handled
		end
		local origin_id, origin_tab = origin.pane, origin.tab
		local function authorized(win: WindowCx): ManagedHost?
			local p = pane(win, origin_id)
			if not p or p.block ~= KIND or p.tab ~= origin_tab or win.session:focused() ~= origin_id then return nil end
			return local_host(win)
		end
		local function reply(win: WindowCx, err: string?, extra: any?)
			local payload = extra or {}
			payload.ok, payload.error, payload.workspace_id, payload.nonce = err == nil, err, id, args.nonce
			local p = pane(win, origin_id)
			if p and p.block == KIND and p.tab == origin_tab then send(win, origin_id, "git-workspace-result", payload)
			elseif err then win:toast("error", "Workspace operation failed", err) end
		end
		local host = local_host(cx)
		if not host then reply(cx, "Workspace operations require a connected local host."); return handled end
		if action == "status" and not id then
			local row = cx.sessions:current()
			id = workspace_id(row.name)
			if not id then
				local focused = pane(cx, cx.session:focused())
				reply(cx, nil, {active = false, live = false, visible = focused ~= nil and focused.tab == origin_tab, panes = tern.json.array()})
				return handled
			end
		end
		if not id then return handled end
		if action ~= "status" and not authorized(cx) then return handled end
		if action ~= "status" then
			if busy[id] then reply(cx, "A workspace operation is already running in this window."); return handled end
			busy[id] = true
		end
		local function finish(win: WindowCx, err: string?, extra: any?)
			if action ~= "status" then busy[id] = nil end
			reply(win, err, extra)
		end
		local op = if action == "switch" or action == "new-tab" then "inspect" else "get"
		request(op, id, {}, function(data, err, win)
			local w = data and data.workspace
			local local_now = if action == "status" then local_host(win) else authorized(win)
			if not local_now or local_now.id ~= host.id then finish(win, "The origin tab is no longer active on the local host."); return end
			if not w or w.id ~= id then finish(win, err or "Workspace not found."); return end
			local binding = if type(w.session) == "table" then w.session else NULL
			local row: ManagedSession?
			local problem: string?
			if binding ~= NULL then row, problem = resolve(win, local_now, id, binding) end
			if problem then finish(win, problem); return end
			if action == "status" then
				local focused = pane(win, win.session:focused())
				local belongs = false
				if row then
					for _, tab in win.session:tabs() do if tab.id == origin_tab then belongs = tab.session == row.id; break end end
				end
				finish(win, nil, {active = row ~= nil and row.current and belongs, live = row ~= nil,
					visible = focused ~= nil and focused.tab == origin_tab, panes = if row then live_panes(win, row) else tern.json.array()})
				return
			end
			if type(w.session_claim) == "string" then finish(win, "Workspace session has an unresolved operation. No session was changed."); return end
			if action == "remove" or action == "remove-status" then
				if binding ~= NULL or not unbound(win, local_now, id) then finish(win, "Close the workspace's Tern session before removal."); return end
				if action == "remove" and (type(args.confirmation) ~= "string" or args.confirmation == "") then
					finish(win, "Removal requires a confirmed preview."); return
				end
				host_cwds(win, function(inspected, cwds, failure)
					local current = authorized(inspected)
					if not cwds then finish(inspected, failure); return end
					if not current or current.id ~= host.id or not unbound(inspected, current, id) then finish(inspected, "Workspace or origin changed before removal."); return end
					if action == "remove-status" then
						request("remove-preview", id, {live_cwds = cwds}, function(result, preview_err, after)
							if result and result.can_remove == true and type(result.confirmation) == "string" then
								finish(after, nil, {preview = result, confirmation = result.confirmation, remove_blocked = false})
							else
								local live_error = result and result.live_error
								finish(after, if type(live_error) == "string" then live_error else preview_err or "Workspace removal is blocked.",
									{preview = result, remove_blocked = true})
							end
						end)
					else
						request("remove", id, {confirmation = args.confirmation, live_cwds = cwds}, function(result, remove_err, after)
							local removed = result and result.workspace
							local problem = removed and removed.error
							finish(after, if removed and removed.state == "removed" then nil
								elseif type(problem) == "string" then problem else remove_err or "Workspace removal did not complete.")
							changed(after, id)
						end)
					end
				end)
				return
			end
			if action ~= "close" and (w.state ~= "ready" or ((action == "switch" or action == "new-tab") and data.primary_available ~= true)) then
				finish(win, "Workspace worktree is unavailable. Inspect or retry the workspace first."); return
			end
			if action == "focus" or action == "new-tab" or (action == "switch" and binding ~= NULL) then
				if not row then finish(win, "The bound Tern session is missing. Close its stale binding explicitly before opening again."); return end
				if action == "focus" then
					local wanted = tonumber(args.pane)
					for _, p in live_panes(win, row) do
						if p.pane == wanted then
							local ok, failure = pcall(function() win.layout:focus(p.pane) end)
							finish(win, if ok then nil else tostring(failure)); return
						end
					end
					finish(win, "That pane is no longer live in this workspace session.")
					return
				end
				if action == "new-tab" then
					finish(win, native_tab(win, row, w.primary_dir)); return
				end
				local ok, failure = pcall(function() win.sessions:switch(row.id) end)
				finish(win, if ok then nil else tostring(failure), {active = ok, live = true})
				if ok then changed(win, id) end
				return
			end
			if action == "close" then
				if binding == NULL or args.confirmation ~= binding.id .. ":" .. binding.name then
					finish(win, "Close confirmation does not match the current session binding."); return
				end
			else
				if not unbound(win, local_now, id) then finish(win, "An unbound Tern session already claims this workspace identity."); return end
			end
			local owner = nonce()
			request("claim-session", id, {owner = owner, expected = binding}, function(claim, claim_err, claimed)
				local claimed_w = claim and claim.workspace
				if not claimed_w or claimed_w.session_claim ~= owner then finish(claimed, claim_err or "Cannot reserve workspace session."); return end
				local function release(reason: string)
					request("release-session", id, {owner = owner}, function(released, release_err, final)
						finish(final, if released then reason else reason .. " Reservation not released: " .. tostring(release_err))
					end)
				end
				local function bind(new_binding: any)
					request("bind-session", id, {owner = owner, expected = binding, session = new_binding}, function(bound, bind_err, final)
						if not bound then finish(final, "Native session may have changed; reservation retained. " .. (bind_err or "Binding failed.")); return end
						local active = false
						local switch_error = nil
						if new_binding ~= NULL then
							local current_host = authorized(final)
							if current_host and current_host.id == host.id then
								local target, collision = resolve(final, current_host, id, new_binding)
								if target then
									local ok, failure = pcall(function() final.sessions:switch(target.id) end)
									active = ok
									if not ok then switch_error = tostring(failure) end
								else
									switch_error = collision or "Created session is missing."
								end
							end
						end
						finish(final, switch_error, {active = active, live = new_binding ~= NULL})
						changed(final, id)
					end)
				end
				local newest = authorized(claimed)
				if not newest or newest.id ~= host.id then release("The origin tab is no longer active on the local host."); return end
				if action == "close" then
					local target, collision = resolve(claimed, newest, id, binding)
					if collision then release(collision); return end
					if not target then bind(NULL); return end
					if target.locked then release("Unlock the Tern session before closing it."); return end
					local other = false
					for _, candidate in claimed.sessions:list() do
						if candidate.host == newest.id and candidate.id ~= target.id then other = true; break end
					end
					if not other then release("Open another local Tern session before closing the last one."); return end
					local ok, failure = pcall(function() claimed.sessions:close(target.id) end)
					if not ok then finish(claimed, "Close result uncertain; reservation retained. " .. tostring(failure)); return end
					local still_live, ambiguous = resolve(claimed, newest, id, binding)
					if still_live or ambiguous then finish(claimed, "Could not verify closed session; reservation retained."); return end
					bind(NULL)
				else
					if not unbound(claimed, newest, id) then release("An unbound Tern session already claims this workspace identity."); return end
					local name = prefix(id) .. owner
					-- Revalidate worktree after taking the claim, immediately before the native launch.
					request("inspect", id, {}, function(checked, check_err, ready)
						local active_host = authorized(ready)
						if not active_host or active_host.id ~= newest.id or not unbound(ready, active_host, id) then
							release("Workspace or origin changed before session creation."); return
						end
						local current = checked and checked.workspace
						if not current or current.session_claim ~= owner or checked.primary_available ~= true or type(current.primary_dir) ~= "string" then
							release(check_err or "Workspace worktree is unavailable."); return
						end
						create_terminal(ready, name, current.primary_dir, function(made, create_err, created)
							if not made then finish(created, "Session creation result uncertain; reservation retained. " .. tostring(create_err)); return end
							local new_binding = {id = session_id({id = made.session}), name = name}
							local attempts = 0
							local function verify(win: WindowCx?)
								if not win then return end
								local host_now = local_host(win)
								local row_now = if host_now and host_now.id == active_host.id then resolve(win, host_now, id, new_binding) else nil
								local terminal = pane(win, made.block)
								local member = false
								if row_now and terminal and terminal.kind == "terminal" and terminal.cwd == current.primary_dir and terminal.tab == made.tab then
									for _, tab in win.session:tabs() do
										if tab.id == made.tab and tab.session == row_now.id then member = true; break end
									end
								end
								if member then
									bind(new_binding)
								elseif attempts < 20 then
									attempts += 1
									tern.timer(50, verify)
								else
									finish(win, "Could not verify created session and worktree terminal; reservation retained.")
								end
							end
							verify(created)
						end)
					end)
				end
			end)
		end)
		return handled
	end)
end

return M
