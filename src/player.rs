//! The person playing: joining, spawning, dying and coming back.

use std::collections::HashSet;

use glam::{EulerRot, Mat3, Quat, Vec2, Vec3};
use mlua::{Lua, Result};
use rbx_dom_weak::types::{BrickColor as SavedColor, Variant};

use crate::brick_color::BrickColor;
use crate::cframe::CFrame;
use crate::reflect::Prop;
use crate::script::{self, Arg, Event, Shared};
use crate::seats::{self, Seated};
use crate::tree::{Id, Part, Tree};

/// Seconds between dying and coming back.
const RESPAWN_TIME: f32 = 5.0;
/// Health regained per second, as a share of the maximum.
const HEALING: f32 = 0.01;
/// From the ground to the middle of the torso.
const HIP_HEIGHT: f32 = 3.0;

/// The player at this computer.
#[derive(Debug, Clone)]
pub struct Player {
    pub id: Id,
    /// Which way the keys point, on the ground, at most 1 long.
    pub direction: Vec3,
    pub jumping: bool,
    /// The yaw to keep facing, when the mouse turns the character.
    pub facing: Option<f32>,
    respawn_in: Option<f32>,
    shield_left: f32,
    spawns: usize,
    /// What's on the hotbar.
    pub slots: Vec<Id>,
    /// The `HopperBin` in use. Tools in use are in the character instead.
    pub bin: Option<Id>,
    /// Mice scripts are listening to, and the tool each belongs to.
    pub mice: Vec<(Option<Id>, Id)>,
    /// The part the mouse points at, where, and which way its surface faces.
    pub target: Option<(Id, Vec3, Vec3)>,
    pub cursor: Vec2,
    pub drag: Option<Drag>,
    pub seat: Option<Seated>,
    /// Seconds before sitting down is possible again.
    pub seat_rest: f32,
    /// Seconds until things can be picked up again.
    pub hands_rest: f32,
    /// Steering to the right and driving forwards, each from -1 to 1.
    pub drive: Vec2,
    /// What's being typed into the chat.
    pub typing: Option<String>,
    /// The latest messages, and who said them.
    pub said: Vec<(String, String)>,
}

impl Player {
    /// Whether a script gave the mouse a picture of its own, as guns do.
    /// That picture isn't available, so a plain crosshair stands in for it.
    pub fn aims(&self, tree: &Tree) -> bool {
        self.mice.iter().any(|&(tool, mouse)| {
            tool.is_some_and(|t| is_held(tree, self, t))
                && matches!(tree.prop(mouse, "Icon"), Some(prop) if has_address(prop))
        })
    }
}

fn has_address(prop: &Prop) -> bool {
    match prop {
        Prop::Value(Variant::String(address)) => !address.is_empty(),
        Prop::Value(Variant::Content(content)) => content.as_uri().is_some_and(|a| !a.is_empty()),
        Prop::Value(Variant::ContentId(address)) => !address.as_str().is_empty(),
        _ => false,
    }
}

/// A part being moved with the mouse.
#[derive(Debug, Clone, Copy)]
pub struct Drag {
    pub part: Id,
}

/// Each body part: name, size, offset from the torso and colour.
const BODY: [(&str, Vec3, Vec3, i64); 6] = [
    ("Torso", Vec3::new(2.0, 2.0, 1.0), Vec3::ZERO, 106),
    (
        "Head",
        Vec3::new(2.0, 1.0, 1.0),
        Vec3::new(0.0, 1.5, 0.0),
        5,
    ),
    (
        "Left Arm",
        Vec3::new(1.0, 2.0, 1.0),
        Vec3::new(-1.5, 0.0, 0.0),
        5,
    ),
    (
        "Right Arm",
        Vec3::new(1.0, 2.0, 1.0),
        Vec3::new(1.5, 0.0, 0.0),
        5,
    ),
    (
        "Left Leg",
        Vec3::new(1.0, 2.0, 1.0),
        Vec3::new(-0.5, -2.0, 0.0),
        140,
    ),
    (
        "Right Leg",
        Vec3::new(1.0, 2.0, 1.0),
        Vec3::new(0.5, -2.0, 0.0),
        140,
    ),
];

/// Each joint: name, the part it moves, where it is on the torso and on that
/// part, and how it's turned. Old scripts rely on these turns when they pose
/// a character.
const JOINTS: [(&str, &str, Vec3, Vec3, Turn); 5] = [
    (
        "Neck",
        "Head",
        Vec3::new(0.0, 1.0, 0.0),
        Vec3::new(0.0, -0.5, 0.0),
        Turn::Up,
    ),
    (
        "Left Shoulder",
        "Left Arm",
        Vec3::new(-1.0, 0.5, 0.0),
        Vec3::new(0.5, 0.5, 0.0),
        Turn::Left,
    ),
    (
        "Right Shoulder",
        "Right Arm",
        Vec3::new(1.0, 0.5, 0.0),
        Vec3::new(-0.5, 0.5, 0.0),
        Turn::Right,
    ),
    (
        "Left Hip",
        "Left Leg",
        Vec3::new(-1.0, -1.0, 0.0),
        Vec3::new(-0.5, 1.0, 0.0),
        Turn::Left,
    ),
    (
        "Right Hip",
        "Right Leg",
        Vec3::new(1.0, -1.0, 0.0),
        Vec3::new(0.5, 1.0, 0.0),
        Turn::Right,
    ),
];

enum Turn {
    Up,
    Left,
    Right,
}

impl Turn {
    fn matrix(&self) -> Mat3 {
        match self {
            Turn::Up => Mat3::from_cols(-Vec3::X, Vec3::Z, Vec3::Y),
            Turn::Left => Mat3::from_rotation_y(-std::f32::consts::FRAC_PI_2),
            Turn::Right => Mat3::from_rotation_y(std::f32::consts::FRAC_PI_2),
        }
    }
}

fn value(v: impl Into<Variant>) -> Option<Prop> {
    Some(Prop::Value(v.into()))
}

/// Adds the player to the game and gives them a character.
pub fn join(lua: &Lua, state: &Shared) -> Result<()> {
    let (players, id) = {
        let s = &mut *state.borrow_mut();
        if s.player.is_some() {
            return Ok(());
        }
        let tree = &mut s.tree;
        let players = tree.service("Players");
        let id = tree.adopt("Player", players);
        tree.set_name(id, "Player".into());
        for class in ["Backpack", "PlayerGui", "StarterGear"] {
            tree.adopt(class, id);
        }
        // A negative number, like a guest, so no real account is implied.
        tree.set_prop(id, "UserId", value(-1_i64));
        tree.set_prop(players, "LocalPlayer", Some(Prop::Instance(id)));
        tree.set_prop(players, "NumPlayers", value(1_i32));
        let team = starting_team(tree);
        tree.set_prop(id, "Neutral", value(team.is_none()));
        if let Some(color) = team {
            tree.set_prop(id, "TeamColor", value(color));
        }
        tree.local_player = Some(id);
        s.player = Some(Player {
            id,
            direction: Vec3::ZERO,
            jumping: false,
            facing: None,
            respawn_in: None,
            shield_left: 0.0,
            spawns: 0,
            slots: Vec::new(),
            bin: None,
            mice: Vec::new(),
            target: None,
            cursor: Vec2::ZERO,
            drag: None,
            seat: None,
            seat_rest: 0.0,
            hands_rest: 0.0,
            drive: Vec2::ZERO,
            typing: None,
            said: Vec::new(),
        });
        (players, id)
    };
    script::fire(lua, state, players, Event::ChildAdded, Arg::Instance(id))?;
    script::fire(lua, state, players, Event::PlayerAdded, Arg::Instance(id))?;
    load_character(lua, state)
}

fn starting_team(tree: &Tree) -> Option<SavedColor> {
    let teams = tree.find_service("Teams")?;
    let mut teams = tree
        .children(teams)
        .iter()
        .copied()
        .filter(|&t| tree.class(t) == "Team");
    let team = teams.find(|&t| tree.flag(t, "AutoAssignable", true))?;
    tree.color(team, "TeamColor")
}

pub fn character(tree: &Tree, player: Id) -> Option<Id> {
    match tree.prop(player, "Character") {
        Some(&Prop::Instance(id)) => Some(id),
        _ => None,
    }
}

/// Gives the player a new character at a spawn point, with fresh gear.
pub fn load_character(lua: &Lua, state: &Shared) -> Result<()> {
    let (player, old, spent) = {
        let s = &mut *state.borrow_mut();
        let Some(player) = &mut s.player else {
            return Ok(());
        };
        player.respawn_in = None;
        seats::leave(&mut s.tree, player);
        (player.bin, player.target, player.drag) = (None, None, None);
        let gone = player.mice.drain(..).map(|m| m.1).collect();
        player.slots.clear();
        player.spawns += 1;
        let mut spent = Vec::new();
        for class in ["Backpack", "PlayerGui"] {
            if let Some(holder) = s.tree.child_of_class(player.id, class) {
                spent.extend_from_slice(s.tree.children(holder));
            }
        }
        let found = (player.clone(), character(&s.tree, player.id), spent);
        s.forget_handlers(&gone);
        found
    };
    for id in old.into_iter().chain(spent) {
        script::destroy(lua, state, id)?;
    }

    let (model, workspace) = {
        let s = &mut *state.borrow_mut();
        let tree = &mut s.tree;
        let (place, turn, shield) = spawn_point(tree, player.id, player.spawns - 1);
        let model = build(tree, place, turn);
        let name = tree.name(player.id).to_owned();
        tree.set_name(model, name);
        if shield > 0.0 {
            tree.adopt("ForceField", model);
        }
        if let Some(p) = &mut s.player {
            p.shield_left = shield;
        }
        tree.set_prop(player.id, "Character", Some(Prop::Instance(model)));
        wear_team(tree, player.id);
        (model, tree.workspace())
    };
    script::set_parent(lua, state, model, Some(workspace))?;

    for (from, to) in [("StarterPack", "Backpack"), ("StarterGui", "PlayerGui")] {
        let (gear, holder) = {
            let tree = &mut state.borrow_mut().tree;
            let from = tree.service(from);
            let gear = tree.children(from).to_vec();
            let gear: Vec<Id> = gear.into_iter().map(|id| tree.duplicate(id)).collect();
            (gear, tree.child_of_class(player.id, to))
        };
        for item in gear {
            script::set_parent(lua, state, item, holder)?;
        }
    }
    script::fire(
        lua,
        state,
        player.id,
        Event::CharacterAdded,
        Arg::Instance(model),
    )
}

/// Makes a character with its torso here, not yet in the world.
fn build(tree: &mut Tree, place: Vec3, turn: Quat) -> Id {
    // Building it under a detached model keeps it out of the world so far.
    let model = tree.create("Model").expect("models can be created");
    let mut parts = Vec::new();
    for (name, size, offset, color) in BODY {
        let id = tree.adopt("Part", model);
        tree.set_name(id, name.into());
        for side in ["TopSurface", "BottomSurface"] {
            tree.set_prop(id, side, value(rbx_dom_weak::types::Enum::from_u32(0)));
        }
        if let Some(part) = tree.part_mut(id) {
            part.size = size;
            part.position = place + turn * offset;
            part.rotation = turn;
            part.anchored = false;
            part.set_brick_color(BrickColor::from_number(color));
        }
        parts.push((name, id));
    }
    let find = |name: &str| parts.iter().find(|p| p.0 == name).map(|p| p.1);
    let torso = parts[0].1;
    for (name, part, on_torso, on_part, turn) in JOINTS {
        let joint = tree.adopt("Motor6D", torso);
        tree.set_name(joint, name.into());
        tree.set_prop(joint, "Part0", Some(Prop::Instance(torso)));
        tree.set_prop(joint, "Part1", find(part).map(Prop::Instance));
        for (side, position) in [("C0", on_torso), ("C1", on_part)] {
            let frame = CFrame {
                position,
                rotation: turn.matrix(),
            };
            tree.set_prop(joint, side, value(rbx_dom_weak::types::CFrame::from(frame)));
        }
        tree.set_prop(joint, "MaxVelocity", value(0.1_f32));
    }
    let head = find("Head").map(Prop::Instance);
    tree.set_prop(model, "PrimaryPart", head);
    tree.adopt("Humanoid", model);
    if let Some(head) = find("Head") {
        let mesh = tree.adopt("SpecialMesh", head);
        tree.set_name(mesh, "Mesh".into());
        tree.set_prop(
            mesh,
            "MeshType",
            value(rbx_dom_weak::types::Enum::from_u32(0)),
        );
        let scale = rbx_dom_weak::types::Vector3::new(1.25, 1.25, 1.25);
        tree.set_prop(mesh, "Scale", value(scale));
        let face = tree.adopt("Decal", head);
        tree.set_name(face, "face".into());
    }
    model
}

/// Medium stone grey.
const PLAIN: i64 = 194;

/// Where to appear, facing which way, and for how many seconds to be safe.
fn spawn_point(tree: &Tree, player: Id, turn: usize) -> (Vec3, Quat, f32) {
    let parts = tree.workspace_parts();
    let color = tree.color(player, "TeamColor");
    let neutral = tree.flag(player, "Neutral", true);
    let pads: Vec<&(Id, Part)> = parts
        .iter()
        .filter(|(id, _)| tree.class(*id) == "SpawnLocation")
        .collect();
    let mine: Vec<_> = pads
        .iter()
        .filter(|(id, _)| {
            tree.flag(*id, "Neutral", true) || (!neutral && tree.color(*id, "TeamColor") == color)
        })
        .collect();
    // With no team, a pad in the colour new players start with will do.
    let plain: Vec<_> = pads
        .iter()
        .filter(|(id, _)| neutral && tree.color(*id, "TeamColor").map(|c| c as i64) == Some(PLAIN))
        .collect();
    let mine = if mine.is_empty() { plain } else { mine };
    let (mut spot, facing, shield) = if !mine.is_empty() {
        let (id, pad) = mine[turn % mine.len()];
        let ahead = pad.rotation * -Vec3::Z;
        let facing = Quat::from_rotation_y((-ahead.x).atan2(-ahead.z));
        (pad.position, facing, tree.number(*id, "Duration"))
    } else {
        // With no pad, use the middle of the world, or else its biggest part.
        let over_middle = parts.iter().any(|(_, p)| covers(p, Vec3::ZERO, 0.0));
        let biggest = parts.iter().filter(|(_, p)| p.can_collide).max_by(|a, b| {
            let area = |p: &Part| p.size.x * p.size.z;
            area(&a.1).total_cmp(&area(&b.1))
        });
        let spot = match biggest {
            Some((_, p)) if !over_middle => p.position,
            _ => Vec3::ZERO,
        };
        let top = parts
            .iter()
            .filter(|(_, p)| p.can_collide && covers(p, spot, 0.0));
        let top = top
            .map(|(_, p)| p.position.y + extents(p).y)
            .reduce(f32::max);
        (
            Vec3::new(spot.x, top.unwrap_or(0.0), spot.z),
            Quat::IDENTITY,
            0.0,
        )
    };

    // Rise out of anything solid that's in the way.
    let solid: Vec<_> = parts.iter().filter(|(_, p)| p.can_collide).collect();
    for _ in 0..100 {
        let blocked = solid.iter().filter(|(_, p)| {
            let (low, high) = (p.position.y - extents(p).y, p.position.y + extents(p).y);
            covers(p, spot, 1.0) && high > spot.y + 0.01 && low < spot.y + 2.0 * HIP_HEIGHT
        });
        let top = blocked
            .map(|(_, p)| p.position.y + extents(p).y)
            .reduce(f32::max);
        let Some(top) = top else { break };
        spot.y = top;
    }
    (spot + Vec3::Y * HIP_HEIGHT, facing, shield)
}

/// Half the size of the box, lined up with the world, that holds a part.
pub fn extents(part: &Part) -> Vec3 {
    let m = Mat3::from_quat(part.rotation);
    Mat3::from_cols(m.x_axis.abs(), m.y_axis.abs(), m.z_axis.abs()) * part.size / 2.0
}

/// Whether a part is above or below this spot, or within `margin` of that.
fn covers(part: &Part, spot: Vec3, margin: f32) -> bool {
    let (gap, half) = ((part.position - spot).abs(), extents(part));
    gap.x < half.x + margin && gap.z < half.z + margin
}

/// Heals the player, and brings them back a while after they die.
pub fn step(lua: &Lua, state: &Shared, seconds: f32) -> Result<()> {
    let (humanoid, health, whole, unshield) = {
        let s = &mut *state.borrow_mut();
        let Some(player) = &mut s.player else {
            return Ok(());
        };
        if let Some(left) = &mut player.respawn_in {
            *left -= seconds;
            if *left > 0.0 {
                return Ok(());
            }
            (None, 0.0, false, None)
        } else {
            let tree = &s.tree;
            let model =
                character(tree, player.id).filter(|&m| tree.is_descendant_of(m, tree.workspace()));
            let humanoid = model.and_then(|m| tree.child_of_class(m, "Humanoid"));
            let health = humanoid.map_or(0.0, |h| tree.health(h));
            // Losing the head or torso is deadly.
            let whole = model.is_some_and(|m| {
                let torso = tree.find_child(m, "Torso");
                let neck = torso.and_then(|t| tree.find_child(t, "Neck"));
                tree.find_child(m, "Head").is_some() && neck.is_some()
            });
            if health <= 0.0 {
                player.respawn_in = Some(RESPAWN_TIME);
                seats::leave(&mut s.tree, player);
                s.sounds.stop_steps();
                s.sounds.effect("uuhhh", 0.6);
                return Ok(());
            }
            let shielded = player.shield_left > 0.0;
            player.shield_left -= seconds;
            let unshield = (shielded && player.shield_left <= 0.0)
                .then(|| tree.child_of_class(model?, "ForceField"))
                .flatten();
            (humanoid, health, whole, unshield)
        }
    };
    if let Some(shield) = unshield {
        script::destroy(lua, state, shield)?;
    }
    let Some(humanoid) = humanoid else {
        return load_character(lua, state);
    };
    if !whole {
        return script::set_health(lua, state, humanoid, 0.0);
    }
    let max = state.borrow().tree.number(humanoid, "MaxHealth");
    if health < max {
        script::set_health(lua, state, humanoid, health + max * HEALING * seconds)?;
    }
    Ok(())
}

/// An arm or leg held straight out.
const FORWARD: f32 = std::f32::consts::FRAC_PI_2;

/// Poses the character for what it's doing.
pub fn animate(
    tree: &mut Tree,
    player: Id,
    time: f64,
    moving: bool,
    grounded: bool,
    sitting: bool,
) {
    let Some(model) = character(tree, player) else {
        return;
    };
    let Some(torso) = tree.find_child(model, "Torso") else {
        return;
    };
    let swing = (time * 9.0).sin() as f32;
    // How far to swing each arm and leg forward, in radians, and how fast.
    let (left_arm, right_arm, left_leg, right_leg, speed): (f32, f32, f32, f32, f32) =
        match (grounded, moving) {
            _ if sitting => (1.2, 1.2, FORWARD, FORWARD, 0.4),
            (false, _) => (3.0, 3.0, 0.0, 0.0, 0.4),
            (true, true) => (swing, -swing, -swing, swing, 0.2),
            (true, false) => (0.0, 0.0, 0.0, 0.0, 0.2),
        };
    let holding = tree.child_of_class(model, "Tool");
    let right_arm = match holding.and_then(|t| tree.find_child(t, "Handle")) {
        Some(_) => FORWARD,
        None => right_arm,
    };
    // The left joints face the other way.
    for (name, angle) in [
        ("Left Shoulder", -left_arm),
        ("Right Shoulder", right_arm),
        ("Left Hip", -left_leg),
        ("Right Hip", right_leg),
    ] {
        if let Some(joint) = tree.find_child(torso, name) {
            tree.set_prop(joint, "DesiredAngle", value(angle));
            tree.set_prop(joint, "MaxVelocity", value(speed));
        }
    }
}

/// Colours the character's torso for their team.
fn wear_team(tree: &mut Tree, player: Id) {
    if tree.flag(player, "Neutral", true) {
        return;
    }
    let color = tree.color(player, "TeamColor");
    let torso = character(tree, player).and_then(|m| tree.find_child(m, "Torso"));
    if let (Some(color), Some(torso)) = (color, torso)
        && let Some(part) = tree.part_mut(torso)
    {
        part.set_brick_color(BrickColor::from_number(color as i64));
    }
}

/// Stepping on another team's pad joins that team, where the pad allows it.
pub fn touch_pad(tree: &mut Tree, player: Id, part: Id, pad: Id) -> bool {
    let mine = character(tree, player).is_some_and(|m| tree.parent(part) == Some(m));
    if mine
        && tree.class(pad) == "SpawnLocation"
        && tree.flag(pad, "AllowTeamChangeOnTouch", false)
        && !tree.flag(pad, "Neutral", true)
        && let Some(color) = tree.color(pad, "TeamColor")
    {
        let changed = tree.color(player, "TeamColor") != Some(color);
        tree.set_prop(player, "TeamColor", value(color));
        tree.set_prop(player, "Neutral", value(false));
        wear_team(tree, player);
        return changed;
    }
    false
}

/// The parts of the player's own character.
pub fn body(tree: &Tree, player: Id) -> HashSet<Id> {
    character(tree, player)
        .map(|m| tree.descendants(m).into_iter().collect())
        .unwrap_or_default()
}

/// The way a rotation faces, as a camera yaw.
pub fn yaw(rotation: Quat) -> f32 {
    rotation.to_euler(EulerRot::YXZ).0
}

/// What to hide in first person: the body, but not what it's holding.
pub fn in_the_way(tree: &Tree, player: Id) -> HashSet<Id> {
    let mut hidden = body(tree, player);
    let model = character(tree, player);
    for &item in model.map(|m| tree.children(m)).unwrap_or_default() {
        if tree.class(item) == "Tool" {
            for part in tree.descendants(item) {
                hidden.remove(&part);
            }
        }
    }
    hidden
}

pub fn humanoid(tree: &Tree, player: Id) -> Option<Id> {
    tree.child_of_class(character(tree, player)?, "Humanoid")
}

pub fn is_held(tree: &Tree, player: &Player, item: Id) -> bool {
    player.bin == Some(item)
        || character(tree, player.id).is_some_and(|c| tree.parent(item) == Some(c))
}

/// What to call something on the hotbar.
pub fn tool_name(tree: &Tree, id: Id) -> &str {
    let kind = match tree.prop(id, "BinType") {
        Some(Prop::Value(Variant::Enum(kind))) => kind.to_u32(),
        _ => 0,
    };
    // These usually only have a picture to tell them apart.
    match kind {
        1 | 2 => "Move",
        3 => "Copy",
        4 => "Delete",
        _ => tree.name(id),
    }
}
