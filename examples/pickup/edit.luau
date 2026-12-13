-- One command on the pickup authoring sample: move west, set its value
-- and attach the same declared mesh as east. Saving is a separate choice.
local catalog = assert(project.list())
local name = catalog.documents[1]
local doc = assert(project.read(name))
local west = doc.scene.records.west
local mesh = doc.scene.records.east.mesh
assert(west.mesh == nil and catalog.assets[mesh] == "mesh.json")
assert(west.properties.amount == 25 and west.translation[1] == 2)

local candidate = doc.source:gsub('parent = "lane"', 'parent = "lane"\nmesh = "' .. mesh .. '"', 1)
candidate = candidate:gsub("amount = 25", "amount = 40", 1)
candidate = candidate:gsub("%[2, 1, 3%]", "[1, 1, 3]", 1)
return project.edit(name, doc.revision, candidate)
