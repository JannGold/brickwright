local function part(size, cframe, color, anchored)
    local p = Instance.new("Part")
    p.Size = size
    p.CFrame = cframe
    p.BrickColor = BrickColor.new(color)
    p.Anchored = anchored
    p.Parent = workspace
    return p
end

part(Vector3.new(70, 1, 70), CFrame.new(0, -0.5, 0), "Bright green", true)

-- A windmill: blades placed around a hub by multiplying CFrames.
part(Vector3.new(5, 20, 5), CFrame.new(0, 10, 0), "Brick yellow", true)
local blades = {}
for i = 1, 4 do
    blades[i] = part(Vector3.new(2, 11, 0.5), CFrame.new(), "White", true)
end
spawn(function()
    while true do
        local hub = CFrame.new(0, 17, 3.2) * CFrame.Angles(0, 0, time())
        for i, blade in ipairs(blades) do
            blade.CFrame = hub * CFrame.Angles(0, 0, i * math.pi / 2) * CFrame.new(0, 6, 0)
        end
        wait()
    end
end)

-- Dominoes in a ring, each one turned to face the next.
local colors = { "Bright red", "Bright orange", "Bright yellow", "Lime green", "Bright blue", "Bright violet" }
while true do
    local ring = {}
    local count = 44
    for i = 1, count do
        local place = CFrame.Angles(0, -i * 2 * math.pi / count, 0) * CFrame.new(22, 2.5, 0)
        ring[i] = part(Vector3.new(3, 5, 0.8), place, colors[i % #colors + 1], false)
        ring[i].Parent = workspace
    end
    wait(1)
    ring[1].Velocity = ring[1].CFrame.lookVector * -14
    wait(9)
    for _, domino in ipairs(ring) do
        domino:Destroy()
    end
end
