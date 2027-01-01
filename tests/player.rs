use brickwright::Engine;
use glam::{Vec2, Vec3};

const FLOOR: &str = "
    function block(class, x, y, z, sx, sy, sz)
        local p = Instance.new(class, workspace)
        p.Size = Vector3.new(sx, sy, sz) p.Position = Vector3.new(x, y, z) p.Anchored = true
        return p
    end
    function near(a, b, slack)
        assert((a - b).magnitude < (slack or 0.1), tostring(a) .. ' is not ' .. tostring(b))
    end
    function me() return game.Players.LocalPlayer.Character end
    floor = block('Part', 0, -1, 0, 200, 2, 200)";

fn world(source: &str) -> Engine {
    let engine = Engine::new().unwrap();
    run(&engine, FLOOR);
    run(&engine, source);
    engine.join();
    engine
}

fn run(engine: &Engine, source: &str) {
    if let Err(e) = engine.run("test", source) {
        panic!("{e}");
    }
}

fn wait(engine: &Engine, seconds: f64) {
    for _ in 0..(seconds * 60.0).round() as u32 {
        engine.step(1.0 / 60.0);
    }
}

#[test]
fn joining() {
    let engine = world(
        "heard = {}
        game.Players.PlayerAdded:connect(function(p)
            heard[#heard + 1] = p.Name
            p.CharacterAdded:connect(function(c) heard[#heard + 1] = c end)
        end)",
    );
    run(
        &engine,
        "p = game.Players.LocalPlayer
        assert(heard[1] == p.Name and heard[2] == p.Character and #heard == 2)
        assert(game.Players.NumPlayers == 1 and #game.Players:GetPlayers() == 1)
        assert(game.Players:playerFromCharacter(p.Character) == p)
        assert(game.Players:GetPlayerFromCharacter(floor) == nil)
        assert(p.Character.Parent == workspace and p.Character.Humanoid.Health == 100)
        assert(p.Backpack and p.PlayerGui)",
    );
    engine.join();
    run(&engine, "assert(#game.Players:GetPlayers() == 1)");
    assert!(engine.is_busy());
}

#[test]
fn nobody_plays_until_asked() {
    let engine = Engine::new().unwrap();
    run(&engine, "assert(game.Players.LocalPlayer == nil)");
    engine.control(Vec3::X, true);
    engine.step(0.1);
    assert!(
        engine.player_head().is_none() && engine.player_health().is_none() && !engine.is_busy()
    );
}

#[test]
fn walking_and_jumping() {
    let engine = world("");
    wait(&engine, 0.5);
    run(&engine, "near(me().Torso.Position, Vector3.new(0, 3, 0))");
    engine.control(Vec3::new(5.0, 9.0, 0.0), false);
    wait(&engine, 1.0);
    run(&engine, "near(me().Torso.Position, Vector3.new(16, 3, 0), 0.5) near(me().Torso.CFrame.lookVector, Vector3.new(1, 0, 0))
        assert(me().Torso['Left Hip'].DesiredAngle ~= 0)");
    engine.control(Vec3::ZERO, true);
    let mut highest = 0.0_f32;
    for _ in 0..30 {
        engine.step(1.0 / 60.0);
        highest = highest.max(engine.player_head().unwrap().0.y - 4.5);
    }
    assert!((5.0..8.0).contains(&highest), "jumped {highest}");
    engine.control(Vec3::ZERO, false);
    wait(&engine, 1.0);
    run(
        &engine,
        "near(me().Torso.Position, Vector3.new(16, 3, 0), 0.5) assert(me().Torso['Left Hip'].DesiredAngle == 0)",
    );
}

#[test]
fn limbs_swing_the_right_way() {
    let engine = world("");
    // Arms go up in the air, and stay beside the head.
    engine.control(Vec3::ZERO, true);
    wait(&engine, 0.25);
    run(&engine, "for _, n in pairs { 'Left Arm', 'Right Arm' } do
        local gap = me()[n].Position - me().Torso.Position assert(gap.y > 0.7, n .. tostring(gap)) end");
    engine.control(-Vec3::Z, false);
    wait(&engine, 1.0);
    // Opposite arm and leg go forward together, and nothing drifts sideways.
    let mut widest = 0.0_f32;
    for _ in 0..60 {
        engine.step(1.0 / 60.0);
        run(&engine, "t = me().Torso.Position
            l, r = me()['Left Leg'].Position - t, me()['Right Leg'].Position - t
            a, b = me()['Left Arm'].Position - t, me()['Right Arm'].Position - t
            near(Vector3.new(l.x, 0, 0), Vector3.new(-0.5, 0, 0)) near(Vector3.new(b.x, 0, 0), Vector3.new(1.5, 0, 0))
            assert(l.z * r.z <= 0.001 and a.z * b.z <= 0.001 and l.z * a.z <= 0.001)
            _G.widest = math.max(_G.widest or 0, math.abs(l.z))");
        widest += 1.0;
    }
    assert_eq!(widest, 60.0);
    run(&engine, "assert(_G.widest > 0.4, _G.widest)");
}

#[test]
fn dying_and_coming_back() {
    let engine = world(
        "Instance.new('Tool', game.StarterPack).Name = 'Sword'
        came = 0 died = 0
        game.Players.PlayerAdded:connect(function(p) p.CharacterAdded:connect(function(c)
            came = came + 1 c.Humanoid.Died:connect(function() died = died + 1 end) end) end)",
    );
    wait(&engine, 0.2);
    run(&engine, "bag = game.Players.LocalPlayer.Backpack old = me() assert(#bag:children() == 1 and bag.Sword)
        Instance.new('Tool', bag).Name = 'Extra' me().Humanoid.Health = 0");
    wait(&engine, 4.5);
    run(&engine, "assert(me() == old and came == 1 and died == 1)");
    wait(&engine, 1.0);
    run(&engine, "assert(me() ~= old and not old.Parent and came == 2) near(me().Torso.Position, Vector3.new(0, 3, 0))
        assert(me().Humanoid.Health == 100 and #bag:children() == 1 and bag.Sword)");
    // Losing your head, or falling out of the world.
    run(&engine, "me().Head:remove()");
    wait(&engine, 0.1);
    run(&engine, "assert(me().Humanoid.Health == 0 and died == 2)");
    wait(&engine, 5.5);
    run(
        &engine,
        "assert(came == 3) floor.Position = Vector3.new(0, -1000, 0) me().Torso.CFrame = CFrame.new(0, -480, 0)",
    );
    wait(&engine, 1.0);
    run(
        &engine,
        "assert(me().Humanoid.Health == 0 and died == 3) floor.Position = Vector3.new(0, -1, 0)",
    );
    wait(&engine, 5.5);
    run(&engine, "assert(came == 4 and me().Humanoid.Health == 100)");
}

#[test]
fn healing_and_protection() {
    let engine = world("pad = block('SpawnLocation', 0, 0.5, 20, 6, 1, 6) pad.Duration = 1");
    wait(&engine, 0.2);
    run(&engine, "near(me().Torso.Position, Vector3.new(0, 4, 20), 0.2) assert(me():findFirstChild('ForceField'))
        me().Humanoid:TakeDamage(50) assert(me().Humanoid.Health == 100)");
    wait(&engine, 1.0);
    run(
        &engine,
        "assert(not me():findFirstChild('ForceField')) me().Humanoid:TakeDamage(50) assert(me().Humanoid.Health == 50)",
    );
    wait(&engine, 2.0);
    let (now, most) = engine.player_health().unwrap();
    assert!((now - 52.0).abs() < 0.1 && most == 100.0, "{now}");
}

#[test]
fn teams_choose_where_you_spawn() {
    let engine = world(
        "local teams = game:GetService('Teams')
        for i, c in ipairs { 'Bright red', 'Bright blue' } do
            local t = Instance.new('Team', teams) t.TeamColor = BrickColor.new(c) t.AutoAssignable = i == 2
            local pad = block('SpawnLocation', i * 20, 0.5, 0, 6, 1, 6)
            pad.Neutral = false pad.TeamColor = BrickColor.new(c) pad.AllowTeamChangeOnTouch = i == 1
        end",
    );
    wait(&engine, 0.2);
    run(
        &engine,
        "p = game.Players.LocalPlayer near(me().Torso.Position, Vector3.new(40, 4, 0), 0.2)
        assert(p.TeamColor == BrickColor.new('Bright blue') and not p.Neutral)",
    );
    engine.control(-Vec3::X, false);
    wait(&engine, 1.2);
    engine.control(Vec3::ZERO, false);
    run(
        &engine,
        "assert(p.TeamColor == BrickColor.new('Bright red')) p:LoadCharacter() near(me().Torso.Position, Vector3.new(20, 4, 0), 0.2)",
    );
}

#[test]
fn spawning_on_top_of_things() {
    let engine = world("block('Part', 0, 10, 0, 8, 20, 8)");
    wait(&engine, 0.2);
    run(
        &engine,
        "near(me().Torso.Position, Vector3.new(0, 23, 0), 0.2)",
    );
}

#[test]
fn local_scripts_run_for_the_player_only() {
    let script = |name: &str| {
        format!(
            r#"<Item class="LocalScript"><Properties><string name="Name">{name}</string><ProtectedString name="Source">
        local p = game.Players.LocalPlayer
        _G.log = (_G.log or "") .. script.Name .. tostring(script:IsDescendantOf(p)) .. p.Character.Name .. " "</ProtectedString></Properties></Item>"#
        )
    };
    let file = format!(
        r#"<roblox version="4"><Item class="Workspace"><Properties/>{}</Item><Item class="StarterPack"><Properties/>{}</Item>
        <Item class="StarterGui"><Properties/>{}</Item></roblox>"#,
        script("World"),
        script("Pack"),
        script("Gui"),
    );
    let engine = Engine::new().unwrap();
    let summary = engine.load_place(file.as_bytes()).unwrap();
    assert_eq!((summary.scripts.len(), summary.local_scripts), (0, 3));
    engine.start_scripts(&summary.scripts);
    engine.step(0.1);
    run(&engine, "assert(_G.log == nil)");
    engine.join();
    engine.step(0.1);
    run(
        &engine,
        "assert(_G.log == 'PacktruePlayer GuitruePlayer ', _G.log)
        workspace.World.Parent = game.Players.LocalPlayer.Character",
    );
    engine.step(0.1);
    run(&engine, "assert(_G.log:find('WorldfalsePlayer'))");
}

#[test]
fn camera_room() {
    let engine = world("wall = block('Part', 0, 10, 8, 20, 20, 2)");
    wait(&engine, 0.2);
    let (head, yaw) = engine.player_head().unwrap();
    assert!(yaw.abs() < 0.01, "{yaw}");
    let room = engine.room_behind(head, Vec3::Z, 20.0);
    assert!((room - 7.0).abs() < 0.1, "{room}");
    assert_eq!(engine.room_behind(head, Vec3::X, 20.0), 20.0);
    run(&engine, "wall.Transparency = 0.9");
    engine.step(0.1);
    assert_eq!(engine.room_behind(head, Vec3::Z, 20.0), 20.0);
    assert_eq!(engine.looks(false).len(), engine.looks(true).len() + 6);
}

#[test]
fn sitting_and_driving() {
    let engine = world(
        "floor.Size = Vector3.new(400, 2, 400)
        car = Instance.new('Model', workspace)
        function bit(class, x, y, z, sx, sy, sz) local b = Instance.new(class, car) b.Size = Vector3.new(sx, sy, sz) b.CFrame = CFrame.new(x, y, z) b.BottomSurface = 'Weld' return b end
        body = bit('Part', 20, 2.2, 0, 4, 1, 10) body.BottomSurface = 'Smooth'
        seat = bit('VehicleSeat', 20, 3.2, 0, 2, 1, 2)
        for i, at in ipairs({ {-3, 3.5}, {3, 3.5}, {-3, -3.5}, {3, -3.5} }) do
            -- Saved part-way through a turn, as real wheels are.
            local w = bit('Part', 20 + at[1], 1.7, at[2], 2, 3, 3) w.Shape = 'Cylinder' w.BottomSurface = 'Smooth'
            if at[1] < 0 then w.RightSurface = 'Hinge' else w.LeftSurface = 'Hinge' end
            w.CFrame = w.CFrame * CFrame.Angles(0.4, 0, 0) wheel = w
            if at[2] < 0 then
                -- Older cars have balls, held on by their top side.
                w.Shape = 'Ball' w.RightSurface = 'Smooth' w.LeftSurface = 'Smooth' w.Size = Vector3.new(3, 2, 3)
                w.CFrame = CFrame.new(20 + at[1], 1.7, at[2]) * CFrame.Angles(0, 0, at[1] < 0 and -math.pi / 2 or math.pi / 2) * CFrame.Angles(0, 0.7, 0)
                w.TopSurface = 'Hinge'
            end
        end
        car:MakeJoints()",
    );
    engine.join();
    wait(&engine, 0.5);
    run(
        &engine,
        "p = game.Players.LocalPlayer gap = (wheel.Position - seat.Position).magnitude p.Character:MoveTo(seat.Position)",
    );
    wait(&engine, 1.0);
    assert!(engine.is_driving());
    run(
        &engine,
        "assert(p.Character.Humanoid.Sit) from = seat.Position",
    );
    engine.drive(Vec2::Y);
    wait(&engine, 2.0);
    run(
        &engine,
        "assert(seat.Position.Z < from.Z - 30 and seat.Position.Y > 2, tostring(seat.Position))
        assert(math.abs((wheel.Position - seat.Position).magnitude - gap) < 0.05)
        assert((p.Character.Torso.Position - seat.Position).magnitude < 2.1)",
    );
    engine.drive(Vec2::X);
    wait(&engine, 0.5);
    run(
        &engine,
        "assert(seat.CFrame.lookVector.X > 0.2, 'turned right')",
    );
    engine.drive(Vec2::ZERO);
    engine.control(Vec3::ZERO, true);
    wait(&engine, 0.1);
    engine.control(Vec3::ZERO, false);
    wait(&engine, 0.5);
    assert!(!engine.is_driving());
    run(&engine, "assert(not p.Character.Humanoid.Sit)");
}

#[test]
fn scripts_can_sit_the_player_down_and_hear_about_teams() {
    let engine = Engine::new().unwrap();
    let run = |source: &str| engine.run("test", source).unwrap();
    run(
        "floor = Instance.new('Part', workspace) floor.Anchored = true floor.Size = Vector3.new(200, 2, 200) floor.Position = Vector3.new(0, -1, 0)",
    );
    engine.join();
    let wait = |seconds: f32| {
        for _ in 0..(seconds * 60.0) as u32 {
            engine.step(1.0 / 60.0);
        }
    };
    wait(0.5);
    run("p = game.Players.LocalPlayer me = p.Character me.Humanoid.Sit = true");
    engine.control(Vec3::X, false);
    wait(1.0);
    run(
        "local at = me.Torso.Position assert(at.y > 1 and at.y < 2, at.y) assert(math.abs(at.x) < 0.5, at.x)",
    );
    engine.control(Vec3::ZERO, true);
    wait(0.1);
    engine.control(Vec3::ZERO, false);
    wait(1.5);
    run(
        "assert(not me.Humanoid.Sit) assert(me.Torso.Position.y > 2.8)
        heard = 0 p.Changed:connect(function(what) if what == 'TeamColor' then heard = heard + 1 end end)
        pad = Instance.new('SpawnLocation', workspace) pad.Anchored = true pad.Neutral = false pad.AllowTeamChangeOnTouch = true
        pad.TeamColor = BrickColor.new('Bright blue') pad.Size = Vector3.new(6, 1, 6) pad.Position = Vector3.new(0, 0, 0)",
    );
    wait(1.0);
    run("assert(p.TeamColor == BrickColor.new('Bright blue')) assert(heard == 1, heard)");
}
