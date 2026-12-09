--!strict
-- Helpers for spawning tern-projects and decoding its JSON output.

local backend = require("./backend")
local cli = { ensure = backend.ensure }

-- Path to the index SQLite DB.
function cli.db(): string
	return tern.plugin.data .. "/index.sqlite"
end

-- Spawn the binary with `args` prepended by `{bin, "--db", db}`.
-- Decodes stdout as JSON and calls cb(data, nil) on success,
-- or cb(nil, errmsg) on non-zero exit, decode failure, timeout, or a spawn that
-- never started. Requests report at most once and cancelled callers receive
-- no results.
type Callback = (data: any?, err: string?, cx: WindowCx?) -> ()
local function spawn(args: { string }, timeout_ms: number, stdin: string?, cb: Callback, should_start: (() -> boolean)?)
	backend.ensure(function(b, backendErr)
		if should_start and not should_start() then return end
		if not b then cb(nil, backendErr, nil); return end
		local argv: { string } = { b, "--db", cli.db() }
		for _, a in args do
			table.insert(argv, a)
		end
		local finished = false
		local function finish(data: any?, err: string?, cx: WindowCx?)
			if finished then return end
			finished = true
			if should_start and not should_start() then return end
			cb(data, err, cx)
		end
		local started, startErr = pcall((tern :: any).process.run, argv, { timeout_ms = timeout_ms, stdin = stdin }, function(result: any, cx: WindowCx?)
			if finished then return end
			if should_start and not should_start() then finish(nil, nil, cx); return end
			if result.timed_out then
				finish(nil, "timed out", cx)
				return
			end
			if result.status ~= 0 then
				local msg = result.stderr ~= "" and result.stderr or result.stdout
				finish(nil, msg ~= "" and msg or ("exit " .. tostring(result.status)), cx)
				return
			end
			local ok, decoded = pcall(tern.json.decode, result.stdout)
			if not ok then
				finish(nil, "JSON decode error: " .. tostring(decoded), cx)
				return
			end
			finish(decoded, nil, cx)
		end)
		if not started then
			-- A synchronous callback that raised already reported; log that instead of reporting twice.
			if finished then tern.log.error("Project request callback failed: " .. tostring(startErr))
			else finish(nil, "Cannot start project backend: " .. tostring(startErr), nil) end
		end
	end)
end

function cli.run(args: { string }, timeout_ms: number, cb: Callback)
	spawn(args, timeout_ms, nil, cb)
end

function cli.request(payload: any, cb: Callback, should_start: (() -> boolean)?)
	local ok, encoded = pcall(tern.json.encode, payload)
	if not ok then cb(nil, tostring(encoded), nil); return end
	local timeouts = {
		harnesses = 60000,
		["launch-plan"] = 60000,
		["delete-preview"] = 120000,
		delete = 180000,
		workspaces = 180000,
	}
	spawn({ "library" }, timeouts[payload.op] or 15000, encoded, function(data, err, cx)
		if payload.op == "delete" and err == "timed out" then
			err = "Deletion timed out. The original chat may already have been removed; refresh before obtaining a new deletion preview."
		end
		cb(data, err, cx)
	end, should_start)
end

-- Convenience timeout constants (ms).
cli.TIMEOUT_INDEX = 180000
cli.TIMEOUT_QUERY = 15000

return cli
