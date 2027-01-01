local function part(size, position, color, anchored)
    local p = Instance.new("Part")
    p.Size = size
    p.Position = position
    p.Color = color
    p.Anchored = anchored
    p.Parent = workspace
    return p
end

part(Vector3.new(90, 1, 60), Vector3.new(0, -0.5, 0), Color3.fromRGB(85, 155, 70), true)

-- Lights up when something lands on it.
local pad = part(Vector3.new(16, 0.4, 16), Vector3.new(28, 0.2, 0), Color3.new(0.3, 0.3, 0.3), true)
pad.Touched:connect(function(other)
    pad.Color = other.Color
    wait(0.3)
    pad.Color = Color3.new(0.3, 0.3, 0.3)
end)

-- Colorful blocks rain onto the pad.
spawn(function()
    while true do
        local drop = part(Vector3.new(2, 2, 2),
            Vector3.new(28 + math.random(-5, 5), 30, math.random(-5, 5)),
            Color3.new(math.random(), math.random(), math.random()), false)
        delay(6, function() drop:Destroy() end)
        wait(0.4)
    end
end)

-- Build a wall, knock it down, repeat.
while true do
    local wall = Instance.new("Model", workspace)
    for row = 0, 6 do
        for column = -3, 3 do
            local shift = (row % 2) * 2 - 1
            local brick = part(Vector3.new(2, 2, 4), Vector3.new(-5, row * 2 + 1, column * 4 + shift),
                Color3.fromRGB(190, 80 + row * 12, 60), false)
            brick.Parent = wall
        end
    end
    wait(2)
    local ball = part(Vector3.new(6, 6, 6), Vector3.new(-38, 8, 0), Color3.fromRGB(60, 60, 70), false)
    ball.Velocity = Vector3.new(130, 15, 0)
    wait(5)
    ball:Destroy()
    wall:Destroy()
end
