-- A made-up character in the form of GGG's documented API (`Character`),
-- made from the open build: the input of the character import's tests
-- (`{"cmd":"oracleCharacter"}` of session.lua). What it has of each item,
-- gem and passive is what the import reads.

local t_insert = table.insert

local slotMap = {
	["Weapon 1"] = "Weapon", ["Weapon 2"] = "Offhand", ["Weapon 1 Swap"] = "Weapon2", ["Weapon 2 Swap"] = "Offhand2",
	["Helmet"] = "Helm", ["Body Armour"] = "BodyArmour", ["Gloves"] = "Gloves", ["Boots"] = "Boots",
	["Amulet"] = "Amulet", ["Ring 1"] = "Ring", ["Ring 2"] = "Ring2", ["Ring 3"] = "Ring3", ["Belt"] = "Belt",
	["Graft 1"] = "BrequelGrafts", ["Graft 2"] = "BrequelGrafts2",
	["Head"] = "VisceraHead", ["Body"] = "VisceraBody", ["Arm"] = "VisceraArm", ["Leg"] = "VisceraLeg",
}
local frameTypes = { NORMAL = 0, MAGIC = 1, RARE = 2, UNIQUE = 3, RELIC = 9 }
local catalysts = { "Attack", "Speed", "Suffix", "Life and Mana", "Caster", "Attribute", "Physical and Chaos Damage", "Resistance", "Prefix", "Defense", "Elemental Damage", "Critical" }

local function value(text)
	return { { text, 0 } }
end

-- A made-up unique id
local function uniqueId(build, item)
	return string.format("%032x%032x", #build.itemsTab.itemOrderList, item.id)
end

-- The lines of an item's mod list that its variant has, with their rolls
local function texts(item, list, f)
	for _, modLine in ipairs(list) do
		if item:CheckModLineVariant(modLine) and not modLine.addedFromBase then
			local line = modLine.line
			if modLine.range then
				line = itemLib.applyRange(line, modLine.range)
			end
			f(line, modLine)
		end
	end
end

local function plain(item, list)
	local out = { }
	texts(item, list, function(line)
		t_insert(out, line)
	end)
	return out[1] and out or nil
end

local function itemMods(item, list)
	local out = { }
	texts(item, list, function(line, modLine)
		local flags = { }
		for _, flag in ipairs({ "fractured", "crafted", "mutated", "vestigial" }) do
			flags[flag] = modLine[flag] and true or nil
		end
		-- Without a flag, the plain text the API gave until 3.29
		t_insert(out, next(flags) and { description = line, flags = flags } or line)
	end)
	return out[1] and out or nil
end

local function exportItem(build, item)
	local out = {
		id = uniqueId(build, item),
		name = item.title or "",
		typeLine = item.title and item.baseName:gsub(" %(.+%)$", "") or (item.namePrefix or "") .. item.baseName:gsub(" %(.+%)$", "") .. (item.nameSuffix or ""),
		frameType = frameTypes[item.rarity] or 0,
		ilvl = item.itemLevel or 0,
		corrupted = item.corrupted and true or nil,
		duplicated = item.mirrored and true or nil,
		split = item.split and true or nil,
		fractured = item.fractured and true or nil,
		synthesised = item.synthesised and true or nil,
		searing = item.cleansing and true or nil,
		tangled = item.tangle and true or nil,
		enchantMods = plain(item, item.enchantModLines),
		scourgeMods = plain(item, item.scourgeModLines),
		implicitMods = itemMods(item, item.implicitModLines),
		explicitMods = itemMods(item, item.explicitModLines),
		crucibleMods = plain(item, item.crucibleModLines),
		properties = { },
		requirements = { },
	}
	for key, name in pairs({ shaper = "shaper", elder = "elder", adjudicator = "warlord", basilisk = "hunter", crusader = "crusader", eyrie = "redeemer" }) do
		if item[key] then
			out.influences = out.influences or { }
			out.influences[name] = true
		end
	end
	if item.quality and item.quality > 0 then
		t_insert(out.properties, { name = "Quality", values = value("+" .. item.quality .. "%") })
	end
	if item.catalyst and item.catalyst > 0 then
		t_insert(out.properties, { name = "Quality (" .. catalysts[item.catalyst] .. " Modifiers)", values = value("+" .. (item.catalystQuality or 20) .. "%") })
	end
	if item.jewelRadiusLabel then
		t_insert(out.properties, { name = "Radius", values = value(item.jewelRadiusLabel) })
	end
	if item.limit then
		t_insert(out.properties, { name = "Limited to", values = value(tostring(item.limit)) })
	end
	if item.base.armour and item.armourData then
		for _, defence in ipairs({ { "Armour", "Armour" }, { "Evasion", "Evasion Rating" }, { "EnergyShield", "Energy Shield" }, { "Ward", "Ward" } }) do
			local v = item.armourData[defence[1]]
			if v and v > 0 then
				t_insert(out.properties, { name = defence[2], values = value(tostring(v)) })
			end
		end
	end
	if item.requirements and item.requirements.level and item.requirements.level > 0 then
		t_insert(out.requirements, { name = "Level", values = value(tostring(item.requirements.level)) })
	end
	if item.classRestriction then
		t_insert(out.requirements, { name = "Class:", values = value(item.classRestriction) })
	end
	return out
end

local function exportGem(gem, socket)
	local data = gem.gemData
	local out = {
		id = string.format("%064x", socket),
		name = "",
		typeLine = data.name,
		frameType = 4,
		support = data.grantedEffect.support or false,
		socket = socket,
		properties = {
			{ name = "Level", values = value(gem.level .. (gem.level == data.naturalMaxLevel and " (Max)" or "")) },
			{ name = "Quality", values = value("+" .. gem.quality .. "%") },
		},
	}
	if data.vaalGem then
		-- The gem's active skill gives its name
		local base = data.secondaryGrantedEffect
		out.hybrid = { isVaalGem = true, baseTypeName = base.baseTypeName or base.name }
	elseif data.grantedEffect.support then
		out.typeLine = data.name .. " Support"
	elseif data.name:match(" of ") then
		out.typeLine = data.name:gsub(" of .*$", "")
		out.hybrid = { baseTypeName = data.name }
	end
	return out
end

-- The sockets of a slot: the groups of the build in it, then the item's
-- abyssal ones with their jewels
local function socketItems(build, slotName, out, groupSlots)
	local sockets, socketed, group = { }, { }, 0
	for _, socketGroup in ipairs(build.skillsTab.socketGroupList) do
		if groupSlots[socketGroup] == slotName then
			local first = true
			for _, gem in ipairs(socketGroup.gemList) do
				if gem.gemData then
					t_insert(sockets, { group = group, sColour = ({ "R", "G", "B" })[gem.gemData.grantedEffect.color] or "W" })
					local exported = exportGem(gem, #sockets - 1)
					if first and socketGroup.imbuedSupport then
						exported.builtInSupport = "Supported by Level 1 " .. socketGroup.imbuedSupport
					end
					first = false
					t_insert(socketed, exported)
				end
			end
			group = group + 1
		end
	end
	for i = 1, 6 do
		local abyssal = build.itemsTab.slots[slotName .. " Abyssal Socket " .. i]
		local jewel = abyssal and build.itemsTab.items[abyssal.selItemId]
		if jewel then
			t_insert(sockets, { group = group, sColour = "A" })
			local exported = exportItem(build, jewel)
			exported.abyssJewel = true
			exported.socket = #sockets - 1
			t_insert(socketed, exported)
			group = group + 1
		end
	end
	out.sockets = sockets[1] and sockets or nil
	out.socketedItems = socketed[1] and socketed or nil
end

local function exportJewels(build, character)
	local spec = build.spec
	for x, nodeId in ipairs(build.latestTree.jewelSlots) do
		local slot = build.itemsTab.slots["Jewel " .. nodeId]
		local item = slot and build.itemsTab.items[slot.selItemId]
		if item then
			local jewel = exportItem(build, item)
			jewel.inventoryId = "PassiveJewels"
			jewel.x = x - 1
			t_insert(character.jewels, jewel)
		end
	end
	-- The cluster jewels' nodes under ids of the character's own
	local id = 0
	for _, subGraph in pairs(spec.subGraphs) do
		local proxy = subGraph.parentSocket.expansionJewel and subGraph.parentSocket.expansionJewel.proxy
		if proxy then
			local groupId = "expansion_" .. id
			local group, nodes = { proxy = proxy, nodes = { } }, { }
			for _, node in ipairs(subGraph.nodes) do
				local key = tostring(id)
				t_insert(group.nodes, key)
				nodes[key] = {
					group = groupId,
					orbit = node.o,
					orbitIndex = node.oidx,
					name = node.dn,
					isMastery = node.type == "Mastery" or nil,
					isKeystone = node.type == "Keystone" or nil,
				}
				if spec.allocNodes[node.id] then
					t_insert(character.passives.hashes_ex, id)
				end
				id = id + 1
			end
			character.passives.jewel_data[tostring(id)] = {
				type = "JewelPassiveTreeExpansion",
				subgraph = { groups = { [groupId] = group }, nodes = nodes },
			}
		end
	end
end

-- The slot of each socket group: a group without one goes into the worn
-- items with sockets in turn
local function slotsOfGroups(build)
	local worn, slots, turn = { }, { }, 0
	for _, slot in ipairs(build.itemsTab.orderedSlots) do
		local item = slotMap[slot.slotName] and build.itemsTab.items[slot.selItemId]
		if item and item.base.socketLimit then
			t_insert(worn, slot.slotName)
		end
	end
	for _, socketGroup in ipairs(build.skillsTab.socketGroupList) do
		if not socketGroup.source then
			slots[socketGroup] = socketGroup.slot
			if not socketGroup.slot and worn[1] then
				slots[socketGroup] = worn[turn % #worn + 1]
				turn = turn + 1
			end
		end
	end
	return slots
end

local clusters = {
	["Large Cluster Jewel"] = [[
Rarity: RARE
Made Up Bough
Large Cluster Jewel
Crafted: true
Cluster Jewel Skill: affliction_fire_damage
Cluster Jewel Node Count: 8
Implicits: 3
{crafted}Adds 8 Passive Skills
{crafted}2 Added Passive Skills are Jewel Sockets
{crafted}Added Small Passive Skills grant: 12% increased Fire Damage
1 Added Passive Skill is Prismatic Heart
1 Added Passive Skill is Widespread Destruction]],
	["Medium Cluster Jewel"] = [[
Rarity: RARE
Made Up Branch
Medium Cluster Jewel
Crafted: true
Cluster Jewel Skill: affliction_fire_damage_over_time_multiplier
Cluster Jewel Node Count: 5
Implicits: 3
{crafted}Adds 5 Passive Skills
{crafted}1 Added Passive Skill is a Jewel Socket
{crafted}Added Small Passive Skills grant: +4% to Fire Damage over Time Multiplier
1 Added Passive Skill is Burning Bright]],
}

-- Cluster jewels in the build: a large one in a socket of the tree that
-- takes it and a medium one in the large one's socket, with all their nodes
-- but two
local function addClusters(build)
	local spec, itemsTab = build.spec, build.itemsTab
	local function socket(size, parents)
		local found
		for id, node in pairs(spec.nodes) do
			local expansion = node.expansionJewel
			if expansion and expansion.size == size and (parents or not expansion.parent)
				and (not parents or parents[id]) and itemsTab.sockets[id] and (not found or id < found) then
				found = id
			end
		end
		return found
	end
	local function equip(base, id)
		local item = new("Item"):Item(clusters[base])
		itemsTab:AddItem(item, true)
		itemsTab.sockets[id]:SetSelItemId(item.id)
		itemsTab:PopulateSlots()
		spec:BuildClusterJewelGraphs()
	end
	local function take(parentId)
		local left, sockets = 2, { }
		for _, subGraph in pairs(spec.subGraphs) do
			if subGraph.parentSocket.id == parentId then
				for _, node in ipairs(subGraph.nodes) do
					if node.expansionJewel then
						sockets[node.id] = true
						spec:AllocNode(node)
					elseif node.type == "Normal" and left > 0 and not node.alloc then
						left = left - 1
					elseif node.type ~= "Mastery" then
						spec:AllocNode(node)
					end
				end
			end
		end
		return sockets
	end
	local large = socket(2)
	if not spec.nodes[large].alloc then
		spec:AllocNode(spec.nodes[large])
	end
	equip("Large Cluster Jewel", large)
	local medium = socket(1, take(large))
	equip("Medium Cluster Jewel", medium)
	take(medium)
	spec:BuildClusterJewelGraphs()
end

-- The build's character; `opts.guardian`: with an Animated Guardian that
-- wears the build's items; `opts.withClusters`: with cluster jewels
return function(build, opts)
	if opts.withClusters then
		addClusters(build)
	end
	local spec, itemsTab = build.spec, build.itemsTab
	local class = spec.curAscendClassId ~= 0 and spec.curAscendClass or spec.curClass
	local character = {
		id = string.format("%064x", build.characterLevel),
		name = opts.name or "MadeUp_Exile",
		realm = "pc",
		league = spec.treeVersion:match("_ruthless") and "Ruthless Standard" or "Standard",
		class = class.name,
		level = build.characterLevel,
		experience = 0,
		equipment = { },
		jewels = { },
		passives = {
			hashes = { },
			hashes_ex = { },
			mastery_effects = { },
			skill_overrides = { },
			jewel_data = { },
		},
	}
	local passives = character.passives
	for nodeId, node in pairs(spec.allocNodes) do
		if node.type ~= "ClassStart" and node.type ~= "AscendClassStart" and nodeId < 65536 and not node.expansionSkill
			and spec.tree.nodes[nodeId] and build.latestTree.nodes[nodeId]
			and not (node.expansionJewel and node.expansionJewel.parent) then
			t_insert(passives.hashes, nodeId)
		end
	end
	table.sort(passives.hashes)
	for nodeId, effect in pairs(spec.masterySelections) do
		if spec.allocNodes[nodeId] then
			passives.mastery_effects[tostring(nodeId)] = effect
		end
	end
	for nodeId, override in pairs(spec.hashOverrides) do
		passives.skill_overrides[tostring(nodeId)] = { name = override.dn, icon = override.icon, activeEffectImage = override.activeEffectImage }
	end
	if (spec.curSecondaryAscendClassId or 0) ~= 0 and spec.curSecondaryAscendClass then
		passives.alternate_ascendancy = spec.curSecondaryAscendClass.id
	end
	local input = build.configTab.input
	passives.bandit_choice = input.bandit and input.bandit ~= "None" and input.bandit or "Eramir"
	passives.pantheon_major = input.pantheonMajorGod ~= "None" and input.pantheonMajorGod or nil
	passives.pantheon_minor = input.pantheonMinorGod ~= "None" and input.pantheonMinorGod or nil

	local groupSlots = slotsOfGroups(build)
	for _, slot in ipairs(itemsTab.orderedSlots) do
		local item = itemsTab.items[slot.selItemId]
		local flask = slot.slotName:match("^Flask (%d)$")
		if item and (slotMap[slot.slotName] or flask) then
			local out = exportItem(build, item)
			if flask then
				out.inventoryId = "Flask"
				out.x = tonumber(flask) - 1
			else
				out.inventoryId = slotMap[slot.slotName]
				socketItems(build, slot.slotName, out, groupSlots)
			end
			t_insert(character.equipment, out)
		end
	end
	exportJewels(build, character)
	if opts.guardian then
		character.guardian = { }
		for _, slotName in ipairs({ "Weapon 1", "Helmet", "Body Armour", "Gloves", "Boots" }) do
			local item = itemsTab.items[itemsTab.slots[slotName].selItemId]
			if item then
				local out = exportItem(build, item)
				-- Another item than the player's
				out.id = "f" .. out.id:sub(2)
				out.inventoryId = slotMap[slotName]
				t_insert(character.guardian, out)
			end
		end
	end
	return character
end
