use brickwright::Engine;
use brickwright::place::{Summary, is_place};
use rbx_dom_weak::types::{BrickColor, CFrame, Color3uint8, Matrix3, Variant, Vector3};
use rbx_dom_weak::{InstanceBuilder, WeakDom};

fn load(bytes: &[u8]) -> (Engine, Summary) {
    assert!(is_place(bytes));
    let engine = Engine::new().unwrap();
    let summary = engine.load_place(bytes).unwrap();
    (engine, summary)
}

fn check(engine: &Engine, source: &str) {
    if let Err(e) = engine.run("check", source) {
        panic!("{e}");
    }
}

fn part(name: &str) -> InstanceBuilder {
    InstanceBuilder::new("Part").with_name(name)
}

fn script(name: &str, source: &str) -> InstanceBuilder {
    InstanceBuilder::new("Script")
        .with_name(name)
        .with_property("Source", source.to_owned())
}

fn place(contents: Vec<InstanceBuilder>) -> WeakDom {
    let workspace = InstanceBuilder::new("Workspace").with_children(contents);
    WeakDom::new(InstanceBuilder::new("DataModel").with_child(workspace))
}

fn binary(dom: &WeakDom) -> Vec<u8> {
    let mut bytes = Vec::new();
    rbx_binary::to_writer(&mut bytes, dom, dom.root().children()).unwrap();
    bytes
}

fn xml(dom: &WeakDom) -> Vec<u8> {
    let mut bytes = Vec::new();
    rbx_xml::to_writer_default(&mut bytes, dom, dom.root().children()).unwrap();
    bytes
}

#[test]
fn old_xml_place() {
    // Written by hand the way 2012 files look: `size` in lower case, a number
    // for the color, and a rotation matrix listed one row at a time.
    let (engine, summary) = load(
        br#"<roblox version="4">
        <Item class="Workspace" referent="RBX0">
          <Properties><string name="Name">Workspace</string></Properties>
          <Item class="Model" referent="RBX1">
            <Properties><string name="Name">House</string></Properties>
            <Item class="Part" referent="RBX2">
              <Properties>
                <bool name="Anchored">true</bool>
                <int name="BrickColor">21</int>
                <CoordinateFrame name="CFrame"><X>1</X><Y>2</Y><Z>3</Z>
                  <R00>0</R00><R01>-1</R01><R02>0</R02>
                  <R10>1</R10><R11>0</R11><R12>0</R12>
                  <R20>0</R20><R21>0</R21><R22>1</R22></CoordinateFrame>
                <bool name="CanCollide">false</bool>
                <string name="Name">Wall</string>
                <float name="Transparency">0.25</float>
                <Vector3 name="size"><X>4</X><Y>5</Y><Z>6</Z></Vector3>
              </Properties>
            </Item>
          </Item>
        </Item></roblox>"#,
    );
    assert_eq!((summary.parts, summary.unanchored), (1, 0));
    check(
        &engine,
        r#"
        local w = workspace.House.Wall
        assert(w.Position == Vector3.new(1, 2, 3) and w.Size == Vector3.new(4, 5, 6))
        assert(w.BrickColor.Name == "Bright red" and w.Color == BrickColor.new(21).Color)
        assert(w.Anchored and not w.CanCollide and w.Transparency == 0.25)
        -- A quarter turn about Z points "right" upwards.
        assert((w.CFrame.rightVector - Vector3.new(0, 1, 0)).magnitude < 1e-4)
    "#,
    );
}

#[test]
fn both_formats_round_trip() {
    let turn = Matrix3::new(
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(-1.0, 0.0, 0.0),
    );
    let dom = place(vec![
        part("A")
            .with_property("Size", Vector3::new(1.0, 2.0, 3.0))
            .with_property("CFrame", CFrame::new(Vector3::new(7.0, 8.0, 9.0), turn))
            .with_property("Color", Color3uint8::new(10, 20, 30))
            .with_property("Anchored", true)
            .with_property("Velocity", Vector3::new(0.0, 1.0, 0.0)),
        part("B").with_property("BrickColor", Variant::BrickColor(BrickColor::BrightBlue)),
    ]);
    for bytes in [binary(&dom), xml(&dom)] {
        let (engine, summary) = load(&bytes);
        assert_eq!((summary.parts, summary.unanchored), (2, 1));
        check(
            &engine,
            r#"
            local a, b = workspace.A, workspace.B
            assert(a.Size == Vector3.new(1, 2, 3) and a.Position == Vector3.new(7, 8, 9))
            assert((a.CFrame.lookVector - Vector3.new(-1, 0, 0)).magnitude < 1e-4)
            assert(a.Color == Color3.fromRGB(10, 20, 30) and a.Anchored)
            assert(b.BrickColor.Name == "Bright blue", b.BrickColor.Name)
        "#,
        );
    }
}

#[test]
fn scripts_run_with_their_own_globals() {
    let dom = place(vec![
        part("P").with_property("Anchored", true).with_child(script(
            "One",
            "x = 1 wait(0.1) script.Parent.Name = 'Done' .. x",
        )),
        script(
            "Two",
            "assert(x == nil) x = 2 _G.shared_value = script.Name",
        ),
        script("Broken", "this is not lua"),
        script("Off", "_G.off = true").with_property("Disabled", true),
        script("Last", "_G.last = _G.shared_value"),
        InstanceBuilder::new("LocalScript").with_property("Source", "_G.off = true".to_owned()),
    ]);
    let (engine, summary) = load(&binary(&dom));
    assert_eq!((summary.scripts.len(), summary.local_scripts), (4, 1));
    engine.start_scripts(&summary.scripts);
    check(
        &engine,
        "assert(_G.last == 'Two' and x == nil and not _G.off)",
    );
    engine.step(0.2);
    check(&engine, "assert(workspace:FindFirstChild('Done1'))");
}

#[test]
fn unknown_classes_keep_their_place_in_the_tree() {
    let holder = InstanceBuilder::new("Hat")
        .with_name("Holder")
        .with_child(part("Inside"));
    let (engine, summary) = load(&binary(&place(vec![holder])));
    assert_eq!(summary.unknown.get("Hat"), Some(&1));
    assert!(summary.to_string().contains("Hat x1"));
    check(
        &engine,
        "local h = workspace.Holder
        assert(h.ClassName == 'Hat' and h:IsA('Hat') and h:IsA('Instance') and not h:IsA('Part'))
        assert(h.Inside:IsA('Part') and h:IsA('Accoutrement') and not h:IsA('BasePart'))",
    );
}

#[test]
fn models_go_into_the_workspace() {
    let model = InstanceBuilder::new("Model")
        .with_name("Car")
        .with_child(part("Wheel"));
    let dom = WeakDom::new(InstanceBuilder::new("DataModel").with_child(model));
    let (engine, _) = load(&binary(&dom));
    check(&engine, "assert(workspace.Car.Wheel)");
}

#[test]
fn stored_things_stay_out_of_the_world() {
    let storage = InstanceBuilder::new("Lighting")
        .with_children(vec![part("Spare"), script("Stored", "_G.ran = true")]);
    let mut dom = place(vec![]);
    dom.insert(dom.root_ref(), storage);
    let (engine, summary) = load(&binary(&dom));
    assert!(summary.scripts.is_empty() && engine.parts().is_empty());
    check(
        &engine,
        "assert(game.Lighting.Spare and game:GetService('Lighting') == game.Lighting)
        local n = 0
        for _, c in ipairs(game:GetChildren()) do if c.Name == 'Lighting' then n = n + 1 end end
        assert(n == 1)
        game.Lighting.Spare:clone().Parent = workspace",
    );
    assert_eq!(engine.parts().len(), 1);
}

#[test]
fn damaged_files_are_errors() {
    let good = binary(&place(vec![part("P")]));
    for bytes in [
        &good[..good.len() / 2],
        b"<roblox!garbage",
        b"<roblox><Item",
        b"<roblox",
    ] {
        assert!(Engine::new().unwrap().load_place(bytes).is_err());
    }
}

#[test]
fn nonsense_values_are_ignored() {
    let bad = part("P")
        .with_property("Size", Vector3::new(f32::NAN, 1.0, 1.0))
        .with_property("Transparency", f32::NAN)
        .with_property(
            "CFrame",
            CFrame::new(Vector3::new(f32::INFINITY, 0.0, 0.0), Matrix3::identity()),
        );
    let (engine, _) = load(&binary(&place(vec![bad])));
    let p = engine.parts()[0];
    assert!(p.position.is_finite() && p.size.is_finite() && p.transparency == 0.0);
    engine.step(0.1);
}

#[test]
fn freezing_holds_everything_still() {
    let (engine, _) = load(&binary(&place(vec![part("P")])));
    engine.freeze();
    engine.step(1.0);
    assert_eq!(engine.parts()[0].position.y, 0.0);
    assert!(!engine.is_busy());
}

#[test]
fn clone_and_remove() {
    check(
        &Engine::new().unwrap(),
        "local m = Instance.new('Model', workspace)
        local p = Instance.new('Part', m)
        p.Name = 'Brick' p.Transparency = 0.5
        local c = m:clone()
        assert(c.Parent == nil and c.Brick ~= p and c.Brick.Transparency == 0.5)
        c.Brick.Name = 'Other'
        assert(p.Name == 'Brick')
        m:remove() assert(m.Parent == nil) m.Parent = workspace
        assert(#workspace:children() == 1 and not pcall(function() workspace:clone() end))",
    );
}

#[test]
fn example_house_works() {
    let bytes = include_bytes!("../examples/house.rbxlx");
    let (engine, summary) = load(bytes);
    assert_eq!(summary.scripts.len(), 3);
    engine.start_scripts(&summary.scripts);
    for _ in 0..110 {
        engine.step(1.0 / 60.0);
    }
    check(
        &engine,
        "assert(workspace.House.Door.Transparency == 1 and not workspace.House.Door.CanCollide)
        assert(workspace.Crate.Position.Y < 4)",
    );
}

#[test]
fn surfaces_are_drawn_on_the_right_sides() {
    let engine = Engine::new().unwrap();
    engine
        .run(
            "test",
            "local function part(class) local p = Instance.new(class, workspace) p.Anchored = true return p end
            part('Part')
            local p = part('Part') p.TopSurface = 'Smooth' p.BottomSurface = 'Weld' p.FrontSurface = 'Studs' p.RightSurface = 'Inlet'
            Instance.new('BlockMesh', part('Part'))
            part('Part').Shape = 'Ball'
            p:Clone().Parent = workspace",
        )
        .unwrap();
    // Four bits each: front, bottom, left, back, top, right.
    let surfaces: Vec<u32> = engine.looks(false).iter().map(|l| l.surfaces).collect();
    assert_eq!(surfaces, [0x04_00_30, 0x32_00_04, 0, 0, 0x32_00_04]);
}

#[test]
fn notes_about_missing_things_are_skipped() {
    let (_, summary) = load(
        br#"<roblox version="4"><External>null</External><External>nil</External>
        <Item class="Workspace" referent="A"><Properties><string name="Name">Workspace</string></Properties>
        <Item class="Part" referent="B"><Properties><string name="Name">Wall</string></Properties><External>RBX9</External></Item>
        <External>RBX7</External></Item></roblox>"#,
    );
    assert_eq!(summary.parts, 1);
}

#[test]
fn materials_and_edges_are_drawn() {
    let engine = Engine::new().unwrap();
    engine
        .run(
            "test",
            "local function part(class) local p = Instance.new(class, workspace) p.Anchored = true return p end
            part('Part')
            local p = part('Part') p.Material = 'Wood'
            p:Clone().Parent = workspace
            part('WedgePart').Material = 'Slate'
            local b = part('Part') b.Shape = 'Ball' b.Material = 'Ice'
            p.Material = 'Plastic'",
        )
        .unwrap();
    // The material, and above it 1 for a block's edges or 2 for a wedge's.
    let finishes: Vec<u32> = engine.looks(false).iter().map(|l| l.finish).collect();
    assert_eq!(finishes, [0x100, 0x100, 0x101, 0x202, 0x008]);
}
