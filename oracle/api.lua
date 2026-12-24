-- Engine API: runs upstream's build mode headless the way its UI does.
--
-- Every command calls the same upstream functions as the control or tab the
-- user would use in upstream (pinned at v2.67.2), so results stay identical.
-- Run on the oracle's LuaJIT by session.lua; requests and responses are JSON
-- (dkjson, upstream's own library).

local json = require("dkjson")
local t_insert = table.insert

local api = { }

-- Headless upstream runs in dev mode, whose build mode saves a temporary
-- build file when it closes; the engine does no I/O
main.disableDevAutoSave = true

-- The build a request is about: the open one, or for a tree request with
-- `compare`, the one the Compare tab compares it with
local compared
local function build()
	return compared or main.modes.BUILD
end

-- Values of upstream tables as plain JSON-able tables

local function arrayOf(list, f)
	local out = setmetatable({ }, { __jsontype = "array" })
	for _, v in ipairs(list or { }) do
		local x = f(v)
		if x ~= nil then
			t_insert(out, x)
		end
	end
	return out
end

local function tooltipLines(tooltip)
	return arrayOf(tooltip.lines, function(line)
		if line.text then
			return { size = line.size, text = line.text }
		else
			return { separator = true }
		end
	end)
end

local function newTooltip()
	return new("Tooltip"):Tooltip()
end

-- Controls: upstream's own controls, addressed as "<host>.<name>". Changing
-- one calls its handler, as clicking or typing would.

local function controlHosts()
	local b = build()
	local hosts = {
		build = b.controls,
		tree = b.treeTab.controls,
		skills = b.skillsTab.controls,
		items = b.itemsTab.controls,
		-- The item slots, as drag targets: "slots.Weapon 1"
		slots = b.itemsTab.slots,
		config = b.configTab.varControls,
		configTab = b.configTab.controls,
		party = b.partyTab.controls,
		calcs = { },
		compare = b.compareTab.controls,
		popup = main.popups[1] and main.popups[1].controls or { },
	}
	for _, section in ipairs(b.calcsTab.sectionList) do
		for name, control in pairs(section.controls) do
			hosts.calcs[name] = control
		end
	end
	return hosts
end

-- Brings the Compare tab up to date, as its draw does (defined below)
local compareView

local function findControl(path)
	local host, name = path:match("^(%a+)%.(.+)$")
	if host == "compare" then
		compareView(name:match("Calcs") and "CALCS" or name:match("^cfg_") and "CONFIG" or nil)
	end
	local list = host and controlHosts()[host]
	-- A control without a name by its index: "popup.1"
	local function at(t, key)
		return t[key] or t[tonumber(key)]
	end
	local control = list and at(list, name)
	-- A control's own control: "popup.notableDB.search"
	local outer, inner = (name or ""):match("^([^%.]+)%.(.+)$")
	if not control and outer and list and at(list, outer) and at(list, outer).controls then
		control = at(list, outer).controls[inner]
	end
	if not control then
		error("no control " .. tostring(path))
	end
	-- The Items tab's set and spec drop-downs, whose lists its draw sets
	if host == "items" and (name == "setSelect" or name == "specSelect") then
		local tab = build().itemsTab
		local sets = { }
		for index, itemSetId in ipairs(tab.itemSetOrderList) do
			t_insert(sets, tab.itemSets[itemSetId].title or "Default")
			if itemSetId == tab.activeItemSetId then
				tab.controls.setSelect.selIndex = index
			end
		end
		tab.controls.setSelect:SetList(sets)
		tab.controls.specSelect:SetList(build().treeTab:GetSpecList())
	end
	-- The Skills tab's set drop-down, whose list its draw sets
	if host == "skills" and name == "setSelect" then
		local tab = build().skillsTab
		local sets = { }
		for index, skillSetId in ipairs(tab.skillSetOrderList) do
			t_insert(sets, tab.skillSets[skillSetId].title or "Default")
			if skillSetId == tab.activeSkillSetId then
				tab.controls.setSelect.selIndex = index
			end
		end
		tab.controls.setSelect:SetList(sets)
	end
	-- An item database's leagues and item types, which its first draw
	-- loads
	local db = control._className == "ItemDBControl" and control or (outer and at(list, outer))
	if db and db._className == "ItemDBControl" and not db.leaguesAndTypesLoaded then
		db:LoadLeaguesAndTypes()
	end
	return control
end

local function listLabel(value)
	if type(value) == "table" then
		return value.label or ""
	end
	return tostring(value)
end

-- Builds a list control's list now (defined below)
local buildList

local function describeControl(control)
	local c = { class = control._className }
	c.shown = control:IsShown() and true or false
	local enabled = control:GetProperty("enabled")
	c.enabled = enabled ~= false and enabled ~= nil
	if control._className == "DropDownControl" then
		c.list = arrayOf(control.list, listLabel)
		c.sel = control.selIndex
	elseif control._className == "EditControl" or control._className == "ResizableEditControl" then
		c.text = control.buf
		c.placeholder = control.placeholder
		c.multiline = control.lineHeight ~= nil or nil
	elseif control._className == "CheckBoxControl" then
		c.state = control.state and true or false
	elseif control._className == "ButtonControl" then
		c.label = control:GetProperty("label")
	elseif control._className == "SliderControl" then
		c.val = control.val
	elseif control._className == "LabelControl" then
		c.label = control:GetProperty("label")
	elseif control.SelectIndex and control.GetRowValue and control._className ~= "ItemDBControl" and control._className ~= "NotableDBControl" then
		-- A list's rows by their first column, and its selection
		buildList(control)
		local list = { }
		for i, value in ipairs(control.list) do
			list[i] = tostring(control:GetRowValue(1, i, value) or "")
		end
		c.list = arrayOf(list, function(v) return v end)
		c.sel = control.selValue ~= nil and control.selIndex or nil
	elseif control._className == "ItemDBControl" then
		-- The items the filters let through, in the sort's order, each with
		-- its power by the sort's stat
		-- Drawing the tab updates the jewel sockets' activity first
		build().itemsTab:UpdateSockets()
		buildList(control)
		c.list = arrayOf(control.list, function(item)
			return { name = item.name, power = control.sortDetail and control.sortDetail.stat and item.measuredPower or nil }
		end)
	end
	local label = control.label
	if type(label) == "string" and c.label == nil then
		c.label = label
	end
	if type(control.tooltipText) == "function" then
		c.tooltip = control.tooltipText()
	elseif type(control.tooltipText) == "string" then
		c.tooltip = control.tooltipText
	end
	return c
end

-- A list a coroutine builds as it draws (NotableDBControl, ItemDBControl),
-- built now
function buildList(control)
	-- The Items tab updates its sockets as it draws
	if control._className == "ItemListControl" or control._className == "ItemDBControl" then
		build().itemsTab:UpdateSockets()
		-- The tab's bottom, which its draw sets and the databases' heights
		-- (scrolling a selected row into view) read
		build().itemsTab.maxY = build().itemsTab.maxY or 1e9
	end
	-- The item list updates as it draws
	if control._className == "ItemListControl" then
		local outputRevision = control.itemsTab.build.outputRevision
		if control:UpdateLoadoutList() or outputRevision ~= control.lastOutputRevision then
			control.lastOutputRevision = outputRevision
			control:UpdateList()
		end
	end
	if control.ListBuilder and (control.listBuildFlag or control.listOutputRevision ~= build().outputRevision) then
		control.listBuildFlag = false
		control.listBuilder = nil
		control.listOutputRevision = build().outputRevision
		local co = coroutine.create(control.ListBuilder)
		while true do
			local ok, err = coroutine.resume(co, control)
			if not ok then
				error(err, 0)
			end
			if coroutine.status(co) == "dead" then
				break
			end
		end
	end
end

-- What a control request answers while a popup is in front of another
-- host's controls: main:OnFrame gives input to the front popup alone
local function behindPopup(path)
	return "control " .. tostring(path) .. " is behind a popup"
end

-- Runs `f` with `pairs` of the table `t` going by key, sorted: one of the
-- orders `pairs` gives, where upstream's result depends on it
local function byKey(t, f)
	local pairs0 = pairs
	pairs = function(x)
		if x ~= t then
			return pairs0(x)
		end
		local keys = { }
		for k in pairs0(x) do
			keys[#keys + 1] = k
		end
		table.sort(keys)
		local i = 0
		return function()
			i = i + 1
			local k = keys[i]
			if k ~= nil then
				return k, x[k]
			end
		end
	end
	local ok, err = pcall(f)
	pairs = pairs0
	if not ok then
		error(err, 0)
	end
end

-- `pairs` by key, sorted, in the function upstream opens the spectre
-- library with, whose lists tie in the order they were gathered in
local function spectreLibraryByKey()
	local open = build().OpenSpectreLibrary
	for i = 1, math.huge do
		local name = debug.getupvalue(open, i)
		if not name then
			break
		end
		if name == "pairs" then
			local function sortedPairs(t)
				local keys = { }
				for k in pairs(t) do
					keys[#keys + 1] = k
				end
				table.sort(keys)
				local at = 0
				return function()
					at = at + 1
					return keys[at], t[keys[at]]
				end
			end
			debug.upvaluejoin(open, i, function() return sortedPairs end, 1)
		end
	end
end

function api.control(req)
	if req.path == "build.mainSkillMinionLibrary" then
		spectreLibraryByKey()
	end
	if main.popups[1] and not tostring(req.path):match("^popup%.") then
		error(behindPopup(req.path), 0)
	end
	local control = findControl(req.path)
	if req.moveTo and control.SelectIndex then
		-- A list's row dragged within the list to before row `moveTo`, as
		-- ListControl's left button release does on a mutable list
		buildList(control)
		if control:SelectIndex(req.sel) and control.isMutable then
			local to = math.min(req.moveTo, #control.list + 1)
			if to < 1 then
				error("no row " .. tostring(req.moveTo))
			end
			if to ~= control.selIndex then
				table.remove(control.list, control.selIndex)
				if to > control.selIndex then
					to = to - 1
				end
				table.insert(control.list, to, control.selValue)
				if control.OnOrderChange then
					control:OnOrderChange(control.selIndex, to)
				end
				control.selValue = nil
			end
		end
	elseif req.dragTo and control.SelectIndex then
		-- A list's row dragged onto another list (one of its drag targets),
		-- dropped before row `at` (after the last by default), as
		-- ListControl's left button release does
		buildList(control)
		local target = findControl(req.dragTo)
		local listed = false
		for _, t in ipairs(control.dragTargetList or { }) do
			if t == target then
				listed = true
			end
		end
		if not listed then
			error("no drag target " .. tostring(req.dragTo))
		end
		if control:SelectIndex(req.sel) then
			buildList(target)
			local dragType, dragValue = control:GetDragValue(control.selIndex, control.selValue)
			if not target.CanReceiveDrag or target:CanReceiveDrag(dragType, dragValue) then
				target.selDragIndex = req.at or #target.list + 1
				if dragType == "SharedItemList" then
					-- ItemSetListClass:ReceiveDrag copies the shared set's
					-- items in `pairs(value.slots)` order, which LuaJIT seeds
					-- per process: by slot name, one of the orders `pairs`
					-- gives, so the items' ids are defined
					byKey(dragValue.slots, function()
						target:ReceiveDrag(dragType, dragValue, control)
					end)
				else
					target:ReceiveDrag(dragType, dragValue, control)
				end
				target.selDragIndex = nil
				if control.OnDragSend then
					control:OnDragSend(control.selIndex, control.selValue, target)
				end
				control.selValue = nil
			end
		end
	elseif req.hoverKey and control.OnHoverKeyUp then
		-- A key released over row `hover` of a list (`OnHoverKeyUp`), with
		-- the keys held: the list's hover methods answer that row
		buildList(control)
		local function hoverIndex()
			return control.list[req.hover] ~= nil and req.hover or nil
		end
		local function hoverValue()
			return control.list[req.hover]
		end
		local saved = { }
		local tables = { control, common.classes[control._className], common.classes.ListControl }
		for _, t in ipairs(tables) do
			saved[t] = { rawget(t, "GetHoverIndex"), rawget(t, "GetHoverValue") }
			rawset(t, "GetHoverIndex", hoverIndex)
			rawset(t, "GetHoverValue", hoverValue)
		end
		local isKeyDown = IsKeyDown
		IsKeyDown = function(key)
			return (key == "CTRL" and req.ctrl) or (key == "SHIFT" and req.shift) or false
		end
		local ok, err = pcall(control.OnHoverKeyUp, control, req.hoverKey)
		IsKeyDown = isKeyDown
		for _, t in ipairs(tables) do
			rawset(t, "GetHoverIndex", saved[t][1])
			rawset(t, "GetHoverValue", saved[t][2])
		end
		if not ok then
			error(err, 0)
		end
	elseif req.sel and control.SelectIndex and not control.SetSel then
		-- A row of a list, clicked with the keys held as ListControl's
		-- left button does
		buildList(control)
		if control:SelectIndex(req.sel) and req.click and control.OnSelClick then
			local isKeyDown = IsKeyDown
			IsKeyDown = function(key)
				return (key == "CTRL" and req.ctrl) or (key == "SHIFT" and req.shift) or false
			end
			local ok, err = pcall(control.OnSelClick, control, control.selIndex, control.selValue, req.doubleClick)
			IsKeyDown = isKeyDown
			if not ok then
				error(err, 0)
			end
		end
	elseif req.key and control.SelectIndex then
		-- A key on a list's selected row
		buildList(control)
		if req.key == "DELETE" and control.selValue and control.OnSelDelete then
			control:OnSelDelete(control.selIndex, control.selValue)
		elseif req.key ~= "DELETE" and control.selValue and control.OnSelKeyDown then
			control:OnSelKeyDown(control.selIndex, control.selValue, req.key)
		end
	elseif req.sel then
		control:SetSel(req.sel)
	elseif req.text then
		control:SetText(req.text, true)
	elseif req.state ~= nil then
		control.state = req.state
		if control.changeFunc then
			control.changeFunc(control.state)
		end
	elseif req.click then
		control.onClick()
	elseif req.val then
		control:SetVal(req.val)
	end
	return { }
end

-- The tooltip a control shows when hovered (its tooltipFunc): a
-- drop-down's entry or a list's row by index, or a button
function api.controlTooltip(req)
	local control = findControl(req.path)
	local tooltip = newTooltip()
	if control.ListBuilder or (control.SelectIndex and control.AddValueTooltip) then
		buildList(control)
		local node = control.list[req.index]
		if node and control.AddValueTooltip then
			-- The first area of a name, of those that share it
			byKey(data.worldAreas, function()
				control:AddValueTooltip(tooltip, req.index, node)
			end)
		end
	elseif control.tooltipFunc then
		local index = req.index
		local value = index and control.list and control.list[index]
		control.tooltipFunc(tooltip, "HOVER", index, value)
	end
	return { lines = tooltipLines(tooltip) }
end

function api.controls(req)
	local out = { }
	for _, path in ipairs(req.paths) do
		local ok, control = pcall(findControl, path)
		if ok then
			out[path] = describeControl(control)
		end
	end
	return out
end

-- Popups upstream opened (confirmations, messages)

-- Controls of a host in layout order (top to bottom, left to right), with
-- the label upstream draws next to each
local function layoutControls(controls, prefix, filter)
	local out = { }
	-- By name, not in `pairs` order: positioning a control runs the size
	-- functions of the controls it is anchored to, which can change their
	-- labels (the Party tab's notes wrap when their width is first asked),
	-- so the order must not depend on the string hash
	local names = { }
	local byName = { }
	for name, control in pairs(controls) do
		if type(name) == "string" then
			t_insert(names, name)
			byName[name] = control
		elseif type(name) == "number" and type(control) == "table" and control.SelectIndex and control.GetRowValue then
			-- A list without a name (the Manage Skill Sets popup's), by
			-- its index
			t_insert(names, tostring(name))
			byName[tostring(name)] = control
		end
	end
	table.sort(names)
	for _, name in ipairs(names) do
		local control = byName[name]
		-- Labels of other controls go with them
		local labelOf = type(name) == "string" and control._className == "LabelControl" and controls[(name:gsub("Label(%d*)$", "%1"))]
		if labelOf == control then
			labelOf = nil
		end
		if type(name) == "string" and not labelOf and (not filter or filter(name, control)) and control.IsShown and control:IsShown() then
			local cls = control._className
			if cls == "NotableDBControl" or (control.SelectIndex and control.GetRowValue and cls ~= "ItemDBControl") then
				-- A list, its rows, and its own inputs
				buildList(control)
				local x, y = control:GetPos()
				local d = describeControl(control)
				if cls == "NotableDBControl" then
					-- By name, the selection by value
					d.list = arrayOf(control.list, function(node) return node.dn end)
					d.sel = nil
					for i, node in ipairs(control.list) do
						if node == control.selValue then
							d.sel = i
						end
					end
				end
				d.path = prefix .. name
				d.x, d.y = x, y
				t_insert(out, d)
				for _, inner in ipairs(layoutControls(control.controls, prefix .. name .. ".")) do
					local cx, cy = control.controls[inner.path:sub(#prefix + #name + 2)]:GetPos()
					inner.x, inner.y = cx, cy
					t_insert(out, inner)
				end
			elseif cls == "DropDownControl" or cls == "EditControl" or cls == "ResizableEditControl" or cls == "CheckBoxControl"
				or cls == "ButtonControl" or cls == "SliderControl" or (cls == "LabelControl" and filter) then
				local x, y = control:GetPos()
				local d = describeControl(control)
				d.path = prefix .. name
				d.x, d.y = x, y
				local label = controls[name .. "Label"] or (name:find("DropDown$") and controls[name:gsub("DropDown$", "Label")])
					or controls[name:gsub("(%d+)$", "Label%1")]
				if label and label ~= control and label._className == "LabelControl" and label:IsShown() then
					d.label = label:GetProperty("label")
				end
				t_insert(out, d)
			end
		end
	end
	table.sort(out, function(a, b)
		if a.y ~= b.y then return a.y < b.y end
		if a.x ~= b.x then return a.x < b.x end
		return a.path < b.path
	end)
	for _, d in ipairs(out) do
		d.x, d.y = nil, nil
	end
	return setmetatable(out, { __jsontype = "array" })
end

local function describePopups()
	return arrayOf(main.popups, function(popup)
		local p = { title = popup.title, lines = { }, buttons = { } }
		for _, control in ipairs(popup.controls) do
			if control._className == "LabelControl" then
				t_insert(p.lines, control:GetProperty("label"))
			end
		end
		for name, control in pairs(popup.controls) do
			if type(name) == "string" and control._className == "ButtonControl" and control:IsShown() then
				t_insert(p.buttons, { name = name, label = control:GetProperty("label"), enabled = control:GetProperty("enabled") ~= false })
			end
		end
		table.sort(p.buttons, function(a, b) return a.name < b.name end)
		-- Inputs, as "popup.<name>" controls
		p.controls = layoutControls(popup.controls, "popup.", function(name, control)
			return control._className ~= "ButtonControl" and control._className ~= "LabelControl"
		end)
		-- The spectre library's stats, which its labels draw
		local c = popup.controls
		if c.movementSpeedLabel and c.movementSpeedLabel.movementSpeedValue then
			p.minion = {
				name = c.minionNameLabel.labelText,
				life = c.lifeLabel.lifeValue,
				energyShield = c.energyshieldLabel.energyShieldValue,
				armour = c.armourLabel.armourValue,
				evasion = c.evasionLabel.evasionValue,
				block = c.blockLabel.blockValue,
				resists = c.resistsLabel.resistsValue,
				movementSpeed = c.movementSpeedLabel.movementSpeedValue,
			}
		end
		return p
	end)
end

function api.popupButton(req)
	local popup = main.popups[1]
	local control = popup and popup.controls[req.name]
	if not control then
		error("no popup button " .. tostring(req.name))
	end
	control.onClick()
	return { }
end

function api.closePopup()
	main:ClosePopup()
	return { }
end

-- Loading and saving

local switchMode

function api.newBuild()
	main:SetMode("BUILD", false, "Unnamed build")
	switchMode()
	return { }
end

-- Loads the passive trees a build uses before opening it. A tree whose data
-- is missing fails here, with the open build untouched, so the request can
-- be retried once the files are added; failing inside buildMode:Init would
-- leave the build mode half initialised.
local function preloadTrees(xml)
	for version in xml:gmatch('treeVersion="([^"]+)"') do
		if not main.tree[version] and isValueInTable(treeVersionList, version) then
			local ok, err = pcall(main.LoadTree, main, version)
			if not ok then
				-- LoadTree sets the jewel radii of the version it loads
				local current = main.mode == "BUILD" and build().spec
				if current then
					data.setJewelRadiiGlobally(current.treeVersion)
				end
				error(err, 0)
			end
		end
	end
end

function api.loadXml(req)
	preloadTrees(req.xml)
	main:SetMode("BUILD", false, req.name or "Imported build", req.xml)
	switchMode()
	return { }
end

-- A character's JSON (GGG's `Character`), as the import tab imports one:
-- the items and skills first, as it imports both from a code
function api.importCharacter(req)
	local character = json.decode(req.character)
	character = character.character or character
	if req.new then
		main:SetMode("BUILD", false, req.name or character.name)
		switchMode()
	end
	local tab = build().importTab
	-- Deleting a bow or an item with Abyssal Sockets empties the slots of
	-- its quiver or jewels, which then stay in the item list when `pairs`,
	-- in the order LuaJIT seeds per process, visits those slots later. Here
	-- they come first, so that all equipped items are deleted
	local slots, orderedSlots, luaPairs = build().itemsTab.slots, build().itemsTab.orderedSlots, pairs
	function pairs(t)
		if t ~= slots then
			return luaPairs(t)
		end
		local i = #orderedSlots + 1
		return function()
			i = i - 1
			local slot = orderedSlots[i]
			if slot then
				return slot.slotName, slot
			end
		end
	end
	local ok, err = pcall(function()
		if req.items ~= false then
			tab:ImportItemsAndSkills(character, req.clearItems ~= false, req.clearSkills ~= false, req.ignoreWeaponSwap)
		end
		if req.tree ~= false then
			tab:ImportPassiveTreeAndJewels(character, req.deleteJewels ~= false)
		end
	end)
	pairs = luaPairs
	if not ok then
		error(err, 0)
	end
	-- Upstream leaves the options that use the level as they were until one
	-- changes; the typed engine builds them with the imported level
	build().configTab:BuildModList()
	return { }
end

-- Build codes, as the import tab reads and writes them
function api.loadCode(req)
	local code = req.code:gsub("%s", "")
	local xml = Inflate(common.base64.decode(code:gsub("-", "+"):gsub("_", "/")))
	if not xml or #xml == 0 then
		error("invalid build code")
	end
	return api.loadXml({ xml = xml, name = req.name })
end

-- The shared item list and item sets, which outlive builds: each item's
-- text and its quality (NormaliseQuality changes only that), the sets'
-- slots by name (upstream keeps them in a table by slot name)
function api.sharedLists()
	local function item(i)
		return { raw = i.raw, quality = i.quality }
	end
	return {
		items = arrayOf(main.sharedItemList, item),
		sets = arrayOf(main.sharedItemSetList, function(s)
			local slots = setmetatable({ }, { __jsontype = "array" })
			for slotName, i in pairs(s.slots) do
				local x = item(i)
				x.slot = slotName
				t_insert(slots, x)
			end
			table.sort(slots, function(a, b) return a.slot < b.slot end)
			return { title = s.title, slots = slots }
		end),
	}
end

function api.saveXml()
	return { xml = build():SaveDB("code") }
end

function api.saveCode()
	local code = common.base64.encode(Deflate(build():SaveDB("code"))):gsub("+", "-"):gsub("/", "_")
	return { code = code }
end

-- Build state: the sidebar

local sidebarControls = {
	"build.characterLevel", "build.classDrop", "build.ascendDrop", "build.secondaryAscendDrop",
	"build.mainSocketGroup", "build.mainSkill", "build.mainSkillPart", "build.mainSkillStageCount",
	"build.mainSkillMineCount", "build.mainSkillMinion", "build.mainSkillMinionSkill",
}

function api.state()
	local b = build()
	local spec = b.spec
	local stats = arrayOf(b.controls.statBox.list, function(row)
		if row[1] then
			return { row[1], row[2], center = row.align == "CENTER_X" or nil }
		end
		return { gap = true }
	end)
	local used, ascUsed, secondaryAscUsed = spec:CountAllocNodes()
	return {
		name = b.buildName,
		level = b.characterLevel,
		className = spec.curClassName,
		ascendClassName = spec.curAscendClassName,
		treeVersion = spec.treeVersion,
		points = { used = used, ascendancy = ascUsed, max = b.calcsTab.mainOutput and b.calcsTab.mainOutput.ExtraPoints },
		pointsText = b.controls.pointDisplay and b.controls.pointDisplay:GetProperty("label"),
		stats = stats,
		warnings = arrayOf(b.controls.warnings.lines, function(l) return l end),
		controls = api.controls({ paths = sidebarControls }),
		popups = describePopups(),
		unsaved = b.unsaved and true or false,
		outputRevision = b.outputRevision,
	}
end

-- The sidebar calculation's outputs, gems and items by name

local function plainOutput(v, key)
	if type(v) ~= "table" then
		return v
	elseif key == "sourceGem" then
		return { ["$gem"] = v.nameSpec }
	elseif key == "sourceItem" then
		return { ["$item"] = v.name }
	end
	local out = { }
	for k, x in pairs(v) do
		-- As json.lua: the active skill object of a gem's requirement
		if k ~= "sourceSkill" then
			out[k] = plainOutput(x, k)
		end
	end
	return out
end

function api.outputs()
	local env = build().calcsTab.mainEnv
	return { player = plainOutput(env.player.output), minion = env.minion and plainOutput(env.minion.output) }
end

-- Passive tree

local against

local function nodeKind(node)
	if node.type == "Socket" then
		return node.expansionJewel and "ClusterSocket" or "Socket"
	end
	return node.type
end

local function treeNode(id, node)
	return {
		id = id,
		name = node.dn,
		kind = nodeKind(node),
		x = node.x,
		y = node.y,
		ascendancy = node.ascendancyName,
		stats = arrayOf(node.sd, function(l) return l end),
		classStart = node.type == "ClassStart" and node.startArt or nil,
		icon = node.icon,
		mastery = node.type == "Mastery" and node.masteryEffects ~= nil or nil,
	}
end

local function treeConnector(spec, c)
	local n1, n2 = spec.nodes[c.nodeId1], spec.nodes[c.nodeId2]
	local conn = { a = n1.id, b = n2.id, ascendancy = c.ascendancyName }
	if n1.g == n2.g and n1.o == n2.o and n1.group then
		conn.arc = { x = n1.group.x, y = n1.group.y, r = spec.tree.orbitRadii[n1.o + 1] }
	end
	return conn
end

-- Geometry of the tree as the build's spec has it (cluster jewel subgraphs
-- included): nodes, groups and connectors, in tree coordinates.
function api.tree()
	local spec = build().spec
	local tree = spec.tree
	local nodes = { }
	for id, node in pairs(spec.nodes) do
		if node.group and not node.isProxy and not node.group.isProxy and node.x then
			t_insert(nodes, treeNode(id, node))
		end
	end
	table.sort(nodes, function(a, b) return a.id < b.id end)
	local connectors = { }
	local seen = { }
	local function addConnector(c)
		local n1, n2 = spec.nodes[c.nodeId1], spec.nodes[c.nodeId2]
		if not n1 or not n2 then
			return
		end
		local key = math.min(n1.id, n2.id) .. ":" .. math.max(n1.id, n2.id)
		if seen[key] then
			return
		end
		seen[key] = true
		t_insert(connectors, treeConnector(spec, c))
	end
	for _, c in pairs(tree.connectors) do
		addConnector(c)
	end
	for _, subGraph in pairs(spec.subGraphs) do
		for _, c in pairs(subGraph.connectors) do
			addConnector(c)
		end
	end
	table.sort(connectors, function(a, b)
		if a.a ~= b.a then return a.a < b.a end
		return a.b < b.b
	end)
	local classes = { }
	for classId, class in pairs(tree.classes) do
		local ascendancies = { }
		for ascId, asc in pairs(class.classes) do
			t_insert(ascendancies, { id = ascId, name = asc.name })
		end
		table.sort(ascendancies, function(a, b) return a.id < b.id end)
		t_insert(classes, { id = classId, name = class.name, ascendancies = ascendancies })
	end
	table.sort(classes, function(a, b) return a.id < b.id end)
	return {
		version = spec.treeVersion,
		bounds = { minX = tree.min_x, minY = tree.min_y, maxX = tree.max_x, maxY = tree.max_y },
		nodes = nodes,
		connectors = connectors,
		classes = classes,
	}
end

-- What changes per edit: allocation, paths, masteries, jewels
function api.treeState()
	local b = build()
	local spec = b.spec
	local alloc = { }
	for id in pairs(spec.allocNodes) do
		t_insert(alloc, id)
	end
	table.sort(alloc)
	local granted = { }
	for id in pairs(b.calcsTab.mainEnv.grantedPassives or { }) do
		t_insert(granted, id)
	end
	table.sort(granted)
	local masteries = { }
	for id, effect in pairs(spec.masterySelections) do
		masteries[tostring(id)] = effect
	end
	return {
		alloc = setmetatable(alloc, { __jsontype = "array" }),
		granted = setmetatable(granted, { __jsontype = "array" }),
		masteries = masteries,
		classId = spec.curClassId,
		ascendClassId = spec.curAscendClassId,
		ascendancy = spec.curAscendClassBaseName,
		secondaryAscendancy = spec.curSecondaryAscendClass and spec.curSecondaryAscendClass.id,
	}
end

-- The path that allocating a node takes
function api.nodePath(req)
	local node = build().spec.nodes[req.id]
	if not node then
		error("no node " .. tostring(req.id))
	end
	local path = node.alloc and node.depends or node.path or { }
	return { path = arrayOf(path, function(n) return n.id end) }
end

-- The tree the view compares the build's with: the Compare tab's build's, or
-- one of the build's own by number
function against(req)
	if type(req.against) == "number" then
		local specs = build().treeTab.specList
		return specs[math.min(math.max(req.against, 1), #specs)]
	elseif req.against then
		local _, entry = compareView("TREE")
		return entry.spec
	end
end

function api.nodeTooltip(req)
	local b = build()
	local otherSpec = against(req)
	local node = b.spec.nodes[req.id]
	if not node and otherSpec and otherSpec.nodes[req.id] then
		local tooltip = newTooltip()
		local viewer = b.treeTab.viewer
		viewer.compareSpec = otherSpec
		viewer:AddCompareNodeTooltip(tooltip, otherSpec.nodes[req.id], b)
		viewer.compareSpec = nil
		return { lines = tooltipLines(tooltip) }
	end
	if not node then
		error("no node " .. tostring(req.id))
	end
	local tooltip = newTooltip()
	local viewer = b.treeTab.viewer
	viewer.compareSpec = otherSpec
	viewer:AddNodeTooltip(tooltip, node, b)
	viewer.compareSpec = nil
	return { lines = tooltipLines(tooltip) }
end

-- A left click on a node in upstream's tree view
function api.clickNode(req)
	local b = build()
	local spec = b.spec
	local node = spec.nodes[req.id]
	if not node then
		error("no node " .. tostring(req.id))
	end
	if node.alloc then
		spec:DeallocNode(node)
		spec:AddUndoState()
		b.buildFlag = true
		return { }
	end
	if node.ascendancyName and not node.isBloodline then
		if spec.curAscendClassId == 0 or node.ascendancyName ~= spec.curAscendClassBaseName then
			if not (spec.curSecondaryAscendClass and node.ascendancyName == spec.curSecondaryAscendClass.id) then
				for ascendClassId, ascendClass in pairs(spec.curClass.classes) do
					if ascendClass.id == node.ascendancyName then
						spec:SelectAscendClass(ascendClassId)
						spec:AddUndoState()
						spec:SetWindowTitleWithBuildClass()
						b.buildFlag = true
						break
					end
				end
			end
		end
	elseif node.isBloodline and spec.tree.alternate_ascendancies then
		if not spec.curSecondaryAscendClass or node.ascendancyName ~= spec.curSecondaryAscendClass.id then
			for bloodlineId, bloodlineData in pairs(spec.tree.alternate_ascendancies) do
				if bloodlineData.id == node.ascendancyName then
					spec:SelectSecondaryAscendClass(bloodlineId)
					spec:AddUndoState()
					spec:SetWindowTitleWithBuildClass()
					b.buildFlag = true
					break
				end
			end
		end
	end
	if node.path and not node.alloc then
		if node.type == "Mastery" and node.masteryEffects then
			return { mastery = api.masteryOptions(req) }
		end
		spec:AllocNode(node)
		spec:AddUndoState()
		b.buildFlag = true
	end
	return { }
end

-- TreeTab:OpenMasteryPopup's list
function api.masteryOptions(req)
	local b = build()
	local node = b.spec.nodes[req.id]
	local effects = { }
	for _, effect in pairs(node.masteryEffects or { }) do
		local assignedNodeId = isValueInTable(b.spec.masterySelections, effect.effect)
		if not assignedNodeId or assignedNodeId == node.id then
			t_insert(effects, { label = table.concat(effect.stats, " / "), id = effect.effect })
		end
	end
	return setmetatable(effects, { __jsontype = "array" })
end

-- TreeTab:SaveMasteryPopup
function api.selectMastery(req)
	local b = build()
	local node = b.spec.nodes[req.id]
	local effect = b.spec.tree.masteryEffects[req.effect]
	if not node or not effect then
		error("no mastery effect " .. tostring(req.effect) .. " on " .. tostring(req.id))
	end
	node.sd = effect.sd
	node.allMasteryOptions = false
	node.reminderText = { "Tip: Right click to select a different effect" }
	b.spec.tree:ProcessStats(node)
	b.spec.masterySelections[node.id] = effect.id
	if not node.alloc then
		b.spec:AllocNode(node)
	end
	b.spec:AddUndoState()
	b.treeTab.modFlag = true
	b.buildFlag = true
	return { }
end

function api.resetTree()
	local b = build()
	b.spec:ResetNodes()
	b.spec:BuildAllDependsAndPaths()
	b.spec:AddUndoState()
	b.buildFlag = true
	return { }
end

function api.undo()
	local b = build()
	local handler = ({ tree = b.spec, skills = b.skillsTab, items = b.itemsTab, config = b.configTab, calcs = b.calcsTab, notes = b.notesTab })[api.undoTarget or "tree"]
	if handler and handler.undo and #handler.undo > 1 then
		handler:Undo()
		b.buildFlag = true
	end
	return { }
end

function api.treeSpecs()
	local tab = build().treeTab
	return {
		active = tab.activeSpec,
		list = arrayOf(tab.specList, function(spec) return spec.title or "Default" end),
	}
end

function api.selectTreeSpec(req)
	build().treeTab:SetActiveSpec(req.index)
	return { }
end

-- Node power, as the tree tab's heat map: CalcsTab:PowerBuilder with the
-- chosen power stat
function api.powerStats()
	return arrayOf(build().treeTab.powerStatList, function(s)
		return { stat = s.stat, label = s.label }
	end)
end

function api.nodePower(req)
	local b = build()
	local calcsTab = b.calcsTab
	local statIndex = req.index or 1
	local powerStat = b.treeTab.powerStatList[statIndex]
	calcsTab.powerStat = powerStat
	calcsTab.powerMax = nil
	-- The cluster notables `req.cluster` names, by id, in place of the
	-- tree's every one for this calculation (their powers are each
	-- calculated alone and leave `powerMax` as it is)
	local spec = b.spec
	local tree = spec.tree
	local clusterMap = tree.clusterNodeMap
	if req.cluster then
		local sample = { }
		for _, id in ipairs(req.cluster) do
			local node = tree.nodes[id]
			if node then
				sample[node.dn] = node
			end
		end
		tree.clusterNodeMap = sample
	end
	-- `PowerBuilder` goes through `pairs(spec.nodes)` and shares a
	-- calculation between nodes of one `modKey`, the first's, though such
	-- nodes can differ (one in a jewel's radius): that order is LuaJIT's
	-- string hash's (`spec.nodes` is filled in `pairs` order of the tree's
	-- nodes, which have the key `root` too). The nodes in ascending order
	-- of their ids instead, as the typed engine takes them
	local nodes = spec.nodes
	local ids = { }
	for id in pairs(nodes) do
		t_insert(ids, id)
	end
	table.sort(ids)
	local sorted = { }
	for _, id in ipairs(ids) do
		sorted[id] = nodes[id]
	end
	spec.nodes = sorted
	local ok, err = pcall(calcsTab.PowerBuilder, calcsTab)
	spec.nodes = nodes
	tree.clusterNodeMap = clusterMap
	if not ok then
		error(err, 0)
	end
	local nodes = { }
	for id, node in pairs(b.spec.nodes) do
		local p = node.power
		if p and (p.singleStat or p.offence or p.defence) then
			nodes[tostring(id)] = {
				single = p.singleStat,
				offence = p.offence,
				defence = p.defence,
				path = p.pathPower,
			}
		end
	end
	local cluster
	if req.cluster then
		cluster = { }
		for _, id in ipairs(req.cluster) do
			local p = tree.nodes[id] and tree.nodes[id].power
			if p and p.singleStat then
				cluster[tostring(id)] = { single = p.singleStat }
			end
		end
	end
	local max = calcsTab.powerMax or { }
	return {
		cluster = cluster,
		combined = powerStat == nil or powerStat.stat == nil,
		max = { single = max.singleStat, offence = max.offence, defence = max.defence,
			offencePerPoint = max.offencePerPoint, defencePerPoint = max.defencePerPoint },
		nodes = nodes,
	}
end

-- Skills

local function describeGem(gem)
	local g = {
		name = gem.nameSpec,
		level = gem.level,
		quality = gem.quality,
		qualityId = gem.qualityId,
		enabled = gem.enabled and true or false,
		color = gem.color,
		error = gem.errMsg,
		support = gem.gemData and gem.gemData.grantedEffect.support and true or false,
		count = gem.count,
	}
	return g
end

function api.skills()
	local b = build()
	local tab = b.skillsTab
	local groups = arrayOf(tab.socketGroupList, function(group)
		return {
			label = group.label,
			displayLabel = group.displayLabel,
			slot = group.slot,
			enabled = group.enabled and true or false,
			includeInFullDPS = group.includeInFullDPS and true or false,
			imbuedSupport = group.imbuedSupport,
			source = group.source,
			gems = arrayOf(group.gemList, describeGem),
		}
	end)
	local slots = arrayOf(b.itemsTab.orderedSlots, function(slot)
		if not slot.nodeId and slot:IsShown() then
			return slot.slotName
		end
	end)
	return {
		groups = groups,
		mainSocketGroup = b.mainSocketGroup,
		slots = slots,
		skillSets = arrayOf(tab.skillSetOrderList, function(id)
			return { id = id, title = tab.skillSets[id].title or "Default" }
		end),
		activeSkillSet = tab.activeSkillSetId,
	}
end

local function socketGroup(index)
	local group = build().skillsTab.socketGroupList[index]
	if not group then
		error("no socket group " .. tostring(index))
	end
	return group
end

local function skillsChanged(group)
	local b = build()
	if group then
		b.skillsTab:ProcessSocketGroup(group)
	end
	b.skillsTab:AddUndoState()
	b.buildFlag = true
end

function api.setSocketGroup(req)
	local group = socketGroup(req.index)
	if req.label ~= nil then group.label = req.label end
	if req.enabled ~= nil then group.enabled = req.enabled end
	if req.includeInFullDPS ~= nil then group.includeInFullDPS = req.includeInFullDPS end
	if req.slot ~= nil then group.slot = req.slot ~= "" and req.slot or nil end
	skillsChanged(group)
	return { }
end

function api.addSocketGroup(req)
	local tab = build().skillsTab
	local group = { label = req.label or "", enabled = true, gemList = { } }
	t_insert(tab.socketGroupList, group)
	skillsChanged(group)
	return { index = #tab.socketGroupList }
end

-- SkillsTab:PasteSocketGroup, from the text a copied socket group has
function api.pasteSocketGroup(req)
	build().skillsTab:PasteSocketGroup(req.text)
	skillsChanged()
	return { }
end

function api.copySocketGroup(req)
	local tab = build().skillsTab
	local group = socketGroup(req.index)
	local text = ""
	if group.label and group.label:match("%S") then
		text = text .. "Label: " .. group.label .. "\r\n"
	end
	if group.slot then
		text = text .. "Slot: " .. group.slot .. "\r\n"
	end
	for _, gem in ipairs(group.gemList) do
		text = text .. string.format("%s %d/%d %s %s %d\r\n", gem.nameSpec, gem.level, gem.quality, gem.qualityId, gem.enabled and "" or "DISABLED", gem.count or 1)
	end
	return { text = text }
end

function api.removeSocketGroup(req)
	local b = build()
	local tab = b.skillsTab
	socketGroup(req.index)
	table.remove(tab.socketGroupList, req.index)
	if b.mainSocketGroup >= req.index and b.mainSocketGroup > 1 then
		b.mainSocketGroup = b.mainSocketGroup - 1
	end
	tab.displayGroup = nil
	skillsChanged()
	return { }
end

function api.setMainSocketGroup(req)
	local b = build()
	socketGroup(req.index)
	b.mainSocketGroup = req.index
	b.modFlag = true
	b.buildFlag = true
	return { }
end

function api.setGem(req)
	local group = socketGroup(req.group)
	local gem = group.gemList[req.gem]
	if not gem then
		gem = { nameSpec = "", level = 20, quality = 0, qualityId = "Default", enabled = true, enableGlobal1 = true, enableGlobal2 = true, count = 1, new = true }
		t_insert(group.gemList, gem)
	end
	if req.name ~= nil then
		gem.nameSpec = req.name
		gem.gemId, gem.skillId = nil, nil
	end
	if req.level ~= nil then gem.level = req.level end
	if req.quality ~= nil then gem.quality = req.quality end
	if req.qualityId ~= nil then gem.qualityId = req.qualityId end
	if req.enabled ~= nil then gem.enabled = req.enabled end
	if req.count ~= nil then gem.count = req.count end
	skillsChanged(group)
	return { }
end

function api.removeGem(req)
	local group = socketGroup(req.group)
	table.remove(group.gemList, req.gem)
	skillsChanged(group)
	return { }
end

-- Gem names for the gem picker, as GemSelectControl lists them
-- A gem slot's dropdown (GemSelectControl) of a socket group: its gems in
-- their order, each with its DPS in the slot (DPSBuilder) and whether it
-- supports the group's skills
local function gemSelectList(req)
	local tab = build().skillsTab
	local group = tab.socketGroupList[req.group]
	if not group then
		error("no socket group " .. tostring(req.group))
	end
	local prev = tab.displayGroup
	tab:SetDisplayGroup(group)
	local slot = tab.gemSlots[req.slot]
	if not slot then
		error("no gem slot " .. tostring(req.slot))
	end
	local control = slot.nameSpec
	control.sortCache = nil
	control:UpdateSortCache()
	-- The pending gems in `pairs` order of the gems, which LuaJIT seeds per
	-- process: what their calculations leave on the slot's gem
	-- (`skillMinion`, ...) depends on it, so they go by id, one of the
	-- orders `pairs` gives (crates/session/src/typed/gem_select.rs)
	if control.sortCache and control.sortCache.pendingGems then
		table.sort(control.sortCache.pendingGems)
	end
	control:BuildList("")
	control:DPSBuilder()
	local cache = control.sortCache
	local gems = { }
	for _, gemId in ipairs(control.list) do
		local gem = control.gems[gemId]
		if gem then
			t_insert(gems, {
				id = gem.id,
				name = gem.name,
				dps = cache.dps[gemId],
				canSupport = cache.canSupport[gemId] and true or false,
			})
		end
	end
	if prev then
		tab:SetDisplayGroup(prev)
	else
		tab.displayGroup = nil
	end
	return { baseDps = cache.baseDPS, gems = setmetatable(gems, { __jsontype = "array" }) }
end

function api.gemList(req)
	if req and req.group and req.slot then
		return gemSelectList(req)
	end
	local out = { }
	for _, gem in pairs(build().data.gems) do
		if not gem.grantedEffect.unsupported then
			t_insert(out, {
				name = gem.name,
				support = gem.grantedEffect.support and true or false,
				color = gem.grantedEffect.color,
				tags = gem.tagString,
			})
		end
	end
	table.sort(out, function(a, b) return a.name < b.name end)
	return setmetatable(out, { __jsontype = "array" })
end

function api.socketGroupTooltip(req)
	local tooltip = newTooltip()
	build().skillsTab:AddSocketGroupTooltip(tooltip, socketGroup(req.index))
	return { lines = tooltipLines(tooltip) }
end

function api.selectSkillSet(req)
	build().skillsTab:SetActiveSkillSet(req.id)
	build().buildFlag = true
	return { }
end

-- Items

local function describeItem(item)
	return {
		id = item.id,
		name = item.name,
		title = item.title,
		baseName = item.baseName,
		rarity = item.rarity,
		type = item.type,
		raw = item:BuildRaw(),
	}
end

function api.items()
	local tab = build().itemsTab
	-- Labels and activity of jewel sockets, as drawing the tab updates them
	tab:UpdateSockets()
	local items = arrayOf(tab.itemOrderList, function(id)
		return describeItem(tab.items[id])
	end)
	local slots = arrayOf(tab.orderedSlots, function(slot)
		local shown = slot:IsShown() and not slot.inactive and true or false
		return {
			name = slot.slotName,
			label = slot.label,
			shown = shown,
			item = slot.selItemId ~= 0 and slot.selItemId or nil,
			nodeId = slot.nodeId,
			candidates = arrayOf(slot.items, function(id) return id ~= 0 and id or nil end),
		}
	end)
	return {
		items = items,
		slots = slots,
		itemSets = arrayOf(tab.itemSetOrderList, function(id)
			return { id = id, title = tab.itemSets[id].title or "Default" }
		end),
		activeItemSet = tab.activeItemSetId,
	}
end

function api.itemTooltip(req)
	local tab = build().itemsTab
	local item = tab.items[req.id]
	if not item then
		error("no item " .. tostring(req.id))
	end
	local tooltip = newTooltip()
	tab:AddItemTooltip(tooltip, item, req.slot and tab.slots[req.slot] or nil)
	return { lines = tooltipLines(tooltip) }
end

-- Tooltip of an item that is not in the build yet (pasted text)
function api.previewItem(req)
	local tab = build().itemsTab
	local item = new("Item"):Item(req.text)
	if not item.base then
		error("unrecognised item")
	end
	item:NormaliseQuality()
	local tooltip = newTooltip()
	tab:AddItemTooltip(tooltip, item)
	return { lines = tooltipLines(tooltip), item = describeItem(item) }
end

local function itemsChanged()
	local tab = build().itemsTab
	tab:PopulateSlots()
	tab:AddUndoState()
	build().buildFlag = true
end

-- ItemsTab:CreateDisplayItemFromRaw and AddDisplayItem; equips it into the
-- given slot, or wherever upstream would auto-equip it
function api.addItem(req)
	local tab = build().itemsTab
	tab:CreateDisplayItemFromRaw(req.text, true)
	local item = tab.displayItem
	if not item then
		error("unrecognised item")
	end
	if req.slot then
		tab:AddItem(item, true)
		tab:SetDisplayItem()
		local slot = tab.slots[req.slot]
		if not slot then
			error("no slot " .. tostring(req.slot))
		end
		slot:SetSelItemId(item.id)
		itemsChanged()
	else
		tab:AddDisplayItem()
	end
	return { id = item.id }
end

-- Replaces an item's text, keeping its id and where it is equipped
function api.editItem(req)
	local tab = build().itemsTab
	local old = tab.items[req.id]
	if not old then
		error("no item " .. tostring(req.id))
	end
	local item = new("Item"):Item(req.text)
	if not item.base then
		error("unrecognised item")
	end
	item.id = old.id
	-- AddItem replaces it, rebuilding cluster jewel graphs if needed
	tab:AddItem(item, true)
	itemsChanged()
	return { }
end

function api.equipItem(req)
	local tab = build().itemsTab
	local slot = tab.slots[req.slot]
	if not slot then
		error("no slot " .. tostring(req.slot))
	end
	slot:SetSelItemId(req.id or 0)
	itemsChanged()
	return { }
end

function api.deleteItem(req)
	local tab = build().itemsTab
	local item = tab.items[req.id]
	if not item then
		error("no item " .. tostring(req.id))
	end
	tab:DeleteItem(item)
	return { }
end

function api.selectItemSet(req)
	build().itemsTab:SetActiveItemSet(req.id)
	build().itemsTab:AddUndoState()
	build().buildFlag = true
	return { }
end

-- Unique, rare and viscera templates from upstream's item databases
function api.itemDb(req)
	local b = build()
	local out = { }
	local source = req.kind == "rare" and main.rareDB or req.kind == "viscera" and main.visceraDB or main.uniqueDB
	for _, item in pairs(source.list) do
		t_insert(out, { name = item.name, type = item.type, base = item.baseName, raw = item.raw })
	end
	table.sort(out, function(a, b) return a.name < b.name end)
	return setmetatable(out, { __jsontype = "array" })
end

-- The item editor: upstream's display item and its controls (variants,
-- affixes of crafted items, quality, influences, catalysts, cluster jewels,
-- and the buttons that open enchant, anoint and corrupt popups)

function api.displayItem()
	local tab = build().itemsTab
	local item = tab.displayItem
	if not item then
		return { }
	end
	local tooltip = newTooltip()
	tab:AddItemTooltip(tooltip, item)
	return {
		item = describeItem(item),
		existing = item.id and tab.items[item.id] and true or false,
		lines = tooltipLines(tooltip),
		controls = layoutControls(tab.controls, "items.", function(name, control)
			return name:match("^displayItem") and not name:match("Label%d*$") and not name:match("^displayItemSection")
				and name ~= "displayItemTooltipAnchor" and name ~= "displayItemBuySimilar" and control._className ~= "LabelControl"
				or name == "displayItemQuality" or name == "craftingSorting"
		end),
	}
end

-- Opens an item in the editor: one of the build's (a copy, as double
-- clicking it does), or one from its text
function api.setDisplayItem(req)
	local tab = build().itemsTab
	if req.id then
		local item = tab.items[req.id]
		if not item then
			error("no item " .. tostring(req.id))
		end
		local copy = new("Item"):Item(item:BuildRaw())
		copy.id = item.id
		tab:SetDisplayItem(copy)
	elseif req.text then
		tab:CreateDisplayItemFromRaw(req.text, true)
		if not tab.displayItem then
			error("unrecognised item")
		end
	else
		tab:SetDisplayItem()
	end
	return { }
end

-- ItemsTab:CraftItem, which opens upstream's base picker popup
function api.craftItem()
	build().itemsTab:CraftItem()
	return { }
end

-- Saves the display item: adds it, or replaces the item it was opened from
function api.saveDisplayItem()
	local tab = build().itemsTab
	if not tab.displayItem then
		error("no item in the editor")
	end
	local id = tab.displayItem.id
	tab:AddDisplayItem()
	return { id = id }
end

-- Configuration: the config tab's sections and options, in its order

-- Option labels, which upstream draws as separate label controls
local configLabels
local function configLabel(var)
	if not configLabels then
		configLabels = { }
		for _, varData in ipairs(LoadModule("Modules/ConfigOptions")) do
			if varData.var then
				configLabels[varData.var] = varData.label
			end
		end
	end
	return configLabels[var]
end

function api.config()
	local tab = build().configTab
	local input = tab.configSets[tab.activeConfigSetId].input
	local sections = arrayOf(tab.sectionList, function(section)
		local vars = { }
		for _, control in ipairs(section.varControlList) do
			for var, c in pairs(tab.varControls) do
				if c == control then
					local d = describeControl(control)
					if d.shown then
						d.var = var
						d.value = input[var]
						d.label = configLabel(var) or d.label
						t_insert(vars, d)
					end
					break
				end
			end
		end
		if #vars > 0 then
			return { label = section.label, col = section.col, vars = vars }
		end
	end)
	return {
		sections = sections,
		configSets = arrayOf(tab.configSetOrderList, function(id)
			return { id = id, title = tab.configSets[id].title or "Default" }
		end),
		activeConfigSet = tab.activeConfigSetId,
	}
end

function api.selectConfigSet(req)
	build().configTab:SetActiveConfigSet(req.id)
	build().buildFlag = true
	return { }
end

-- Calcs tab: its sections with the cells formatted as upstream shows them

local function calcsActor()
	local calcsTab = build().calcsTab
	return calcsTab.input.showMinion and calcsTab.calcsEnv.minion or calcsTab.calcsEnv.player
end

local function calcCell(si, ui, ri, ci)
	local section = build().calcsTab.sectionList[si]
	local sub = section and section.subSection[ui]
	local row = sub and sub.data[ri]
	return row and row[ci]
end

function api.calcs()
	local calcsTab = build().calcsTab
	local actor = calcsActor()
	local sections = { }
	for si, section in ipairs(calcsTab.sectionList) do
		section:UpdateSize()
		if section.enabled then
			local subs = { }
			for ui, sub in ipairs(section.subSection) do
				local rows = { }
				for ri, row in ipairs(sub.data) do
					if calcsTab:CheckFlag(row) then
						local cells = { }
						for ci, col in ipairs(row) do
							if col.control then
								t_insert(cells, { control = "calcs." .. col.controlName })
							elseif col.format and calcsTab:CheckFlag(col) then
								t_insert(cells, {
									text = formatCalcStr(col.format, actor, col),
									breakdown = #col > 0 and { si, ui, ri, ci } or nil,
								})
							else
								t_insert(cells, { })
							end
						end
						t_insert(rows, { label = row.label, color = row.color, cells = cells })
					end
				end
				if #rows > 0 then
					t_insert(subs, {
						label = sub.label,
						extra = sub.data.extra and formatCalcStr(sub.data.extra, actor) or nil,
						collapsed = sub.defaultCollapsed or nil,
						rows = rows,
					})
				end
			end
			if #subs > 0 then
				t_insert(sections, { id = section.id, group = section.group, color = section.colour, subs = subs })
			end
		end
	end
	return { sections = sections, showMinion = calcsTab.input.showMinion and true or false }
end

-- CalcBreakdownControl:SetBreakdownData for one cell
function api.breakdown(req)
	local calcsTab = build().calcsTab
	local col = calcCell(req.cell[1], req.cell[2], req.cell[3], req.cell[4])
	if not col then
		error("no calcs cell")
	end
	local control = calcsTab.controls.breakdown
	control.sourceData = nil
	control:SetBreakdownData(col, true)
	local sections = arrayOf(control.shown and control.sectionList or { }, function(section)
		if section.type == "TEXT" then
			return { type = "text", label = section.label, lines = arrayOf(section.lines, function(l) return l end) }
		elseif section.type == "TABLE" then
			local cols = arrayOf(section.colList, function(c) return { key = c.key, label = c.label } end)
			local rows = arrayOf(section.rowList, function(row)
				local r = { }
				for _, c in ipairs(section.colList) do
					local v = row[c.key]
					if v ~= nil then
						r[c.key] = tostring(v)
					end
				end
				return r
			end)
			return { type = "table", label = section.label, footer = section.footer, cols = cols, rows = rows }
		end
	end)
	calcsTab:ClearDisplayStat()
	return { sections = sections }
end

-- Party tab: upstream's controls (importing party members, their auras,
-- curses, warcries, links and enemy conditions), in its layout

function api.party()
	return {
		controls = layoutControls(build().partyTab.controls, "party.", function(name, control)
			return control._className ~= "ScrollBarControl"
		end),
	}
end

-- Notes

function api.notes()
	return { text = build().notesTab.controls.edit.buf }
end

function api.setNotes(req)
	local tab = build().notesTab
	tab.controls.edit:SetText(req.text)
	tab.modFlag = true
	return { }
end

-- Compare tab: the builds imported to compare the open one with, and the
-- tab's views as it draws them

-- A viewport every view fits in
local compareViewport = { x = 0, y = 0, width = 4000, height = 1e7 }

-- What `CompareTab:Draw` does before it draws a view: the active build
-- recalculated if it changed, its selectors filled
function compareView(mode)
	local tab = build().compareTab
	tab.compareViewMode = mode or "SUMMARY"
	local entry = tab:GetActiveCompare()
	if not entry then
		error("no comparison build", 0)
	end
	if entry.buildFlag then
		entry:Rebuild()
	end
	tab:UpdateSetSelectors(entry)
	if mode == "CALCS" then
		tab:RefreshCalcsSkillControls(entry)
	elseif mode == "CONFIG" then
		-- The builds' options may have changed under the view's controls
		tab.configNeedsRebuild = true
		tab:LayoutConfigView(compareViewport, entry)
	end
	return tab, entry
end

-- What `f` draws, in order: texts and plain boxes, with their position,
-- the boxes' colour and the viewport (by count, and where it starts); the
-- cursor is away or where it is given
local function drawn(f, cursorX, cursorY)
	local saved = { DrawString, DrawImage, SetDrawColor, SetViewport, GetCursorPos }
	local ops, viewport, top, color = { }, 0, 0, nil
	DrawString = function(x, y, align, size, font, text)
		t_insert(ops, { x = x, y = y, align = align, size = size, text = text, viewport = viewport, top = top })
	end
	DrawImage = function(handle, x, y, w, h)
		if not handle then
			t_insert(ops, { box = true, x = x, y = y, w = w, h = h, color = color, viewport = viewport, top = top })
		end
	end
	SetDrawColor = function(r, g, b, a)
		color = a and table.concat({ r, g, b, a }, ",") or nil
	end
	SetViewport = function(x, y)
		viewport = viewport + 1
		top = y or 0
	end
	GetCursorPos = function()
		return cursorX or -1e6, cursorY or -1e6
	end
	local ok, err = pcall(f)
	DrawString, DrawImage, SetDrawColor, SetViewport, GetCursorPos = unpack(saved)
	if not ok then
		error(err, 0)
	end
	return ops
end

function api.compareImport(req)
	preloadTrees(req.xml)
	return { imported = build().compareTab:ImportBuild(req.xml, req.label) }
end

local compareControls = {
	"compareBuildSelect", "compareSpecSelect", "compareSkillSetSelect",
	"compareItemSetSelect", "compareConfigSetSelect", "cmpSocketGroup",
	"cmpMainSkill", "cmpSkillPart", "cmpStageCount", "cmpMineCount",
	"cmpMinion", "cmpMinionSkill",
}

function api.compare()
	local tab = build().compareTab
	local out = {
		name = tab:GetShortBuildName(build().buildName),
		builds = arrayOf(tab.compareEntries, function(e) return e.label end),
	}
	if tab:GetActiveCompare() then
		compareView()
		out.active = tab.activeCompareIndex
		out.controls = { }
		for _, name in ipairs(compareControls) do
			-- A hidden one keeps what another build left in it
			local d = describeControl(tab.controls[name])
			if d.shown then
				out.controls["compare." .. name] = d
			end
		end
	end
	return out
end

-- The stats' rows as DrawSummary draws them: a stat's label, both values
-- and the difference, with a gap where it leaves one
function api.compareSummary()
	local tab, entry = compareView("SUMMARY")
	local stats = setmetatable({ }, { __jsontype = "array" })
	local row, y
	for _, t in ipairs(drawn(function() tab:DrawSummary(compareViewport, entry) end)) do
		if t.text == "^7Compare Power Report" then
			break
		elseif t.text and t.viewport == 2 then
			if t.y ~= y then
				if t.y > (y and y + 17 or 0) then
					t_insert(stats, { gap = true })
				end
				y = t.y
				row = { }
				t_insert(stats, row)
			end
			t_insert(row, t.text)
		end
	end
	return { stats = stats }
end

-- The socket groups as DrawSkills pairs and aligns them: each side's header
-- and gems, with the rows it highlights when a gem is hovered
function api.compareSkills()
	local tab, entry = compareView("SKILLS")
	local function draw(x, y)
		return drawn(function() tab:DrawSkills(compareViewport, entry) end, x, y)
	end
	local pairList = setmetatable({ }, { __jsontype = "array" })
	local pair = { }
	local rows = { }
	for _, op in ipairs(draw()) do
		if op.viewport == 1 then
			if op.box and op.w == compareViewport.width then
				pair = { }
			elseif op.text then
				local side = op.x == 28 and "p" or "c"
				if op.size == 18 then
					if not next(pair) then
						t_insert(pairList, pair)
					end
					pair[side] = { label = op.text, gems = setmetatable({ }, { __jsontype = "array" }) }
				else
					local gems = pair[side].gems
					local gem = { text = op.text }
					t_insert(gems, gem)
					t_insert(rows, { op = op, gem = gem, index = #gems })
				end
			end
		end
	end
	for _, row in ipairs(rows) do
		local lit = { }
		for _, op in ipairs(draw(row.op.x + 0.5, row.op.top + row.op.y + 1)) do
			if op.box and op.color == "0.33,1,0.33,0.25" then
				lit[op.x .. "," .. op.y] = true
			end
		end
		for _, other in ipairs(rows) do
			if other ~= row and lit[other.op.x .. "," .. other.op.y] then
				row.gem.links = row.gem.links or { }
				t_insert(row.gem.links, other.index)
			end
		end
	end
	return { pairs = pairList }
end

-- The configuration view's sections with their options, as it lays them
-- out: both builds' controls, and whether the option differs
function api.compareConfig(req)
	local tab = build().compareTab
	tab.configToggle = req.showAll and true or false
	tab.controls.configSearchEdit.buf = req.search or ""
	compareView("CONFIG")
	local function option(control)
		local d = describeControl(control)
		return { state = d.state, text = d.text, list = d.list, sel = d.sel, tooltip = d.tooltip }
	end
	local sections = arrayOf(tab.configSectionLayout, function(section)
		return {
			label = section.name,
			col = section.col,
			diffs = section.diffCount,
			rows = arrayOf(section.rows, function(row)
				local varData = row.ctrlInfo.varData
				return {
					var = varData.var,
					label = varData.label or varData.var,
					diff = row.isDiff or nil,
					p = option(row.ctrlInfo.primaryControl),
					c = option(row.ctrlInfo.compareControl),
				}
			end),
		}
	end)
	tab.configToggle = false
	tab.controls.configSearchEdit.buf = ""
	return { sections = sections }
end

local calcsSelectors = {
	"SocketGroup", "MainSkill", "SkillPart", "StageCount", "MineCount",
	"ShowMinion", "Minion", "MinionSkill", "Mode",
}

-- The calcs view as it draws it: the skill selectors, the buffs and curses,
-- and the sections. Each row's label is replaced by its place in
-- CalcSections while it draws.
function api.compareCalcs(req)
	local tab, entry = compareView("CALCS")
	local out = { controls = { }, info = setmetatable({ }, { __jsontype = "array" }) }
	for _, side in ipairs({ "primCalcs", "cmpCalcs" }) do
		for _, name in ipairs(calcsSelectors) do
			local d = describeControl(tab.controls[side .. name])
			if d.shown then
				out.controls["compare." .. side .. name] = d
			end
		end
	end
	local labels = { }
	for si, section in ipairs(tab.calcSections) do
		for ui, sub in ipairs(section[5]) do
			t_insert(labels, { sub, sub.label })
			sub.label = " " .. si .. "," .. ui
			for ri, row in ipairs(sub.data) do
				if row.label then
					t_insert(labels, { row, row.label })
					row.label = " " .. si .. "," .. ui .. "," .. ri
				end
			end
		end
	end
	tab.calcsShowOnlyDifferences = req.onlyDifferences and true or false
	local ok, ops = pcall(drawn, function()
		tab.calcsSkillHeaderHeight = tab:LayoutCalcsSkillControls(compareViewport, entry)
		tab:DrawCalcs(compareViewport, entry)
	end)
	tab.calcsShowOnlyDifferences = false
	for _, l in ipairs(labels) do
		l[1].label = l[2]
	end
	if not ok then
		error(ops, 0)
	end
	local breakdowns = { ["Aura/Buff Skills"] = "SkillBuffs", ["Curses/Debuffs"] = "SkillDebuffs" }
	local sections = setmetatable({ }, { __jsontype = "array" })
	local section, sub, row, info, lastIndex, labelX
	for _, op in ipairs(ops) do
		if not op.text then
			-- A box
		elseif op.viewport == 0 then
			local side = op.x == 4 and "p" or "c"
			local text = op.text:match("^%^7(.*)$")
			local label, rest
			for _, l in ipairs({ "Aura/Buff Skills", "Combat Buffs", "Curses/Debuffs" }) do
				if text and text:sub(1, #l + 2) == l .. ": " then
					label, rest = l, text:sub(#l + 3)
				end
			end
			if label then
				if not info or info.label ~= label then
					info = { label = label, breakdown = breakdowns[label] }
					t_insert(out.info, info)
				end
				info[side] = rest
			elseif info and text then
				info[side] = info[side] .. " " .. text
			end
		elseif op.align == "RIGHT_X" then
			local si, ui, ri = op.text:match(" (%d+),(%d+),(%d+)%^7:$")
			si, ui, ri = tonumber(si), tonumber(ui), tonumber(ri)
			local def = tab.calcSections[si][5][ui].data[ri]
			row = { label = def.label, color = def.color, bg = def.bgCol, cell = { si, ui, ri } }
			labelX = op.x
			t_insert(sub.rows, row)
		elseif op.text:match("^%^7 %d+,%d+:$") and op.size == 16 then
			local si, ui = op.text:match(" (%d+),(%d+):$")
			si, ui = tonumber(si), tonumber(ui)
			local def = tab.calcSections[si]
			if si ~= lastIndex then
				lastIndex = si
				section = { id = def[2], group = def[3], color = def[4], subs = { } }
				t_insert(sections, section)
			end
			sub = { label = def[5][ui].label, rows = setmetatable({ }, { __jsontype = "array" }) }
			row = nil
			t_insert(section.subs, sub)
		elseif not row then
			local p, c = op.text:match("^" .. colorCodes.POSITIVE:gsub("%^", "%%^") .. "(.*)  %^8|  " .. colorCodes.WARNING:gsub("%^", "%%^") .. "(.*)$")
			sub.extra = { p, c }
		else
			row[op.x - labelX < 100 and "p" or "c"] = op.text:match("^%^7(.*)$")
		end
	end
	out.sections = sections
	return out
end

function api.compareCalcsTooltip(req)
	local tab, entry = compareView("CALCS")
	local row = tab.calcSections[req.cell[1]][5][req.cell[2]].data[req.cell[3]]
	tab.calcsTooltip:Clear()
	tab.calcsTooltip.updateParams = nil
	drawn(function()
		tab:DrawCalcsTooltip(row[1], row.label, 0, 0, 10, 10, compareViewport, entry)
	end)
	return { lines = tooltipLines(tab.calcsTooltip) }
end

-- The panel of a build's buffs or curses, its rows by column
function api.compareBuffs(req)
	local tab, entry = compareView("CALCS")
	local b = req.compare and entry or build()
	local ops = drawn(function()
		require("Classes.CompareCalcsHelpers").DrawSkillBreakdownPanel(b, req.key, "", 0, 0, 10, 10, compareViewport)
	end)
	local rows = setmetatable({ }, { __jsontype = "array" })
	local columns, count, row, y = { }, 0, nil, nil
	for _, op in ipairs(ops) do
		if op.text and op.size == 16 then
			count = count + 1
			columns[op.x] = count
		elseif op.text then
			if op.y ~= y then
				y = op.y
				row = { "", "", "", "" }
				t_insert(rows, row)
			end
			row[columns[op.x]] = op.text:match("^%^7(.*)$")
		end
	end
	return { rows = rows }
end

-- Draws the items view, expanded or not, and gives what it draws by row:
-- the label, the difference, each side's texts and the buttons
local function compareItemRows(expanded, x, y)
	local tab, entry = compareView("ITEMS")
	tab.itemsExpandedMode = expanded
	tab.itemTooltip:Clear()
	local ops = drawn(function() tab:DrawItems(compareViewport, entry) end, x, y)
	local rows = { }
	local row
	for _, op in ipairs(ops) do
		if op.text and op.viewport == 1 then
			if op.x == 10 and op.size == 16 then
				if op.text ~= "^7-- Jewels --" then
					row = { label = op.text, p = { }, c = { }, buttons = { } }
					t_insert(rows, row)
				end
			elseif op.align == "CENTER_X" then
				t_insert(row.buttons, op)
			elseif op.size == 14 and not row.diff then
				row.diff = op.text
			else
				t_insert(op.x < tab.itemsColWidth and row.p or row.c, op)
			end
		end
	end
	local jewels = tab:GetJewelComparisonSlots(entry)
	for i, r in ipairs(rows) do
		local jewel = jewels[i - #rows + #jewels]
		r.slot = jewel and jewel.pSlotName or r.label:match("^%^7(.-):")
		r.node = jewel and jewel.nodeId
	end
	return rows, tab
end

-- The sockets' labels, which the Items tab's draw keeps up to date
local function updateCompareSockets()
	local _, entry = compareView("ITEMS")
	build().itemsTab:UpdateSockets()
	entry.itemsTab:UpdateSockets()
end

function api.compareItems()
	updateCompareSockets()
	local compact = compareItemRows(false)
	local slots = setmetatable({ }, { __jsontype = "array" })
	for i, r in ipairs((compareItemRows(true))) do
		local short = compact[i]
		local out = { label = short.label:match("^%^7(.*):$"), slot = r.slot, node = r.node, diff = r.diff }
		for _, b in ipairs(short.buttons) do
			if b.text:lower():match("missing") then
				out.missing = true
			end
		end
		for _, side in ipairs({ "p", "c" }) do
			if r[side][1].text ~= "^8(empty)" then
				local d = { name = r[side][1].text, lines = setmetatable({ }, { __jsontype = "array" }) }
				for k = 2, #r[side] do
					t_insert(d.lines, r[side][k].text)
				end
				if short[side][1].text ~= d.name then
					d.unallocated = true
				end
				out[side] = d
			end
		end
		t_insert(slots, out)
	end
	return { slots = slots }
end

-- The tooltip the items view shows with the cursor at what `at` picks of a
-- slot's row
local function compareRowTooltip(slot, at)
	updateCompareSockets()
	for _, r in ipairs((compareItemRows(false))) do
		if r.slot == slot then
			local op = at(r)
			if not op then
				break
			end
			local _, tab = compareItemRows(false, op.x, op.top + op.y + 1)
			return { lines = tooltipLines(tab.itemTooltip) }
		end
	end
	error("no item in " .. tostring(slot), 0)
end

function api.compareItemTooltip(req)
	return compareRowTooltip(req.slot, function(r) return (req.compare and r.c or r.p)[1] end)
end

function api.compareEquipTooltip(req)
	return compareRowTooltip(req.slot, function(r) return r.buttons[3] end)
end

function api.compareCopyItem(req)
	local tab, entry = compareView("ITEMS")
	tab:CopyCompareItemToPrimary(req.slot, entry, req.use)
	return { }
end

-- The tree with the changes the view colours when it compares it: `added`
-- green, `removed` red and `changed` blue, and what only the other tree has
function api.compareTree(req)
	local b = build()
	local spec, other = b.spec, against(req)
	if not other then
		error("nothing to compare with", 0)
	end
	local viewer = b.treeTab.viewer
	viewer.compareSpec = other
	local nodes = { }
	for id, node in pairs(spec.nodes) do
		local red, green, blue = viewer:GetCompareNodeColor(node, other.nodes[id], spec, b, "")
		if red ~= "" then
			nodes[tostring(id)] = green == 1 and "added" or red == 1 and "removed" or blue == 1 and "changed"
		end
	end
	viewer.compareSpec = nil
	local connectors, seen = { }, { }
	-- renderConnector's colours
	local function addConnector(c)
		local c1, c2 = other.nodes[c.nodeId1], other.nodes[c.nodeId2]
		local n1, n2 = spec.nodes[c.nodeId1], spec.nodes[c.nodeId2]
		if not (c1 and c2 and n1 and n2) then
			return
		end
		local key = math.min(n1.id, n2.id) .. ":" .. math.max(n1.id, n2.id)
		local ours, theirs = (n1.alloc and n2.alloc) or false, (c1.alloc and c2.alloc) or false
		if ours ~= theirs and not seen[key] then
			seen[key] = true
			t_insert(connectors, { n1.id, n2.id, theirs and "added" or "removed" })
		end
	end
	for _, c in pairs(spec.tree.connectors) do
		addConnector(c)
	end
	for _, subGraph in pairs(spec.subGraphs) do
		for _, c in pairs(subGraph.connectors) do
			addConnector(c)
		end
	end
	table.sort(connectors, function(x, y)
		if x[1] ~= y[1] then return x[1] < y[1] end
		return x[2] < y[2]
	end)
	local only = { nodes = { }, connectors = { } }
	for id, node in pairs(other.nodes) do
		if not spec.nodes[id] and node.alloc and node.x and node.y and node.type ~= "ClassStart" and node.type ~= "AscendClassStart" then
			t_insert(only.nodes, treeNode(id, node))
		end
	end
	table.sort(only.nodes, function(x, y) return x.id < y.id end)
	local links = { }
	for id, subGraph in pairs(other.subGraphs) do
		if not spec.subGraphs[id] then
			for _, c in pairs(subGraph.connectors) do
				local c1, c2 = other.nodes[c.nodeId1], other.nodes[c.nodeId2]
				if c1 and c2 and c1.alloc and c2.alloc and not links[c1.id .. ":" .. c2.id] then
					links[c1.id .. ":" .. c2.id] = true
					t_insert(only.connectors, treeConnector(other, c))
				end
			end
		end
	end
	table.sort(only.connectors, function(x, y)
		if x.a ~= y.a then return x.a < y.a end
		return x.b < y.b
	end)
	setmetatable(connectors, { __jsontype = "array" })
	setmetatable(only.nodes, { __jsontype = "array" })
	setmetatable(only.connectors, { __jsontype = "array" })
	return { nodes = nodes, connectors = connectors, only = only }
end

-- The power report: what of the other build would change a stat, by the
-- categories `req` has not switched off; without `index`, the stats. The
-- passives by id, the others in upstream's order
function api.comparePower(req)
	local b = build()
	local tab, entry = compareView()
	b.itemsTab:UpdateSockets()
	entry.itemsTab:UpdateSockets()
	local list = tab.controls.comparePowerStatSelect.list
	if not req.index then
		local stats = { }
		for i = 2, #list do
			t_insert(stats, list[i].label)
		end
		return { stats = stats }
	end
	local stat = list[req.index + 1]
	if not stat then
		error("no such power stat", 0)
	end
	-- `pairs` of the allocated nodes, whose first with a `modKey` is
	-- calculated for all: filled in in the order of their ids
	local allocNodes = entry.spec.allocNodes
	local ids = { }
	for id in pairs(allocNodes) do
		t_insert(ids, id)
	end
	table.sort(ids)
	local sorted = { }
	for _, id in ipairs(ids) do
		sorted[id] = allocNodes[id]
	end
	entry.spec.allocNodes = sorted
	-- A group of a skill an item of the other build grants is gone after
	-- the calculation, and the report then takes the build's own last group
	-- away in its place: put one there for it
	local groups = b.skillsTab.socketGroupList
	local calcs = tab.calcs
	tab.calcs = setmetatable({ getMiscCalculator = function(...)
		local count = #groups
		local calcFunc, calcBase = calcs.getMiscCalculator(...)
		while #groups < count do
			t_insert(groups, { gemList = { } })
		end
		return calcFunc, calcBase
	end }, { __index = calcs })
	-- An option's `apply` can set another option (the boss skill presets the
	-- damage type, with its control), which the report leaves changed for its next options and
	-- in the build: take it back with the option itself, before each second
	-- `BuildModList`
	local input, before = b.configTab.input, copyTable(b.configTab.input, true)
	local damageType = b.configTab.varControls.enemyDamageType
	local enabled, selIndex = damageType.enabled, damageType.selIndex
	local builds = 0
	b.configTab.BuildModList = function(self)
		builds = builds + 1
		if builds % 2 == 0 then
			wipeTable(input)
			for k, v in pairs(before) do
				input[k] = v
			end
			damageType.enabled, damageType.selIndex = enabled, selIndex
		end
		return getmetatable(self).__index.BuildModList(self)
	end
	local ok, err = pcall(tab.ComparePowerBuilder, tab, entry, stat, {
		treeNodes = req.tree ~= false,
		items = req.items ~= false,
		skillGems = req.skillGems ~= false,
		supportGems = req.supportGems ~= false,
		config = req.config ~= false,
	})
	tab.calcs = calcs
	b.configTab.BuildModList = nil
	entry.spec.allocNodes = allocNodes
	if not ok then
		error(err, 0)
	end
	local nodes, rows = { }, { }
	for _, r in ipairs(tab.comparePowerResults) do
		local row = {
			category = r.category,
			color = r.categoryColor,
			name = r.nameColor .. r.name,
			node = r.nodeId,
			slot = r.slotName or r.itemObj and "?",
			impact = r.impact,
			text = r.combinedImpactStr,
			points = r.pathDist,
			perPoint = r.perPoint,
			perPointText = r.perPointStr,
		}
		t_insert(r.nodeId and nodes or rows, row)
	end
	tab.comparePowerResults = nil
	table.sort(nodes, function(x, y) return x.node < y.node end)
	for _, row in ipairs(rows) do
		t_insert(nodes, row)
	end
	return { rows = setmetatable(nodes, { __jsontype = "array" }) }
end

-- An item of the report as it draws its tooltip
function api.comparePowerTooltip(req)
	local b = build()
	local _, entry = compareView()
	b.itemsTab:UpdateSockets()
	entry.itemsTab:UpdateSockets()
	local slot = entry.itemsTab.slots[req.slot]
	local item = new("Item"):Item(entry.itemsTab.items[slot.selItemId].raw)
	item:NormaliseQuality()
	local tooltip = newTooltip()
	b.itemsTab:AddItemTooltip(tooltip, item)
	return { lines = tooltipLines(tooltip) }
end

-- The tree's requests with `compare` are about the build compared with
for _, name in ipairs({ "tree", "treeState", "nodePath", "nodeTooltip", "masteryOptions", "clickNode", "selectMastery" }) do
	local f = api[name]
	api[name] = function(req)
		if not req.compare or compared then
			return f(req)
		end
		local _, entry = compareView("TREE")
		compared = entry
		local errMsg, res = PCall(f, req)
		compared = nil
		if errMsg then
			error(errMsg, 0)
		end
		if entry.buildFlag then
			entry:Rebuild()
		end
		return res
	end
end

-- Dispatch: one JSON request {cmd, ...}, one JSON response. Each command is
-- followed by one frame, which recalculates when the build changed.

-- Upstream draws the build's current tab every frame, and some tabs do
-- expensive work when drawn (the tree's heat map runs node power). The web
-- UI draws its own tabs, so frames draw the cheap notes tab instead; the
-- build keeps its view mode for saving.
local function frame()
	local b = main.mode == "BUILD" and build()
	local viewMode = b and b.viewMode
	if b then
		b.viewMode = "NOTES"
	end
	runCallback("OnFrame")
	if b and b == build() then
		b.viewMode = viewMode
	end
end

-- Switches modes as main:OnFrame does at the start of a frame, so a build
-- that was just opened is not drawn with its saved view mode
function switchMode()
	while main.newMode do
		if main.mode then
			main:CallMode("Shutdown")
		end
		main.mode = main.newMode
		main.newMode = nil
		main:CallMode("Init", unpack(main.newModeArgs))
		main.newModeChangeToTree = false
	end
end

function api.handle(text)
	local req, _, err = json.decode(text)
	if not req then
		return json.encode({ error = "bad request: " .. tostring(err) })
	end
	local f = api[req.cmd]
	if type(f) ~= "function" or req.cmd == "handle" then
		return json.encode({ error = "unknown command " .. tostring(req.cmd) })
	end
	-- PCall, the host's, prints tracebacks with UPSTREAM_TRACE set
	local errMsg, res = PCall(f, req)
	if errMsg then
		return json.encode({ error = tostring(errMsg) })
	end
	errMsg = PCall(frame)
	if errMsg then
		return json.encode({ error = tostring(errMsg) })
	end
	if launch.promptMsg then
		local msg = launch.promptMsg
		launch.promptMsg = nil
		return json.encode({ error = tostring(msg) })
	end
	local eok, out = pcall(json.encode, { ok = res })
	if eok then
		return out
	end
	return json.encode({ error = "encoding the response failed: " .. tostring(out) })
end

return api
