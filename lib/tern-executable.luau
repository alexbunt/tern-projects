--!strict
-- Find the local Tern CLI even when the desktop or host PATH is sparse.
return function(): string
	local windows = tern.runtime.os == "windows"
	local name = if windows then "tern.exe" else "tern"
	for directory in (tern.getenv("PATH") or ""):gmatch(if windows then "[^;]+" else "[^:]+") do
		if windows then directory = directory:gsub('^"(.*)"$', "%1") end
		-- Never search the plugin's working directory.
		if directory:sub(1, 1) == "/" or (windows and (directory:match("^%a:[/\\]") or directory:sub(1, 2) == "\\\\")) then
			local path = directory .. "/" .. name
			if tern.fs.exists(path) then return path end
		end
	end
	local home = tern.getenv("HOME") or tern.getenv("USERPROFILE")
	if home and not windows and tern.fs.exists(home .. "/.local/bin/tern") then return home .. "/.local/bin/tern" end
	if tern.runtime.os == "macos" then
		local app = "/Applications/Tern.app/Contents/MacOS/tern"
		if home and tern.fs.exists(home .. app) then return home .. app end
		if tern.fs.exists(app) then return app end
	end
	return name
end
