print("Hello from " .. _VERSION)

workspace.ChildAdded:connect(function(child)
    print("added: " .. child.Name .. " (" .. child.ClassName .. ")")
end)

local tower = Instance.new("Model")
tower.Name = "Tower"
tower.Parent = workspace

for i = 1, 3 do
    local brick = Instance.new("Part", tower)
    brick.Name = "Brick" .. i
    brick.Anchored = true
    brick.Position = Vector3.new(0, i - 0.5, 0)
end

for _, brick in ipairs(workspace.Tower:GetChildren()) do
    print(brick:GetFullName())
end
