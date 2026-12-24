-- Starts upstream headless and loads builds. Shared by dump.lua and corpus/generate.lua.
-- Must run with upstream's src/ as the working directory.

local headless = { }

-- Parses "<id>=<path>" arguments
function headless.parseBuildArgs(args)
	local list = { }
	for _, a in ipairs(args) do
		local id, path = a:match("^([^=]+)=(.+)$")
		assert(id, "expected <id>=<path>, got " .. a)
		list[#list + 1] = { id = id, path = path }
	end
	assert(#list > 0, "no builds given")
	return list
end

-- zlib streams, as SimpleGraphic's (headless upstream only has stubs that
-- return ""): build codes and the timeless jewels' look-up tables
local ffi = require("ffi")
ffi.cdef[[
unsigned long compressBound(unsigned long sourceLen);
int compress2(uint8_t *dest, unsigned long *destLen, const uint8_t *source, unsigned long sourceLen, int level);
int uncompress(uint8_t *dest, unsigned long *destLen, const uint8_t *source, unsigned long sourceLen);
]]
local zlib = ffi.load("z")

local function deflate(data)
	local len = ffi.new("unsigned long[1]", zlib.compressBound(#data))
	local buf = ffi.new("uint8_t[?]", len[0])
	assert(zlib.compress2(buf, len, data, #data, 9) == 0, "Deflate failed")
	return ffi.string(buf, len[0])
end

local function inflate(data)
	local size = math.max(#data * 4, 1024)
	while size < 2 ^ 31 do
		local len = ffi.new("unsigned long[1]", size)
		local buf = ffi.new("uint8_t[?]", size)
		local r = zlib.uncompress(buf, len, data, #data)
		if r == 0 then
			return ffi.string(buf, len[0])
		elseif r ~= -5 then -- Z_BUF_ERROR: the buffer is too small
			return nil
		end
		size = size * 4
	end
end

-- Upstream loads Data/ModCache.lua, as desktop PoB does. (HeadlessWrapper
-- says setting CI skips it, but the flag it sets is never read.)
function headless.start()
	-- Upstream's Main treats arg[1] as a build link to download
	arg = { }
	-- HeadlessWrapper waits for input on startup errors
	io.read = function() return nil end
	-- Upstream caches the unpacked look-up tables next to its source, which is
	-- the submodule, and the jobs run in parallel
	local ioOpen = io.open
	function io.open(path, mode)
		if path:match("/TimelessJewelData/") and mode and mode:match("w") then
			return nil, path .. ": writing is not supported"
		end
		return ioOpen(path, mode)
	end
	dofile("HeadlessWrapper.lua")
	Deflate, Inflate = deflate, inflate
	assert(build, "upstream failed to start")
end

function headless.readFile(path)
	local f = assert(io.open(path, "rb"))
	local text = f:read("*a")
	f:close()
	return text
end

-- Loads a PoB XML (.xml) or PoE API character JSON (.json) build
function headless.loadBuild(id, path)
	if path:match("%.json$") then
		-- HeadlessWrapper's loadBuildFromJSON expects the character fields at
		-- the top level; the API response nests them under "character".
		-- Same import calls as upstream's TestImport_spec.
		local data = require("dkjson").decode(headless.readFile(path))
		data = data.character or data
		newBuild()
		build.importTab:ImportPassiveTreeAndJewels(data, true)
		build.importTab:ImportItemsAndSkills(data)
		runCallback("OnFrame")
	else
		loadBuildFromXML(headless.readFile(path), id)
	end
	assert(build.calcsTab.mainEnv, "build did not calculate: " .. path)
end

-- The loaded build's outputs as `dump.lua` writes them: the sidebar's
-- calculation (`MAIN`) and the Calcs tab's (`CALCS`). player.output holds a
-- reference to the minion's output table as Minion; it is dumped separately
-- as minion.output, so the alias is left out.
function headless.outputs()
	local function actorOutputs(env)
		local player = { }
		for k, v in pairs(env.player.output) do
			if not (k == "Minion" and env.minion and v == env.minion.output) then
				player[k] = v
			end
		end
		return {
			player = player,
			minion = env.minion and env.minion.output or nil,
		}
	end
	local calcsTab = build.calcsTab
	return {
		MAIN = actorOutputs(calcsTab.mainEnv),
		CALCS = actorOutputs(calcsTab.calcsEnv),
	}
end

return headless
