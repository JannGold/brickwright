use brickwright::Engine;
use brickwright::shapes::Shape;
use glam::{Vec2, Vec3};

const SCREEN: Vec2 = Vec2::new(1280.0, 720.0);
const SETUP: &str = "
    function block(x, y, z, sx, sy, sz)
        local p = Instance.new('Part', workspace)
        p.Size = Vector3.new(sx, sy, sz) p.Position = Vector3.new(x, y, z) p.Anchored = true
        return p
    end
    function near(a, b, slack)
        assert((a - b).magnitude < (slack or 0.1), tostring(a) .. ' is not ' .. tostring(b))
    end
    log = {}
    function note(name) return function(x) log[#log + 1] = name end end
    function heard(...) local got = table.concat(log, ' ') local want = table.concat({...}, ' ')
        assert(got == want, got) log = {} end
    pack = game.StarterPack
    floor = block(0, -1, 0, 200, 2, 200) floor.Locked = true";

fn world(source: &str) -> Engine {
    let engine = Engine::new().unwrap();
    run(&engine, SETUP);
    run(&engine, source);
    engine.join();
    run(
        &engine,
        "p = game.Players.LocalPlayer bag = p.Backpack me = p.Character",
    );
    wait(&engine, 0.2);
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

/// Points straight down at a spot on the ground.
fn aim(engine: &Engine, x: f32, z: f32) {
    engine.point(Vec3::new(x, 50.0, z), Vec3::NEG_Y, Vec2::new(640.0, 300.0));
}

fn click(engine: &Engine) {
    engine.click(true, SCREEN);
    engine.click(false, SCREEN);
}

#[test]
fn holding_a_tool() {
    let engine = world(
        "local t = Instance.new('Tool', pack) t.Name = 'Sword' t.Grip = CFrame.new(0, -2, 0)
        local h = Instance.new('Part', t) h.Name = 'Handle' h.Size = Vector3.new(1, 4, 1)",
    );
    run(&engine, "s = bag.Sword for _, e in pairs { 'Equipped', 'Unequipped', 'Activated', 'Deactivated' } do s[e]:connect(note(e)) end
        s.Equipped:connect(function(m) mouse = m m.Button1Down:connect(note('down')) m.KeyDown:connect(function(k) note(k)() end) end)");
    click(&engine);
    run(&engine, "heard()");
    engine.select(0);
    run(
        &engine,
        "heard('Equipped') assert(s.Parent == me and mouse)",
    );
    wait(&engine, 0.5);
    // The arm points ahead, and the handle's grip is in the hand.
    run(&engine, "near(me['Right Arm'].Position, me.Torso.Position + Vector3.new(1.5, 0.5, -0.5))
        near(s.Handle.Position, me.Torso.Position + Vector3.new(1.5, 2.5, -1.5)) near(me.Torso.Position, Vector3.new(0, 3, 0))");
    click(&engine);
    engine.key("q", true);
    run(
        &engine,
        "heard('down', 'Activated', 'Deactivated', 'q') s.Enabled = false",
    );
    click(&engine);
    run(&engine, "heard('down')");
    engine.select(0);
    run(
        &engine,
        "heard('Unequipped') assert(s.Parent == bag and not me['Right Arm']:findFirstChild('RightGrip'))",
    );
    click(&engine);
    engine.select(0);
    click(&engine);
    // Its old mouse is gone, so this is only heard once.
    run(&engine, "heard('Equipped', 'down')");
    engine.select(7);
}

#[test]
fn scripts_can_hand_over_tools() {
    let engine = world("");
    run(&engine, "t = Instance.new('Tool') t.Name = 'Given' t.Equipped:connect(function(m) note('on')() m.Button1Down:connect(note('down')) end)
        t.Unequipped:connect(note('off')) t.Parent = me heard('on')
        t:remove() heard('off')");
    click(&engine);
    run(
        &engine,
        "heard('down') assert(p:GetMouse() == p:GetMouse())",
    );
}

#[test]
fn the_mouse_knows_what_it_points_at() {
    let engine = world(
        "box = block(20, 2, 0, 4, 4, 4) box.CFrame = CFrame.new(20, 2, 0) * CFrame.Angles(0, 0, math.pi)",
    );
    run(
        &engine,
        "m = p:GetMouse() moves, idles = 0, 0 m.Move:connect(function() moves = moves + 1 end) m.Idle:connect(function() idles = idles + 1 end)",
    );
    aim(&engine, 21.0, 1.0);
    aim(&engine, 21.0, 1.0);
    run(&engine, "assert(m.Target == box) near(m.Hit.p, Vector3.new(21, 4, 1)) near(me.Humanoid.TargetPoint, m.Hit.p)
        assert(m.TargetSurface == Enum.NormalId.Bottom, tostring(m.TargetSurface)) near(m.Hit.lookVector, Vector3.new(0, -1, 0))
        assert(m.X == 640 and m.Y == 300 and moves == 1 and idles == 1)
        near(Vector3.FromNormalId(Enum.NormalId.Front), Vector3.new(0, 0, -1)) near(Vector3.FromNormalId('Top'), Vector3.new(0, 1, 0))
        m.TargetFilter = box");
    aim(&engine, 21.0, 1.0);
    run(&engine, "assert(m.Target == floor)");
    // Never the player's own body.
    aim(&engine, 0.0, 0.0);
    run(&engine, "assert(m.Target == floor)");
    engine.point(Vec3::ZERO.with_y(50.0), Vec3::Y, Vec2::ZERO);
    run(&engine, "assert(m.Target == nil)");
}

#[test]
fn building_tools() {
    let engine = world(
        "for i, kind in ipairs { 'Grab', 'Clone', 'Hammer' } do local b = Instance.new('HopperBin', pack) b.BinType = kind end
        box = block(20, 1, 0, 2, 2, 2) box.Name = 'Box'
        function boxes() local n = 0 for _, c in pairs(workspace:children()) do if c.Name == 'Box' then n = n + 1 end end return n end",
    );
    engine.select(0);
    aim(&engine, 20.0, 0.0);
    engine.click(true, SCREEN);
    aim(&engine, 30.3, 5.2);
    run(
        &engine,
        "near(box.Position, Vector3.new(30, 1, 5), 0.71) assert(box.Position.y == 1 and box.Position.x % 1 == 0)",
    );
    engine.key("r", true);
    engine.click(false, SCREEN);
    aim(&engine, 0.0, 30.0);
    run(
        &engine,
        "near(box.Position, Vector3.new(30, 1, 5), 0.71) assert(math.abs(box.CFrame.lookVector.x) > 0.99)",
    );

    engine.select(1);
    wait(&engine, 0.1);
    aim(&engine, 30.0, 5.0);
    click(&engine);
    run(&engine, "assert(boxes() == 2)");
    wait(&engine, 0.1);

    engine.select(2);
    aim(&engine, 30.0, 5.0);
    run(&engine, "top = p:GetMouse()");
    click(&engine);
    run(&engine, "assert(boxes() == 1 and box.Parent)");
    // Locked parts stay.
    aim(&engine, -50.0, 5.0);
    click(&engine);
    run(&engine, "assert(floor.Parent)");
}

#[test]
fn hopper_bins_with_scripts() {
    let engine = world("Instance.new('HopperBin', pack).Name = 'Spell'");
    run(
        &engine,
        "b = bag.Spell b.Selected:connect(function(m) note('on')() m.Button1Down:connect(note('down')) end) b.Deselected:connect(note('off'))",
    );
    engine.select(0);
    click(&engine);
    engine.select(0);
    click(&engine);
    run(
        &engine,
        "heard('on', 'down', 'off') assert(b.Parent == bag)",
    );
}

#[test]
fn click_detectors() {
    let engine = world(
        "box = block(20, 1, 0, 2, 2, 2) Instance.new('ClickDetector', box).MouseClick:connect(function(who) clicked = who end)",
    );
    aim(&engine, 20.0, 0.0);
    click(&engine);
    run(&engine, "assert(clicked == p)");
}

#[test]
fn menus_and_messages() {
    let engine = world("");
    let plain = engine.hud(SCREEN).len();
    run(&engine, "g = Instance.new('ScreenGui', p.PlayerGui)
        f = Instance.new('Frame', g) f.Position = UDim2.new(0.5, -100, 0, 50) f.Size = UDim2.new(0, 200, 0, 100)
        b = Instance.new('TextButton', f) b.Position = UDim2.new(0.5, 0, 0.5, 0) b.Size = UDim2.new(0.5, 0, 0.5, 0) b.Text = 'Go'
        assert(b.Size.X.Scale == 0.5 and f.Position.X.Offset == -100 and f.Size + f.Size == UDim2.new(0, 400, 0, 200))
        b.MouseButton1Down:connect(note('press')) b.MouseButton1Click:connect(note('click'))
        p:GetMouse().Button1Down:connect(note('world'))");
    let menu = engine.hud(SCREEN);
    assert!(
        menu.iter()
            .any(|r| r.position == [540.0, 70.0] && r.size == [200.0, 100.0])
    );
    assert!(
        menu.iter()
            .any(|r| r.position == [640.0, 120.0] && r.size == [100.0, 50.0])
    );
    let point = |x, y| engine.point(Vec3::ZERO.with_y(50.0), Vec3::NEG_Y, Vec2::new(x, y));
    point(700.0, 140.0);
    click(&engine);
    run(&engine, "heard('press', 'click')");
    point(560.0, 60.0);
    click(&engine);
    run(&engine, "heard('world') f.Visible = false");
    point(700.0, 140.0);
    click(&engine);
    run(&engine, "heard('world')");
    assert_eq!(engine.hud(SCREEN).len(), plain);
    run(
        &engine,
        "m = Instance.new('Message', workspace) m.Text = 'Hello'",
    );
    assert!(engine.hud(SCREEN).len() > plain);
    run(&engine, "m:remove()");
    assert_eq!(engine.hud(SCREEN).len(), plain);
}

#[test]
fn meshes_change_only_the_look() {
    let engine = world(
        "head = block(0, 50, 0, 2, 1, 1) m = Instance.new('SpecialMesh', head) m.MeshType = 'Head' m.Scale = Vector3.new(1.25, 1.25, 1.25)
        block(9, 50, 0, 2, 2, 2).Shape = 'Ball' b = Instance.new('BlockMesh', block(18, 50, 0, 2, 2, 2)) b.Scale = Vector3.new(1, 0.5, 1) b.Offset = Vector3.new(0, 1, 0)
        Instance.new('WedgePart', workspace).Position = Vector3.new(27, 50, 0)",
    );
    let looks = engine.looks(false);
    let at = |x: f32| {
        looks
            .iter()
            .find(|l| l.part.position.x == x && l.part.position.y > 40.0)
            .unwrap()
            .part
    };
    assert_eq!(
        (at(0.0).shape, at(0.0).size),
        (Shape::Head, Vec3::splat(1.25))
    );
    assert_eq!(at(9.0).shape, Shape::Ball);
    assert_eq!(
        (at(18.0).size, at(18.0).position.y),
        (Vec3::new(2.0, 1.0, 2.0), 51.0)
    );
    assert_eq!(at(27.0).shape, Shape::Wedge);
    run(&engine, "assert(head.Size.x == 2)");
    // The player's own head is as wide as it is tall, and has a face.
    let heads: Vec<_> = looks.iter().filter(|l| l.face).collect();
    assert_eq!((heads.len(), heads[0].part.size), (1, Vec3::splat(1.25)));
}

#[test]
fn round_things_roll_and_forces_push() {
    let engine = world(
        "slope = block(60, 5, 0, 40, 1, 20) slope.CFrame = CFrame.new(60, 5, 0) * CFrame.Angles(0, 0, 0.2)
        ball = block(65, 9, 0, 2, 2, 2) ball.Shape = 0 ball.Anchored = false
        up = block(0, 50, 50, 2, 2, 2) f = Instance.new('BodyForce', up) f.force = Vector3.new(0, 196.2 * 8, 0) up.Anchored = false
        slow = block(20, 50, 50, 2, 2, 2) v = Instance.new('BodyVelocity', slow) v.velocity = Vector3.new(0, -10, 0) v.maxForce = Vector3.new(0, 99999, 0) slow.Anchored = false",
    );
    wait(&engine, 1.8);
    run(
        &engine,
        "assert(ball.Position.x < 55, ball.Position.x) near(up.Position, Vector3.new(0, 50, 50), 0.5) near(slow.Position, Vector3.new(20, 30, 50), 1)",
    );
}

#[test]
fn names_show_in_the_world() {
    let engine = world(
        "m = Instance.new('Model', workspace) m.Name = 'Buy' h = block(0, 5, -20, 2, 1, 2) h.Name = 'Head' h.Parent = m
        Instance.new('Humanoid', m)",
    );
    run(
        &engine,
        "f = Instance.new('Frame', Instance.new('ScreenGui', p.PlayerGui)) f.Size = UDim2.new(0.5, 10, 0, 40) f.BackgroundTransparency = 1",
    );
    let look = |yaw| {
        let position = Vec3::new(0.0, 6.0, 0.0);
        engine.set_camera(&brickwright::camera::Camera {
            position,
            yaw,
            pitch: 0.0,
        });
        engine.hud(SCREEN).len()
    };
    let (towards, away) = (look(0.0), look(3.1));
    // Three letters and their edges, and no health since it isn't alive.
    assert_eq!(towards, away + 15);
    run(
        &engine,
        "assert(f.AbsoluteSize.X == 650 and f.AbsoluteSize.Y == 40)",
    );
    run(&engine, "wall = block(0, 5, -10, 20, 20, 1)");
    wait(&engine, 0.1);
    assert_eq!(look(0.0), away, "not through walls");
}

#[test]
fn dragging_with_empty_hands() {
    let engine = world(
        "b = block(10, 1, 0, 2, 2, 2) b.Anchored = false b.CFrame = CFrame.new(10, 1, 0) * CFrame.Angles(0, 0.3, 0)
        fixed = block(-10, 1, 0, 2, 2, 2)",
    );
    aim(&engine, 10.0, 0.0);
    engine.click(true, SCREEN);
    aim(&engine, 20.0, 5.0);
    engine.click(false, SCREEN);
    run(
        &engine,
        "near(b.Position, Vector3.new(20, 1, 5), 1.1) assert(math.abs(b.CFrame.lookVector.Z) > 0.999, 'straight')",
    );
    aim(&engine, -10.0, 0.0);
    engine.click(true, SCREEN);
    aim(&engine, -20.0, 5.0);
    engine.click(false, SCREEN);
    run(
        &engine,
        "near(fixed.Position, Vector3.new(-10, 1, 0))
        -- Things put inside others end up on top.
        b.Position = fixed.Position near(b.Position, Vector3.new(-10, 3, 0), 0.01)",
    );
}

#[test]
fn picking_up_and_dropping() {
    let engine = world(
        "function gun(name, x) local t = Instance.new('Tool') t.Name = name
            local h = Instance.new('Part', t) h.Name = 'Handle' h.Size = Vector3.new(1, 1, 2) h.Position = Vector3.new(x, 0.5, 0)
            for _, e in pairs { 'Equipped', 'Unequipped' } do t[e]:connect(note(name .. e)) end
            t.Parent = workspace return t end
        a = gun('A', 8) b = gun('B', 16)
        zombie = Instance.new('Model', workspace) Instance.new('Humanoid', zombie)
        theirs = gun('C', -8) theirs.Parent = zombie",
    );
    run(&engine, "assert(a.Parent == workspace)");
    engine.control(Vec3::X, false);
    wait(&engine, 0.6);
    run(&engine, "assert(a.Parent == me) heard('AEquipped')");
    wait(&engine, 0.6);
    run(
        &engine,
        "assert(a.Parent == me and b.Parent == bag) heard()",
    );
    engine.control(Vec3::ZERO, false);
    engine.drop_held();
    wait(&engine, 2.0);
    run(
        &engine,
        "heard('AUnequipped') assert(a.Parent == workspace)
        local far = (a.Handle.Position - me.Torso.Position) * Vector3.new(1, 0, 1)
        assert(far.magnitude > 3 and far.magnitude < 9, far.magnitude) assert(a.Handle.Position.y < 2)",
    );
    engine.control(Vec3::X, false);
    wait(&engine, 0.6);
    run(&engine, "assert(a.Parent == me) a.CanBeDropped = false");
    engine.drop_held();
    run(&engine, "assert(a.Parent == me)");
    engine.control(Vec3::NEG_X, false);
    wait(&engine, 3.0);
    run(&engine, "assert(theirs.Parent == zombie)");
}
