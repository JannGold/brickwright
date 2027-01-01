local function part(name, size, position, color)
    local p = Instance.new("Part")
    p.Name = name
    p.Anchored = true
    p.Size = size
    p.Position = position
    p.Color = color
    p.Parent = workspace
    return p
end

local stone = Color3.fromRGB(165, 165, 170)
local dark = Color3.fromRGB(120, 120, 128)
local red = Color3.fromRGB(200, 50, 40)

part("Ground", Vector3.new(80, 1, 80), Vector3.new(0, -0.5, 0), Color3.fromRGB(85, 155, 70))

for _, x in ipairs { -20, 20 } do
    for _, z in ipairs { -20, 20 } do
        part("Tower", Vector3.new(8, 18, 8), Vector3.new(x, 9, z), stone)
        part("Roof", Vector3.new(10, 2, 10), Vector3.new(x, 19, z), red)
    end
end

part("BackWall", Vector3.new(32, 10, 3), Vector3.new(0, 5, -20), dark)
part("LeftWall", Vector3.new(3, 10, 32), Vector3.new(-20, 5, 0), dark)
part("RightWall", Vector3.new(3, 10, 32), Vector3.new(20, 5, 0), dark)
part("FrontWall", Vector3.new(11, 10, 3), Vector3.new(-10.5, 5, 20), dark)
part("FrontWall", Vector3.new(11, 10, 3), Vector3.new(10.5, 5, 20), dark)

-- A spiral staircase in the courtyard.
for i = 0, 15 do
    local angle = i * math.pi / 6
    local offset = Vector3.new(math.cos(angle), 0, math.sin(angle)) * 6
    part("Step" .. i, Vector3.new(4, 1, 4), offset + Vector3.new(0, i + 0.5, 0),
        Color3.new(1, 0.85 - i * 0.04, 0.2))
end

print("Built " .. #workspace:GetChildren() .. " parts")
