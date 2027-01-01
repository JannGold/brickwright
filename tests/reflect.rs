use brickwright::Engine;

fn run(engine: &Engine, source: &str) {
    if let Err(e) = engine.run("test", source) {
        panic!("{e}");
    }
}

fn check(source: &str) {
    run(&Engine::new().unwrap(), source);
}

#[test]
fn documented_classes_can_be_made_and_configured() {
    check(
        r#"
        local d = Instance.new("Decal", workspace)
        d.Texture = "http://www.roblox.com/asset/?id=1"
        d.Face = "Back"
        assert(d.Texture == "http://www.roblox.com/asset/?id=1" and d.Face == Enum.NormalId.Back)
        assert(d:clone().Face == Enum.NormalId.Back)
        assert(d.className == "Decal" and d:IsA("FaceInstance") and not d:IsA("BasePart"))
        local mesh = Instance.new("BlockMesh", workspace)
        assert(mesh.Scale == Vector3.new(1, 1, 1))
        mesh.Scale = Vector3.new(2, 1, 1)
        assert(mesh.Scale.X == 2)
        for _, class in ipairs { "BasePart", "Lighting", "Players", "Nonsense" } do
            assert(not pcall(Instance.new, class), class)
        end
    "#,
    );
}

#[test]
fn stored_properties_are_checked() {
    check(
        r#"
        local d = Instance.new("Decal")
        assert(not pcall(function() d.Face = "Sideways" end))
        assert(not pcall(function() d.Face = Enum.SurfaceType.Smooth end))
        assert(not pcall(function() d.Nonsense = 1 end))
        assert(not pcall(function() d.Transparency = "see-through" end))
        assert(not pcall(function() game.Players.LocalPlayer = d end))
        assert(game.Players.LocalPlayer == nil)
        local v = Instance.new("BoolValue")
        assert(not pcall(function() v.Value = 1 end) and v.Value == false)
    "#,
    );
}

#[test]
fn enums() {
    check(
        r#"
        local smooth = Enum.SurfaceType.Smooth
        assert(smooth == Enum.SurfaceType.Smooth and smooth.Name == "Smooth" and smooth.Value == 0)
        assert(tostring(smooth) == "Enum.SurfaceType.Smooth")
        assert(not pcall(function() return Enum.Nope end))
        assert(not pcall(function() return Enum.SurfaceType.Nope end))
        local p = Instance.new("Part")
        p.TopSurface = Enum.SurfaceType.Studs
        p.formFactor = Enum.FormFactor.Plate
        assert(({ [p.TopSurface] = true })[Enum.SurfaceType.Studs])
        assert(p.FormFactor == Enum.FormFactor.Plate)
        p.BottomSurface = 0
        assert(p.BottomSurface == smooth)
    "#,
    );
}

#[test]
fn value_objects_and_changed() {
    check(
        r#"
        local n = Instance.new("IntValue", workspace)
        local seen = {}
        n.Changed:connect(function(v) seen[#seen + 1] = v end)
        n.Value = 5
        n.Name = "Score"
        assert(workspace.Score.Value == 5 and seen[1] == 5 and seen[2] == "Name")
        local o = Instance.new("ObjectValue")
        assert(o.Value == nil)
        o.Value = n
        assert(o.Value == n)
        o.Value = nil
        assert(o.Value == nil)
        local p = Instance.new("Part")
        p.Changed:connect(function(name) seen.part = name end)
        p.Transparency = 0.5
        assert(seen.part == "Transparency")
    "#,
    );
}

#[test]
fn children_can_share_a_name_with_a_property() {
    check(
        r#"
        local d = Instance.new("Decal", workspace)
        local v = Instance.new("IntValue", d)
        v.Name = "Color3"
        assert(d.Color3 == v)
        d.Color3 = Color3.new(1, 0, 0)
        assert(d.Color3 == Color3.new(1, 0, 0))
    "#,
    );
}

#[test]
fn events_can_be_waited_for() {
    let engine = Engine::new().unwrap();
    run(
        &engine,
        r#"
        n = Instance.new("IntValue", workspace)
        spawn(function() got = n.Changed:wait() again = n.Changed:wait() wait(0.1) done = true end)
        game.Players.PlayerAdded:connect(function() error("nobody can join") end)
    "#,
    );
    engine.step(0.1);
    run(
        &engine,
        "assert(got == nil) n.Value = 3 assert(got == 3 and not again) n.Value = 4",
    );
    engine.step(0.2);
    run(&engine, "assert(again == 4 and done)");
}

#[test]
fn time_of_day() {
    let engine = Engine::new().unwrap();
    assert_eq!(engine.daylight(), 1.0);
    run(
        &engine,
        r#"
        local l = game.Lighting
        assert(l.TimeOfDay == "14:00:00" and l:getMinutesAfterMidnight() == 840)
        l:setMinutesAfterMidnight(90.5)
        assert(l.TimeOfDay == "01:30:30" and math.abs(l.ClockTime - 1.508) < 0.01)
        assert(not pcall(function() l.TimeOfDay = "noon" end))
        assert(not pcall(function() workspace:getMinutesAfterMidnight() end))
        l.TimeOfDay = "24:00:00"
        assert(l.TimeOfDay == "00:00:00")
    "#,
    );
    assert_eq!(engine.daylight(), 0.0);
}

#[test]
fn vector2() {
    check(
        r#"
        local a = Vector2.new(3, 4)
        assert(a.x == 3 and a.Y == 4 and a.magnitude == 5)
        assert(a + Vector2.new(1, 1) == Vector2.new(4, 5) and a * 2 == Vector2.new(6, 8))
        assert(-a == Vector2.new(-3, -4) and tostring(a) == "3, 4")
    "#,
    );
}
