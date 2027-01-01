use brickwright::Engine;

fn run(source: &str) {
    if let Err(e) = Engine::new().unwrap().run("test", source) {
        panic!("{e}");
    }
}

#[test]
fn creates_and_parents() {
    run(r#"
        local p = Instance.new("Part")
        assert(p.Name == "Part" and p.ClassName == "Part" and p.Parent == nil)
        p.Name = "Brick"
        p.Parent = workspace
        assert(workspace.Brick == p and p.Parent == workspace)
        assert(game.Workspace == workspace and tostring(p) == "Brick")
        assert(p:GetFullName() == "Workspace.Brick")
        assert(p:IsA("BasePart") and p:IsA("Instance") and not p:IsA("Model"))
        assert(p:IsDescendantOf(game))
        p.Parent = nil
        assert(#workspace:GetChildren() == 0)
    "#);
}

#[test]
fn handles_work_as_table_keys() {
    run(r#"
        local p = Instance.new("Part", workspace)
        local seen = { [p] = true }
        collectgarbage()
        assert(seen[workspace:GetChildren()[1]])
    "#);
}

#[test]
fn finds_children() {
    run(r#"
        local m = Instance.new("Model", workspace)
        local p = Instance.new("Part", m)
        assert(workspace:FindFirstChild("Part") == nil)
        assert(workspace:FindFirstChild("Part", true) == p)
    "#);
}

#[test]
fn events_fire_in_order_and_disconnect() {
    run(r#"
        local log = {}
        local m = Instance.new("Model", workspace)
        workspace.ChildRemoved:connect(function(c) log[#log + 1] = "removed " .. c.Name end)
        local conn = m.ChildAdded:Connect(function(c)
            assert(c.Parent == m)
            log[#log + 1] = "added " .. c.Name
        end)
        local p = Instance.new("Part", workspace)
        p.Parent = m
        p.Parent = m
        assert(table.concat(log, ",") == "removed Part,added Part", table.concat(log, ","))
        assert(conn.connected)
        conn:disconnect()
        assert(not conn.connected)
        Instance.new("Part", m)
        assert(#log == 2)
    "#);
}

#[test]
fn handlers_can_change_the_tree() {
    run(r#"
        local m = Instance.new("Model", workspace)
        workspace.ChildAdded:connect(function(c) c.Parent = m end)
        local p = Instance.new("Part", workspace)
        assert(p.Parent == m)
    "#);
}

#[test]
fn failing_handler_does_not_stop_others() {
    run(r#"
        local ran = false
        workspace.ChildAdded:connect(function() error("expected in test output") end)
        workspace.ChildAdded:connect(function() ran = true end)
        Instance.new("Part", workspace)
        assert(ran)
    "#);
}

#[test]
fn runaway_handlers_are_stopped() {
    run(r#"
        workspace.ChildAdded:connect(function() Instance.new("Part", workspace) end)
        Instance.new("Part", workspace)
    "#);
}

#[test]
fn destroy_detaches_and_locks_everything_below() {
    run(r#"
        local m = Instance.new("Model", workspace)
        local p = Instance.new("Part", m)
        local removed
        workspace.ChildRemoved:connect(function(c) removed = c end)
        m:Destroy()
        m:Destroy()
        assert(removed == m and m.Parent == nil and p.Parent == nil)
        assert(not pcall(function() p.Parent = workspace end))
        assert(not pcall(function() workspace:Destroy() end))
        assert(not pcall(function() game:Destroy() end))
    "#);
}

#[test]
fn rejects_bad_operations() {
    run(r#"
        local function fails(text, f)
            local ok, err = pcall(f)
            assert(not ok, "should have failed: " .. text)
            assert(tostring(err):find(text, 1, true), tostring(err))
        end
        local a = Instance.new("Model", workspace)
        local b = Instance.new("Model", a)
        fails("loop", function() a.Parent = b end)
        fails("loop", function() a.Parent = a end)
        fails("locked", function() workspace.Parent = nil end)
        fails("cannot create", function() Instance.new("Workspace") end)
        fails("cannot create", function() Instance.new("Nope") end)
        fails("not a valid member", function() return a.Missing end)
        fails("not a valid member", function() a.Missing = 1 end)
        fails("read-only", function() a.ClassName = "Part" end)
        assert(a.Parent == workspace and b.Parent == a)
    "#);
}

#[test]
fn scripts_cannot_reach_the_host() {
    run(r#"
        for _, name in ipairs { "io", "os", "require", "package", "debug",
                                "dofile", "loadfile", "load", "loadstring" } do
            assert(getfenv()[name] == nil, name)
        end
    "#);
}

#[test]
fn vector_math() {
    run(r#"
        local a, b = Vector3.new(1, 2, 3), Vector3.new(4, 5, 6)
        assert(a + b == Vector3.new(5, 7, 9) and b - a == Vector3.new(3, 3, 3))
        assert(a * 2 == 2 * a and (a * 2).Y == 4 and b / 2 == Vector3.new(2, 2.5, 3))
        assert(-a == Vector3.new(-1, -2, -3) and a * b == Vector3.new(4, 10, 18))
        assert(a:Dot(b) == 32 and a:Cross(b) == Vector3.new(-3, 6, -3))
        assert(Vector3.new(3, 4, 0).magnitude == 5 and Vector3.new(0, 9, 0).unit.y == 1)
        assert(Vector3.new() == Vector3.new(0, 0, 0) and tostring(a) == "1, 2, 3")
        assert(not pcall(function() return a + 1 end))
    "#);
}

#[test]
fn part_properties() {
    run(r#"
        local p = Instance.new("Part", workspace)
        p.Position = Vector3.new(1, 2, 3)
        p.Size = Vector3.new(-5, 2, 2)
        p.Color = Color3.new(2, 0.5, 0)
        assert(p.Position == Vector3.new(1, 2, 3))
        assert(p.Size.X > 0 and p.Size.Y == 2)
        assert(p.Color == Color3.new(1, 0.5, 0))
        assert(not pcall(function() p.Position = Vector3.new(0 / 0, 0, 0) end))
        assert(not pcall(function() p.Position = 5 end))
        assert(not pcall(function() p.Color = Vector3.new() end))
        assert(not pcall(function() return workspace.Position end))
        assert(p.Position == Vector3.new(1, 2, 3))
    "#);
}

#[test]
fn only_parts_in_the_workspace_are_visible() {
    let engine = Engine::new().unwrap();
    let script = r#"
        local m = Instance.new("Model", workspace)
        Instance.new("Part", m)
        Instance.new("Part", workspace)
        Instance.new("Part")
        Instance.new("Part", workspace):Destroy()
    "#;
    engine.run("test", script).unwrap();
    assert_eq!(engine.parts().len(), 2);
}
