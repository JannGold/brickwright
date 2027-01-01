use brickwright::Engine;

const HELPERS: &str = r#"
    function near(a, b, slack)
        local d = (a - b).magnitude
        assert(d < (slack or 0.05), tostring(a) .. " is not " .. tostring(b))
    end
    function brick(x, y, z, anchored)
        local p = Instance.new("Part", workspace)
        p.Size = Vector3.new(2, 2, 2)
        p.CFrame = CFrame.new(x, y, z)
        p.Anchored = anchored or false
        return p
    end
    function join(class, a, b, c0, c1)
        local w = Instance.new(class, a)
        w.C0 = c0 or CFrame.new() w.C1 = c1 or CFrame.new()
        w.Part0 = a w.Part1 = b
        return w
    end
    function character(x)
        local m = Instance.new("Model", workspace)
        local function limb(name, size, dx, y)
            local p = Instance.new("Part", m)
            p.Name = name p.Size = size p.Position = Vector3.new(x + dx, y, 0)
            return p
        end
        local torso = limb("Torso", Vector3.new(2, 2, 1), 0, 3)
        limb("Head", Vector3.new(2, 1, 1), 0, 4.5)
        limb("Left Leg", Vector3.new(1, 2, 1), -0.5, 1)
        limb("Right Leg", Vector3.new(1, 2, 1), 0.5, 1)
        for name, c0 in pairs { Neck = CFrame.new(0, 1.5, 0), ["Left Hip"] = CFrame.new(-0.5, -2, 0),
                                ["Right Hip"] = CFrame.new(0.5, -2, 0) } do
            local j = Instance.new("Motor", torso)
            j.Name = name j.C0 = c0
        end
        Instance.new("Humanoid", m)
        m:MakeJoints()
        return m
    end
    floor = brick(0, -1, 0, true)
    floor.Size = Vector3.new(200, 2, 200)
    floor.TopSurface = "Smooth"
"#;

fn world(source: &str) -> Engine {
    let engine = Engine::new().unwrap();
    run(&engine, HELPERS);
    run(&engine, source);
    engine
}

fn run(engine: &Engine, source: &str) {
    if let Err(e) = engine.run("test", source) {
        panic!("{e}");
    }
}

fn wait(engine: &Engine, seconds: f64) {
    for _ in 0..(seconds * 60.0) as u32 {
        engine.step(1.0 / 60.0);
    }
}

#[test]
fn welded_parts_move_as_one() {
    let engine =
        world("a = brick(0, 20, 0) b = brick(50, 50, 50) join('Weld', a, b, CFrame.new(3, 0, 0))");
    engine.step(1.0 / 60.0);
    run(
        &engine,
        "near(b.Position, a.Position + Vector3.new(3, 0, 0))",
    );
    wait(&engine, 2.0);
    run(
        &engine,
        "near(a.Position, Vector3.new(0, 1, 0)) near(b.Position, Vector3.new(3, 1, 0))",
    );
    run(
        &engine,
        "a.CFrame = CFrame.new(0, 30, 0) * CFrame.Angles(0, math.pi / 2, 0)",
    );
    engine.step(1.0 / 60.0);
    run(
        &engine,
        "near(b.Position, a.Position + Vector3.new(0, 0, -3))",
    );
}

#[test]
fn an_anchored_part_holds_up_what_is_joined_to_it() {
    let engine = world(
        "a = brick(0, 20, 0, true) b = brick(3, 20, 0) w = join('Weld', a, b, CFrame.new(3, 0, 0))",
    );
    wait(&engine, 1.0);
    run(
        &engine,
        "near(b.Position, Vector3.new(3, 20, 0)) w:remove()",
    );
    wait(&engine, 1.0);
    run(&engine, "assert(b.Position.Y < 2 and a.Position.Y == 20)");
}

#[test]
fn anchoring_one_part_later_stops_them_all() {
    let engine = world(
        "a = brick(0, 50, 0) b = brick(3, 50, 0) join('Weld', a, b, CFrame.new(3, 0, 0)) b.Anchored = true",
    );
    wait(&engine, 0.5);
    run(
        &engine,
        "near(a.Position, Vector3.new(0, 50, 0)) b.Anchored = false",
    );
    wait(&engine, 0.5);
    run(
        &engine,
        "assert(a.Position.Y < 30) a.Anchored = true y = a.Position.Y",
    );
    wait(&engine, 0.5);
    run(
        &engine,
        "near(a.Position, Vector3.new(0, y, 0)) near(b.Position, Vector3.new(3, y, 0))",
    );
}

#[test]
fn joints_wrongly_linking_anchored_parts_are_harmless() {
    let engine = world(
        "a = brick(0, 20, 0, true) b = brick(9, 20, 0, true) join('Weld', a, b) c = brick(5, 20, 0) join('Weld', a, c, CFrame.new(5, 0, 0)) join('Weld', c, b)",
    );
    wait(&engine, 0.5);
    run(
        &engine,
        "near(a.Position, Vector3.new(0, 20, 0)) near(b.Position, Vector3.new(9, 20, 0)) near(c.Position, Vector3.new(5, 20, 0))",
    );
}

#[test]
fn studs_hold_bricks_together() {
    // An overhang that only stays up if studs grip.
    let build = "base = brick(0, 20, 0, true) top = brick(1.5, 22, 0)";
    let engine = world(&format!("{build} workspace:MakeJoints()"));
    wait(&engine, 1.0);
    run(
        &engine,
        "near(top.Position, Vector3.new(1.5, 22, 0)) top:BreakJoints()",
    );
    wait(&engine, 1.5);
    run(&engine, "assert(top.Position.Y < 5, top.Position.Y)");

    for smooth in [
        "base.TopSurface = 'Smooth'",
        "base.TopSurface = 'Inlet'",
        "top.Position = Vector3.new(1.5, 22.3, 0)",
    ] {
        let engine = world(&format!("{build} {smooth} workspace:MakeJoints()"));
        wait(&engine, 1.5);
        run(
            &engine,
            &format!("assert(top.Position.Y < 5, [[{smooth}]])"),
        );
    }
}

#[test]
fn sideways_and_turned_surfaces_are_told_apart() {
    let engine = world(
        "a = brick(0, 20, 0, true) a.RightSurface = 'Weld' right = brick(2, 20, 0) left = brick(-2, 20, 0)
        -- Turned over, so its bottom inlets face up.
        c = brick(20, 20, 0, true) c.CFrame = CFrame.new(20, 20, 0) * CFrame.Angles(math.pi, 0, 0)
        over = brick(20.5, 22, 0)
        workspace:MakeJoints()",
    );
    wait(&engine, 1.5);
    run(
        &engine,
        "near(right.Position, Vector3.new(2, 20, 0)) assert(left.Position.Y < 5)",
    );
    run(&engine, "assert(#game.JointsService:children() == 1)");
}

#[test]
fn motors_turn_towards_their_angle() {
    let engine = world(
        "a = brick(0, 20, 0, true) b = brick(0, 0, 0)
        m = join('Motor', a, b, CFrame.new(0, 0, 0), CFrame.new(-3, 0, 0))
        m.MaxVelocity = 0.1",
    );
    engine.step(1.0 / 60.0);
    run(
        &engine,
        "near(b.Position, Vector3.new(3, 20, 0)) m.DesiredAngle = math.pi / 2",
    );
    engine.step(1.0 / 60.0);
    run(
        &engine,
        "assert(b.Position.Y > 20.1 and b.Position.Y < 20.5)",
    );
    wait(&engine, 1.0);
    run(&engine, "near(b.Position, Vector3.new(0, 23, 0))");
}

#[test]
fn copies_are_joined_to_each_other() {
    let engine = world(
        "m = Instance.new('Model', workspace)
        a = brick(0, 1, 0) b = brick(3, 1, 0) a.Parent = m b.Parent = m a.Name = 'A' b.Name = 'B'
        join('Weld', a, b, CFrame.new(3, 0, 0))
        c = m:clone() c.Parent = workspace c:MoveTo(Vector3.new(30, 1, 0))",
    );
    wait(&engine, 0.5);
    run(
        &engine,
        "near(a.Position, Vector3.new(0, 1, 0)) near(c.A.Position, Vector3.new(28.5, 1, 0)) near(c.B.Position, Vector3.new(31.5, 1, 0))",
    );
}

#[test]
fn characters_stand_and_walk() {
    let engine = world(
        "c = character(0) speeds = {}
        c.Humanoid.Running:connect(function(s) speeds[#speeds + 1] = s end)",
    );
    wait(&engine, 1.0);
    run(
        &engine,
        "near(c.Torso.Position, Vector3.new(0, 3, 0), 0.1) c.Humanoid:MoveTo(Vector3.new(0, 0, 32))",
    );
    wait(&engine, 1.0);
    run(&engine, "assert(math.abs(c.Torso.Position.Z - 16) < 1, c.Torso.Position.Z)
        near(c.Torso.CFrame.lookVector, Vector3.new(0, 0, 1)) near(c.Head.Position - c.Torso.Position, Vector3.new(0, 1.5, 0))");
    wait(&engine, 3.0);
    run(
        &engine,
        "near(c.Torso.Position, Vector3.new(0, 3, 32), 1.2) assert(speeds[1] == 16 and speeds[2] == 0 and #speeds == 2)",
    );
    run(&engine, "c.Humanoid.Jump = true");
    wait(&engine, 0.2);
    run(
        &engine,
        "assert(c.Torso.Position.Y > 6) assert(not c.Humanoid.Jump)",
    );
}

#[test]
fn only_living_characters_are_always_solid() {
    let engine = world(
        "c = character(0)
        for _, p in pairs(c:children()) do if p:IsA('BasePart') then p.CanCollide = false end end
        assert(not c.Torso.CanCollide)",
    );
    wait(&engine, 1.0);
    run(
        &engine,
        "near(c.Torso.Position, Vector3.new(0, 3, 0), 0.1) c.Humanoid.Health = 0",
    );
    wait(&engine, 1.0);
    run(&engine, "assert(c.Torso.Position.Y < -5)");
}

#[test]
fn dying() {
    let engine = world(
        "c = character(0) h = c.Humanoid deaths = 0
        h.Died:connect(function() deaths = deaths + 1 end)
        assert(h.Health == 100) h.Health = 500 assert(h.Health == 100)
        h:TakeDamage(30) assert(h.Health == 70 and deaths == 0)
        h.Health = -5 h.Health = 50 assert(h.Health == 0 and deaths == 1)
        other = character(20) other:BreakJoints() assert(other.Humanoid.Health == 0)",
    );
    // The pieces are still stacked up, but nothing holds them together.
    run(&engine, "c.Head.Velocity = Vector3.new(30, 0, 0)");
    wait(&engine, 2.0);
    run(
        &engine,
        "assert(c.Head.Position.Y < 2.5, c.Head.Position.Y) assert((c.Head.Position - c.Torso.Position).magnitude > 3)",
    );
}

#[test]
fn characters_climb_steps_and_fall_off_edges() {
    let engine = world(
        "step = brick(0, 0.5, 10, true) step.Size = Vector3.new(10, 1, 8)
        wall = brick(20, 5, 10, true) wall.Size = Vector3.new(10, 10, 2)
        c = character(0) blocked = character(20)
        c.Humanoid:MoveTo(Vector3.new(0, 0, 10)) blocked.Humanoid:MoveTo(Vector3.new(20, 0, 30))",
    );
    wait(&engine, 2.0);
    run(
        &engine,
        "near(c.Torso.Position, Vector3.new(0, 4, 9), 0.3) assert(blocked.Torso.Position.Z < 9) c.Humanoid:MoveTo(Vector3.new(0, 0, 30))",
    );
    wait(&engine, 2.0);
    run(
        &engine,
        "near(c.Torso.Position, Vector3.new(0, 3, 29), 0.3) floor:remove()",
    );
    wait(&engine, 0.5);
    run(&engine, "assert(c.Torso.Position.Y < -5)");
}

#[test]
fn crowds_do_not_climb_each_other() {
    let engine = world(
        "crowd = {}
        for i = 0, 5 do crowd[i] = character(i * 5 - 12) crowd[i].Humanoid:MoveTo(Vector3.new(0, 0, 0)) end",
    );
    wait(&engine, 4.0);
    run(
        &engine,
        "for i = 0, 5 do local y = crowd[i].Torso.Position.Y assert(math.abs(y - 3) < 0.2, y) end",
    );
}

#[test]
fn swinging_legs_do_not_push_the_character() {
    let engine = world(
        "c = character(0) for _, n in pairs { 'Left Hip', 'Right Hip' } do c.Torso[n].DesiredAngle = 1.5 c.Torso[n].MaxVelocity = 1 end",
    );
    wait(&engine, 1.0);
    run(
        &engine,
        "near(c.Torso.Position, Vector3.new(0, 3, 0), 0.05)",
    );
}

#[test]
fn connecting_nothing_is_not_fatal() {
    let engine = world(
        "workspace.ChildAdded:connect(nil) after = true RunService = game:GetService('RunService') RunService.Stepped:connect(function(t, dt) now, step = t, dt end)",
    );
    engine.step(0.25);
    engine.step(0.25);
    run(
        &engine,
        "assert(after and now == time() and now == 0.5 and step == 0.25)",
    );
}

#[test]
fn copied_scripts_run_once() {
    let bytes = br#"<roblox version="4"><Item class="Workspace" referent="A"><Properties/>
        <Item class="Model" referent="B"><Properties><string name="Name">M</string></Properties>
        <Item class="Script" referent="C"><Properties><string name="Name">S</string>
        <ProtectedString name="Source">_G.runs = (_G.runs or 0) + 1</ProtectedString></Properties></Item></Item></Item></roblox>"#;
    let engine = Engine::new().unwrap();
    let summary = engine.load_place(bytes).unwrap();
    run(
        &engine,
        "copy = workspace.M:clone() off = workspace.M:clone() off.S.Disabled = true",
    );
    engine.start_scripts(&summary.scripts);
    engine.step(0.1);
    run(
        &engine,
        "assert(_G.runs == 1) copy.Parent = workspace off.Parent = workspace",
    );
    assert!(engine.is_busy());
    engine.step(0.1);
    run(
        &engine,
        "assert(_G.runs == 2) copy.Parent = nil copy.Parent = workspace workspace.M.Parent = copy",
    );
    engine.step(0.1);
    run(&engine, "assert(_G.runs == 2) off.S.Disabled = false");
    engine.step(0.1);
    run(&engine, "assert(_G.runs == 3)");
}

#[test]
fn services() {
    let engine = world(
        "n = 0 game:service('RunService').Stepped:connect(function() n = n + 1 end)
        p = brick(0, 1, 0) game:GetService('Debris'):AddItem(p, 0.5)
        assert(game.Players.NumPlayers == 0 and game.Players:playerFromCharacter(p) == nil and not pcall(function() game:GetService('Nope') end))",
    );
    wait(&engine, 0.25);
    run(&engine, "assert(n == 15 and p.Parent)");
    wait(&engine, 0.5);
    run(&engine, "assert(not p.Parent)");
}

#[test]
fn necks_saved_without_parts_still_hold_the_head() {
    let part = |name: &str, y: f32, extra: &str| {
        format!(
            r#"<Item class="Part"><Properties><string name="Name">{name}</string>
            <CoordinateFrame name="CFrame"><X>0</X><Y>{y}</Y><Z>0</Z><R00>1</R00><R01>0</R01><R02>0</R02>
            <R10>0</R10><R11>1</R11><R12>0</R12><R20>0</R20><R21>0</R21><R22>1</R22></CoordinateFrame>
            <Vector3 name="size"><X>2</X><Y>1</Y><Z>1</Z></Vector3></Properties>{extra}</Item>"#
        )
    };
    let neck = r#"<Item class="Snap"><Properties><string name="Name">Neck</string>
        <CoordinateFrame name="C0"><X>0</X><Y>1</Y><Z>0</Z><R00>1</R00><R01>0</R01><R02>0</R02>
        <R10>0</R10><R11>1</R11><R12>0</R12><R20>0</R20><R21>0</R21><R22>1</R22></CoordinateFrame>
        <Ref name="Part0">null</Ref><Ref name="Part1">null</Ref></Properties></Item>"#;
    let file = format!(
        r#"<roblox version="4"><Item class="Workspace"><Properties/><Item class="Model"><Properties>
        <string name="Name">M</string></Properties>{}{}<Item class="Humanoid"><Properties/></Item></Item></Item></roblox>"#,
        part("Torso", 50.0, neck),
        part("Head", 51.0, ""),
    );
    let engine = Engine::new().unwrap();
    engine.load_place(file.as_bytes()).unwrap();
    run(&engine, HELPERS);
    run(
        &engine,
        "h, t = workspace.M.Head, workspace.M.Torso assert(t.Neck.Part1 == h) t.Velocity = Vector3.new(0, 0, 40)",
    );
    wait(&engine, 3.0);
    run(
        &engine,
        "near(h.Position, t.Position + Vector3.new(0, 1, 0))",
    );
}
