use brickwright::Engine;

const HELPERS: &str = r#"
    function near(a, b)
        local d = (a - b).magnitude
        assert(d < 1e-3, tostring(a) .. " is not " .. tostring(b))
    end
    X, Y, Z = Vector3.new(1, 0, 0), Vector3.new(0, 1, 0), Vector3.new(0, 0, 1)
    quarter = math.pi / 2
"#;

fn run(source: &str) {
    let engine = Engine::new().unwrap();
    engine.run("helpers", HELPERS).unwrap();
    if let Err(e) = engine.run("test", source) {
        panic!("{e}");
    }
}

#[test]
fn constructors() {
    run(r#"
        assert(CFrame.new() == CFrame.new(0, 0, 0))
        assert(CFrame.new(Vector3.new(1, 2, 3)) == CFrame.new(1, 2, 3))
        assert(tostring(CFrame.new(1, 2, 3)) == "1, 2, 3, 1, 0, 0, 0, 1, 0, 0, 0, 1")
        local c = CFrame.new(1, 2, 3)
        assert(c.x == 1 and c.Y == 2 and c.p == Vector3.new(1, 2, 3))
        near(c.lookVector, -Z)
        -- A quaternion for a quarter turn about Y.
        local h = math.sqrt(0.5)
        near(CFrame.new(0, 0, 0, 0, h, 0, h) * X, -Z)
        assert(not pcall(CFrame.new, 1, 2))
        assert(not pcall(CFrame.new, "x", 2, 3))
    "#);
}

#[test]
fn rotations_turn_the_right_way() {
    run(r#"
        near(CFrame.Angles(quarter, 0, 0) * Y, Z)
        near(CFrame.Angles(0, quarter, 0) * Z, X)
        near(CFrame.Angles(0, 0, quarter) * X, Y)
        near(CFrame.fromAxisAngle(Y * 5, quarter) * Z, X)
        -- X is the outermost turn.
        local c = CFrame.Angles(0.3, 0.5, 0.7)
        local steps = CFrame.Angles(0.3, 0, 0) * CFrame.Angles(0, 0.5, 0) * CFrame.Angles(0, 0, 0.7)
        near(c * Vector3.new(1, 2, 3), steps * Vector3.new(1, 2, 3))
        near(Vector3.new(c:toEulerAnglesXYZ()), Vector3.new(0.3, 0.5, 0.7))
        near(Vector3.new(CFrame.Angles(0, quarter, 0):toEulerAnglesXYZ()), Vector3.new(0, quarter, 0))
    "#);
}

#[test]
fn components_round_trip() {
    run(r#"
        local c = CFrame.new(4, 5, 6) * CFrame.Angles(0.3, 0.5, 0.7)
        assert(select('#', c:components()) == 12)
        assert(CFrame.new(c:components()) == c)
        local _, _, _, _, _, r02 = c:components()
        assert(math.abs(r02 - math.sin(0.5)) < 1e-5)
    "#);
}

#[test]
fn look_at() {
    run(r#"
        local c = CFrame.new(Vector3.new(0, 5, 0), Vector3.new(10, 5, 0))
        near(c.lookVector, X) near(c.upVector, Y) near(c.rightVector, Z)
        local down = CFrame.new(Vector3.new(0, 5, 0), Vector3.new(0, 0, 0))
        near(down.lookVector, -Y)
        near(down.rightVector:Cross(down.upVector), -down.lookVector)
        assert(CFrame.new(X, X) == CFrame.new(X))
    "#);
}

#[test]
fn combining_and_spaces() {
    run(r#"
        local a = CFrame.new(1, 2, 3) * CFrame.Angles(0.3, 0.5, 0.7)
        local b = CFrame.new(-4, 0, 2) * CFrame.Angles(1, 0, 0.2)
        local p = Vector3.new(7, 8, 9)
        near((a * b) * p, a * (b * p))
        near((a * a:inverse()) * p, p)
        near(a:toWorldSpace(a:toObjectSpace(b)) * p, b * p)
        near(a:pointToObjectSpace(a:pointToWorldSpace(p)), p)
        near(a:vectorToObjectSpace(a:vectorToWorldSpace(p)), p)
        near((a + X).p, a.p + X) near((a - X).p, a.p - X)
        near((a + X).lookVector, a.lookVector)
        local half = CFrame.new():lerp(CFrame.new(10, 0, 0) * CFrame.Angles(0, 1, 0), 0.5)
        near(half.p, X * 5) near(half * Z, CFrame.new(5, 0, 0) * CFrame.Angles(0, 0.5, 0) * Z)
        assert(not pcall(function() return a * 2 end))
        assert(not pcall(function() return a + b end))
    "#);
}

#[test]
fn parts_have_cframes() {
    run(r#"
        local p = Instance.new("Part", workspace)
        assert(p.CFrame == CFrame.new())
        local c = CFrame.new(1, 2, 3) * CFrame.Angles(0.3, 0.5, 0.7)
        p.CFrame = c
        near(p.Position, Vector3.new(1, 2, 3)) near(p.CFrame.lookVector, c.lookVector)
        p.Position = Vector3.new(9, 9, 9)
        near(p.CFrame.lookVector, c.lookVector)
        p.Rotation = Vector3.new(0, 90, 0)
        near(p.CFrame.lookVector, -X) near(p.Rotation, Vector3.new(0, 90, 0))
        assert(not pcall(function() p.CFrame = CFrame.new(0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0) end))
        assert(not pcall(function() p.CFrame = CFrame.new(0 / 0, 0, 0) end))
        assert(not pcall(function() p.CFrame = X end))
        near(p.Position, Vector3.new(9, 9, 9))
    "#);
}

#[test]
fn many_small_turns_stay_accurate() {
    run(r#"
        local p = Instance.new("Part", workspace)
        for i = 1, 10000 do p.CFrame = p.CFrame * CFrame.Angles(0.01, 0.02, 0.03) end
        local c = p.CFrame
        assert(math.abs(c.lookVector.magnitude - 1) < 1e-4)
        assert(math.abs(c.lookVector:Dot(c.upVector)) < 1e-4)
    "#);
}

#[test]
fn rotated_parts_collide_by_their_real_shape() {
    let engine = Engine::new().unwrap();
    let script = r#"
        local floor = Instance.new("Part", workspace)
        floor.Anchored = true
        floor.Size = Vector3.new(50, 1, 50)
        floor.Position = Vector3.new(0, -0.5, 0)
        plank = Instance.new("Part", workspace)
        plank.Size = Vector3.new(10, 1, 4)
        plank.CFrame = CFrame.new(0, 7, 0) * CFrame.Angles(0, 0, math.pi / 2)
    "#;
    engine.run("test", script).unwrap();
    engine.step(0.4);
    let check = "assert(math.abs(plank.Position.Y - 5) < 0.1, plank.Position.Y)";
    engine.run("check", check).unwrap();
}

#[test]
fn brick_colors() {
    run(r#"
        local red = BrickColor.new("Bright red")
        assert(red.Name == "Bright red" and red.Number == 21 and tostring(red) == "Bright red")
        assert(red == BrickColor.new(21) and red == BrickColor.Red())
        assert(red.Color == Color3.fromRGB(196, 40, 28) and red.r == red.Color.r)
        assert(BrickColor.new(196 / 255, 40 / 255, 28 / 255) == red)
        assert(BrickColor.new(red.Color) == red)
        assert(BrickColor.new("No such color").Name == "Medium stone grey")
        assert(BrickColor.new(99999).Name == "Medium stone grey")
        assert(BrickColor.random().Name and not pcall(BrickColor.new))
    "#);
}

#[test]
fn part_colors_stay_in_step() {
    run(r#"
        local p = Instance.new("Part")
        assert(p.BrickColor.Name == "Medium stone grey")
        p.BrickColor = BrickColor.new("Bright blue")
        assert(p.Color == BrickColor.new("Bright blue").Color)
        p.Color = Color3.fromRGB(195, 41, 29)
        assert(p.BrickColor.Name == "Bright red" and p.Color == Color3.fromRGB(195, 41, 29))
        assert(not pcall(function() p.BrickColor = "Bright red" end))
    "#);
}
