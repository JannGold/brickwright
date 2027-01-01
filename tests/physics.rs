use brickwright::Engine;

const FLOOR: &str = r#"
    floor = Instance.new("Part", workspace)
    floor.Anchored = true
    floor.Size = Vector3.new(50, 1, 50)
    floor.Position = Vector3.new(0, -0.5, 0)
    function block(y)
        local p = Instance.new("Part", workspace)
        p.Size = Vector3.new(2, 2, 2)
        p.Position = Vector3.new(0, y, 0)
        return p
    end
"#;

fn world(source: &str) -> Engine {
    let engine = Engine::new().unwrap();
    run(&engine, FLOOR);
    run(&engine, source);
    engine
}

fn run(engine: &Engine, source: &str) {
    if let Err(e) = engine.run("test", source) {
        panic!("{e}");
    }
}

fn settle(engine: &Engine) {
    for _ in 0..600 {
        if !engine.is_busy() {
            return;
        }
        engine.step(1.0 / 60.0);
    }
    panic!("parts never came to rest");
}

#[test]
fn falls_at_the_right_speed() {
    let engine = world("p = block(100)");
    engine.step(0.5);
    // Half of g * t^2 is 24.5 studs.
    run(
        &engine,
        "assert(math.abs(p.Position.Y - 75.5) < 1, p.Position.Y)",
    );
    run(
        &engine,
        "assert(math.abs(p.Velocity.Y + 98.1) < 1, p.Velocity.Y)",
    );
}

#[test]
fn lands_and_comes_to_rest() {
    let engine = world("p = block(20)");
    settle(&engine);
    run(
        &engine,
        "assert(math.abs(p.Position.Y - 1) < 0.05, p.Position.Y)",
    );
    run(&engine, "assert(floor.Position == Vector3.new(0, -0.5, 0))");
}

#[test]
fn stacks_stay_up() {
    let engine = world("s = {} for i = 1, 25 do s[i] = block(i * 2 - 1) end");
    settle(&engine);
    run(
        &engine,
        "for i, p in ipairs(s) do
            assert(math.abs(p.Position.Y - (i * 2 - 1)) < 0.25, i .. ': ' .. tostring(p.Position))
            assert(math.abs(p.Position.X) < 0.3)
        end",
    );
}

#[test]
fn fast_parts_do_not_pass_through_the_floor() {
    let engine = world("p = block(200) p.Velocity = Vector3.new(0, -2000, 0)");
    engine.step(1.0);
    run(&engine, "assert(p.Position.Y > 0, p.Position.Y)");
}

#[test]
fn sleeping_parts_wake_when_support_changes() {
    for change in [
        "floor:Destroy()",
        "floor.Position = Vector3.new(500, 0, 0)",
        "floor.CanCollide = false",
        "floor.Size = Vector3.new(1, 0.1, 1) floor.Position = Vector3.new(20, 0, 0)",
        "floor.Parent = nil",
    ] {
        let engine = world("p = block(1)");
        settle(&engine);
        run(&engine, change);
        engine.step(0.5);
        run(&engine, &format!("assert(p.Position.Y < -5, [[{change}]])"));
    }
}

#[test]
fn anchoring_can_change_live() {
    let engine = world("p = block(50) p.Anchored = true");
    engine.step(0.5);
    run(&engine, "assert(p.Position.Y == 50) p.Anchored = false");
    engine.step(0.5);
    run(&engine, "y = p.Position.Y assert(y < 30) p.Anchored = true");
    engine.step(0.5);
    run(&engine, "assert(p.Position.Y == y)");
}

#[test]
fn moving_a_resting_part_makes_it_fall_again() {
    let engine = world("p = block(1)");
    settle(&engine);
    run(&engine, "p.Position = Vector3.new(0, 30, 0)");
    engine.step(0.2);
    run(
        &engine,
        "assert(p.Position.Y < 29 and p.Position.Y > 10, p.Position.Y)",
    );
}

#[test]
fn repainting_does_not_wake_anything() {
    let engine = world("p = block(1)");
    settle(&engine);
    run(&engine, "p.Color = Color3.new(1, 0, 0)");
    engine.step(1.0 / 60.0);
    assert!(!engine.is_busy());
}

#[test]
fn touch_events_reach_both_parts() {
    let engine = world(
        "p = block(10)
        p.Touched:connect(function(o) if o == floor then a = true end end)
        floor.Touched:connect(function(o) if o == p then b = true end end)
        floor.TouchEnded:connect(function(o) if o == p then ended = true end end)",
    );
    run(&engine, "assert(not a and not b)");
    engine.step(1.0);
    run(
        &engine,
        "assert(a and b and not ended) p.Position = Vector3.new(0, 90, 0)",
    );
    engine.step(0.1);
    run(&engine, "assert(ended)");
}

#[test]
fn ghost_parts_touch_without_blocking() {
    let engine = world(
        "local ghost = block(10)
        ghost.Anchored = true
        ghost.CanCollide = false
        ghost.Touched:connect(function() touched = true end)
        p = block(20)",
    );
    engine.step(2.0);
    run(&engine, "assert(touched and p.Position.Y < 2)");
}

#[test]
fn touch_handlers_can_destroy_parts() {
    let engine = world(
        "p = block(10)
        floor.Touched:connect(function(o) o:Destroy() count = (count or 0) + 1 end)",
    );
    engine.step(1.0);
    run(&engine, "assert(p.Parent == nil and count == 1)");
}

#[test]
fn parts_that_fall_forever_are_destroyed() {
    let engine = world("p = block(10) p.Position = Vector3.new(200, 0, 0)");
    settle(&engine);
    run(&engine, "assert(p.Parent == nil)");
}

#[test]
fn property_types_are_checked() {
    let engine = world("p = block(1)");
    run(
        &engine,
        "assert(not pcall(function() p.Anchored = 1 end))
        assert(not pcall(function() p.Velocity = 1 end))
        assert(not pcall(function() p.Touched = 1 end))
        assert(not pcall(function() return workspace.Touched end))
        assert(p.CanCollide == true and p.Anchored == false)",
    );
}

#[test]
fn fast_parts_touch_what_they_pass_through() {
    let engine = Engine::new().unwrap();
    engine
        .run(
            "test",
            "hits, ended = {}, 0
            local function block(name, x, solid)
                local p = Instance.new('Part', workspace) p.Name = name p.Anchored = true p.CanCollide = solid
                p.Size = Vector3.new(1, 4, 4) p.Position = Vector3.new(x, 50, 0)
            end
            block('leg', 13, false) block('arm', 16, false) block('wall', 40, true) block('behind', 43, false)
            local ball = Instance.new('Part') ball.Shape = 'Ball' ball.Size = Vector3.new(1, 1, 1)
            ball.Position = Vector3.new(0, 50, 0) ball.Velocity = Vector3.new(595, 0, 0)
            ball.Touched:connect(function(h) table.insert(hits, h.Name) end)
            ball.TouchEnded:connect(function(h) if h.Name ~= 'wall' then ended = ended + 1 end end)
            ball.Parent = workspace",
        )
        .unwrap();
    for _ in 0..8 {
        engine.step(1.0 / 60.0);
    }
    engine
        .run(
            "test",
            "local all = table.concat(hits, ' ') assert(all == 'leg arm wall' and ended == 2, all .. ended)",
        )
        .unwrap();
}

#[test]
fn fast_parts_hit_things_that_move() {
    let engine = Engine::new().unwrap();
    engine
        .run(
            "test",
            "hit = {}
            local ground = Instance.new('Part', workspace) ground.Anchored = true
            ground.Size = Vector3.new(400, 2, 400) ground.Position = Vector3.new(0, -1, 0)
            for i = 1, 20 do
                local target = Instance.new('Part', workspace) target.Size = Vector3.new(1, 4, 2)
                target.Position = Vector3.new(15 + i * 0.5, 2, i * 6 - 60)
                local ball = Instance.new('Part') ball.Shape = 'Ball' ball.Size = Vector3.new(1, 1, 1)
                ball.Position = Vector3.new(0, 2, i * 6 - 60) ball.Velocity = Vector3.new(595, 0, 0)
                ball.Touched:connect(function(h) if h == target then hit[i] = true end end)
                ball.Parent = workspace
            end",
        )
        .unwrap();
    for _ in 0..8 {
        engine.step(1.0 / 60.0);
    }
    engine
        .run(
            "test",
            "local n = 0 for i = 1, 20 do if hit[i] then n = n + 1 end end assert(n == 20, n)",
        )
        .unwrap();
}

#[test]
fn mass_is_volume() {
    let engine = Engine::new().unwrap();
    let source =
        "local p = Instance.new('Part') p.Size = Vector3.new(2, 3, 4) assert(p:GetMass() == 24)";
    engine.run("test", source).unwrap();
}

#[test]
fn belts_carry_things() {
    let engine = Engine::new().unwrap();
    let source = "belts, boxes = {}, {}
        for i, way in ipairs({Vector3.new(10, 0, 0), Vector3.new(0, 0, -10)}) do
            local belt = Instance.new('Part', workspace) belt.Anchored = true
            belt.Size = Vector3.new(60, 1, 60) belt.Position = Vector3.new(0, i * 50, 0)
            local box = Instance.new('Part', workspace) box.Size = Vector3.new(3, 3, 3)
            box.Position = Vector3.new(0, i * 50 + 2.1, 0) belts[i], boxes[i] = belt, box
            belt.Name = 'Belt'
        end";
    engine.run("test", source).unwrap();
    // Long enough to fall asleep first.
    for _ in 0..240 {
        engine.step(1.0 / 60.0);
    }
    let start =
        "belts[1].Velocity = Vector3.new(10, 0, 0) belts[2].Velocity = Vector3.new(0, 0, -10)";
    engine.run("test", start).unwrap();
    for _ in 0..90 {
        engine.step(1.0 / 60.0);
    }
    let check = "local a, b = boxes[1].Position, boxes[2].Position
        assert(a.x > 10 and a.x < 16 and math.abs(a.z) < 1, tostring(a))
        assert(b.z < -10 and b.z > -16 and math.abs(b.x) < 1, tostring(b))
        assert(belts[1].Position == Vector3.new(0, 50, 0))";
    engine.run("test", check).unwrap();
}

#[test]
fn sliding_over_seams() {
    let engine = world(
        "function belt(x, z, vx, vz) local b = block(0) b.Size = Vector3.new(10, 1, 10) b.CFrame = CFrame.new(x, 20, z) b.Anchored = true b.Velocity = Vector3.new(vx, 0, vz) return b end
        belt(0, 0, 10, 0) belt(10, 0, 0, 10) belt(10, 10, 0, 10) belt(10, 20, 0, 0)
        d = block(0) d.Size = Vector3.new(5, 0.4, 5) d.CFrame = CFrame.new(-2, 20.7, 0)",
    );
    for _ in 0..360 {
        engine.step(1.0 / 60.0);
    }
    run(
        &engine,
        "assert(d.Position.Z > 14 and d.Position.Y > 20.6, tostring(d.Position))",
    );
}
