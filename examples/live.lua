local function part(size, position, color)
    local p = Instance.new("Part")
    p.Anchored = true
    p.Size = size
    p.Position = position
    p.Color = color
    p.Parent = workspace
    return p
end

part(Vector3.new(60, 1, 60), Vector3.new(0, -0.5, 0), Color3.fromRGB(70, 75, 90))

-- A dance floor that changes color.
local tiles = {}
for x = -2, 2 do
    for z = -2, 2 do
        tiles[#tiles + 1] = part(Vector3.new(4.6, 0.4, 4.6), Vector3.new(x * 5, 0.2, z * 5),
            Color3.new(1, 1, 1))
    end
end
spawn(function()
    while true do
        for _, tile in ipairs(tiles) do
            tile.Color = Color3.new(math.random(), math.random(), math.random())
        end
        wait(0.5)
    end
end)

-- Blocks that circle above it.
for i = 1, 6 do
    local block = part(Vector3.new(3, 3, 3), Vector3.new(0, 8, 0), Color3.fromRGB(255, 190, 40))
    spawn(function()
        while true do
            local angle = time() + i * math.pi / 3
            block.Position = Vector3.new(
                math.cos(angle) * 18, 8 + math.sin(time() * 2 + i) * 3, math.sin(angle) * 18)
            wait()
        end
    end)
end

-- A tower that builds itself, then disappears and starts again.
while true do
    local tower = Instance.new("Model", workspace)
    for i = 1, 12 do
        local brick = part(Vector3.new(4, 1.8, 4), Vector3.new(0, i * 2 - 0.6, 0),
            Color3.new(0.9, 0.2 + i * 0.05, 0.2))
        brick.Parent = tower
        wait(0.25)
    end
    wait(1)
    tower:Destroy()
end
