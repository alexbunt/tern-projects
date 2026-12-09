--!strict
local fmt = require("./fmt")
local c = require("./ui")
local workspace = {}
local nonce = 0
local FOLD_KEY = "git-workspace-tree:v1:"
local ROUTE = "tern-projects://gitworkspace?"

function workspace.id(pane: number): string
	nonce += 1
	return string.format("ws-%x-%x-%x-%x", os.time(), math.floor(tern.now() * 1000), pane, nonce)
end

function workspace.expanded(key: string, default: boolean): boolean
	local ok, value = pcall(tern.kv.get, FOLD_KEY .. key)
	return if ok and type(value) == "boolean" then value else default
end

function workspace.set_expanded(s: any, key: string, expanded: boolean)
	local ok, err = pcall(tern.kv.set, FOLD_KEY .. key, expanded)
	if not ok then s.cx:toast("error", "Couldn't save tree expansion", tostring(err)); return end
	workspace.changed(s)
end

function workspace.changed(s: any)
	-- A pane may be closing. Saving expansion or committing backend changes does not depend on notification.
	pcall(function() s.cx:open(ROUTE .. "action=changed") end)
end

function workspace.window(s: any, action: string, id: string?, params: {[string]: any}?, done: (any?, string?) -> ())
	local token = workspace.id(s.cx.pane)
	local url = ROUTE .. "action=" .. action .. "&nonce=" .. token
	if id then url ..= "&id=" .. fmt.pct(id) end
	for key, value in params or {} do url ..= "&" .. key .. "=" .. fmt.pct(tostring(value)) end
	local pending = s.git_pending
	local timer = tern.timer(20000, function()
		if not pending[token] then return end
		pending[token] = nil
		if s.alive then done(nil, "Tern did not respond. Refresh before retrying."); s.cx:render() end
	end)
	pending[token] = function(data: any)
		timer:cancel()
		if data.ok == true and (not id or data.workspace_id == id) then done(data, nil)
		else done(if data.workspace_id == id then data else nil, data.error or "Tern could not verify the workspace.") end
	end
	local opened, err = pcall(function() s.cx:open(url) end)
	if not opened then
		pending[token] = nil; timer:cancel()
		done(nil, tostring(err))
	end
end

function workspace.result(s: any, value: any)
	local ok, data = pcall(tern.json.decode, value or "")
	if not ok or type(data) ~= "table" then return end
	local done = s.git_pending[data.nonce]
	if not done then return end
	s.git_pending[data.nonce] = nil
	done(data)
end

function workspace.active(s: any, changed: () -> ())
	s.git_status_gen = (s.git_status_gen or 0) + 1
	local generation = s.git_status_gen
	workspace.window(s, "status", nil, nil, function(status, err)
		if generation ~= s.git_status_gen then return end
		s.git_context_known = err == nil
		s.git_active = if not err and status.active and type(status.workspace_id) == "string" then status.workspace_id else nil
		changed()
	end)
end

function workspace.repo_body(data: any): {any}
	local body: {any} = {}
	for _, repo in data.repositories or {} do
		local details = {}
		if repo.branch then table.insert(details, repo.branch) end
		local phase = if repo.state == "removed" then "Removed" elseif repo.state == "pending" then "Not created" elseif repo.state == "creating" then "Creation incomplete" elseif repo.state == "removing" then "Removal incomplete" else nil
		if phase then table.insert(details, phase) end
		if type(repo.dirty) == "boolean" then table.insert(details, if repo.dirty then "Dirty" else "Clean")
		elseif not phase then table.insert(details, "Status unknown") end
		if type(repo.commits_since_base) == "number" then table.insert(details, fmt.plural(repo.commits_since_base, "commit") .. " since workspace base") end
		if type(repo.outgoing) == "number" then table.insert(details, fmt.plural(repo.outgoing, "commit") .. " ahead of last fetched upstream")
		elseif not phase then table.insert(details, "Upstream unavailable") end
		table.insert(body, c.label(repo.path or "Worktree", table.concat(details, " · ")))
		if repo.error then table.insert(body, c.note(repo.error)) end
		if repo.publication == "unknown" then table.insert(body, c.note("Commit publication is not verified. The workspace branch will be kept.")) end
		if type(repo.ignored) == "number" and repo.ignored > 0 then
			table.insert(body, c.note(fmt.plural(repo.ignored, "ignored file") .. " could be lost on removal."))
		end
	end
	return body
end

return workspace
