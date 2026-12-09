--!strict
local backend = {}
local executable = tern.plugin.dir .. "/bin/tern-projects" .. (tern.runtime.os == "windows" and ".exe" or "")

function backend.ensure(cb: (string?, string?) -> ())
	if tern.fs.exists(executable) then
		cb(executable, nil)
	else
		cb(nil, "Projects backend is missing: " .. executable .. "\nInstall Projects with its matching indexer.")
	end
end

return backend
