//! Holding and using things: tools, the classic building tools, the mouse
//! and the keys.

use std::collections::HashSet;

use glam::{Mat3, Quat, Vec2, Vec3};
use mlua::{Lua, Result, Value};
use rbx_dom_weak::types::{CFrame as SavedFrame, Enum, Variant, Vector3 as SavedVector};

use crate::cframe::CFrame;
use crate::gui;
use crate::joints;
use crate::physics::Physics;
use crate::player::{self, Drag, Player};
use crate::reflect::Prop;
use crate::script::{self, Arg, Event, Shared};
use crate::tree::{Id, Tree};

/// How far away the mouse can point.
const REACH: f32 = 5000.0;
/// Dragged parts move in steps of this many studs.
const GRID: f32 = 1.0;
/// Which slots there are keys for.
const SLOTS: usize = 10;

/// What a `HopperBin` does by itself, by its number in the file format.
const MOVE: [u32; 2] = [1, 2];
const COPY: u32 = 3;
const DELETE: u32 = 4;

fn holder(tree: &Tree, player: Id) -> Option<Id> {
    tree.child_of_class(player, "Backpack")
}

/// Keeps the hotbar in step with what the player has. Things keep their
/// place while they're held.
pub fn refresh_slots(tree: &Tree, player: &mut Player) {
    let mut have = Vec::new();
    for place in [holder(tree, player.id), player::character(tree, player.id)] {
        let children = place.map_or(&[][..], |p| tree.children(p));
        have.extend(
            children
                .iter()
                .copied()
                .filter(|&c| tree.is_a(c, "BackpackItem")),
        );
    }
    player.slots.retain(|slot| have.contains(slot));
    for item in have {
        if player.slots.len() < SLOTS && !player.slots.contains(&item) {
            player.slots.push(item);
        }
    }
}

/// A new mouse for scripts to listen to. `tool` is what it's for.
fn new_mouse(state: &Shared, tool: Option<Id>) -> Option<Id> {
    let s = &mut *state.borrow_mut();
    let player = s.player.as_mut()?;
    let mouse = s.tree.adopt_loose("PlayerMouse");
    player.mice.push((tool, mouse));
    Some(mouse)
}

/// The mouse that isn't tied to any tool.
pub fn mouse(state: &Shared) -> Option<Id> {
    let existing = {
        let s = state.borrow();
        s.player
            .as_ref()?
            .mice
            .iter()
            .find(|m| m.0.is_none())
            .map(|m| m.1)
    };
    existing.or_else(|| new_mouse(state, None))
}

fn drop_mouse(state: &Shared, tool: Id) {
    let s = &mut *state.borrow_mut();
    let Some(player) = &mut s.player else { return };
    let gone: HashSet<Id> = player
        .mice
        .iter()
        .filter(|m| m.0 == Some(tool))
        .map(|m| m.1)
        .collect();
    player.mice.retain(|m| !gone.contains(&m.1));
    s.forget_handlers(&gone);
}

/// Takes out what's in a slot, or puts it away if it's already out.
pub fn select(lua: &Lua, state: &Shared, slot: usize) -> Result<()> {
    let (item, held) = {
        let s = state.borrow();
        let Some(player) = &s.player else {
            return Ok(());
        };
        let alive = player::humanoid(&s.tree, player.id).is_some_and(|h| s.tree.health(h) > 0.0);
        let Some(&item) = player.slots.get(slot).filter(|_| alive) else {
            return Ok(());
        };
        (item, player::is_held(&s.tree, player, item))
    };
    put_away(lua, state)?;
    if held {
        return Ok(());
    }
    let (is_tool, character) = {
        let s = state.borrow();
        let player = s.player.as_ref().map(|p| p.id);
        (
            s.tree.class(item) == "Tool",
            player.and_then(|p| player::character(&s.tree, p)),
        )
    };
    if is_tool {
        return script::set_parent(lua, state, item, character);
    }
    if let Some(player) = &mut state.borrow_mut().player {
        player.bin = Some(item);
    }
    let Some(mouse) = new_mouse(state, Some(item)) else {
        return Ok(());
    };
    script::fire(lua, state, item, Event::Selected, Arg::Instance(mouse))
}

/// Puts away whatever the player holds.
pub fn put_away(lua: &Lua, state: &Shared) -> Result<()> {
    let (bin, tools, backpack) = {
        let s = &mut *state.borrow_mut();
        let Some(player) = &mut s.player else {
            return Ok(());
        };
        player.drag = None;
        let tools = held_tools(&s.tree, player.id);
        (player.bin.take(), tools, holder(&s.tree, player.id))
    };
    if let Some(bin) = bin {
        script::fire(lua, state, bin, Event::Deselected, Arg::Value(Value::Nil))?;
        drop_mouse(state, bin);
    }
    for tool in tools {
        script::set_parent(lua, state, tool, backpack)?;
    }
    Ok(())
}

fn held_tools(tree: &Tree, player: Id) -> Vec<Id> {
    let model = player::character(tree, player);
    let children = model.map_or(&[][..], |m| tree.children(m));
    children
        .iter()
        .copied()
        .filter(|&c| tree.class(c) == "Tool")
        .collect()
}

/// Reacts to a tool being moved, by the player or by a script.
pub fn moved(lua: &Lua, state: &Shared, tool: Id, old: Option<Id>, new: Option<Id>) -> Result<()> {
    let (character, backpack) = {
        let s = state.borrow();
        let Some(player) = &s.player else {
            return Ok(());
        };
        if s.tree.class(tool) != "Tool" {
            return Ok(());
        }
        (
            player::character(&s.tree, player.id),
            holder(&s.tree, player.id),
        )
    };
    if character.is_none() || old == new {
        return Ok(());
    }
    if old == character {
        let grips = {
            let tree = &state.borrow().tree;
            let arm = character.and_then(|c| tree.find_child(c, "Right Arm"));
            let children = arm.map_or(&[][..], |a| tree.children(a));
            children
                .iter()
                .copied()
                .filter(|&c| tree.name(c) == GRIP)
                .collect::<Vec<_>>()
        };
        for grip in grips {
            script::destroy(lua, state, grip)?;
        }
        script::fire(lua, state, tool, Event::Unequipped, Arg::Value(Value::Nil))?;
        // Some tools take themselves away but keep using the mouse.
        if new == backpack {
            drop_mouse(state, tool);
        }
    }
    if new == character {
        grip(&mut state.borrow_mut().tree, new, tool);
        if let Some(mouse) = new_mouse(state, Some(tool)) {
            script::fire(lua, state, tool, Event::Equipped, Arg::Instance(mouse))?;
        }
    }
    Ok(())
}

/// Seconds after dropping something before picking anything up.
const DROP_REST: f32 = 1.0;
/// How far in front of the player dropped things land.
const DROP_DISTANCE: f32 = 5.0;

/// Picks up a tool if a part of the player touched its handle. It goes in the
/// player's hand if that's empty, and otherwise in the backpack.
pub fn touched(lua: &Lua, state: &Shared, part: Id, handle: Id) -> Result<()> {
    let found = {
        let s = state.borrow();
        s.player.as_ref().and_then(|player| {
            let tree = &s.tree;
            let tool = tree.parent(handle)?;
            let model = player::character(tree, player.id)?;
            let alive = tree.health(player::humanoid(tree, player.id)?) > 0.0;
            // Other characters keep what they're holding.
            let held = tree
                .parent(tool)
                .is_some_and(|p| tree.child_of_class(p, "Humanoid").is_some());
            let free = tree.class(tool) == "Tool"
                && tree.name(handle) == "Handle"
                && tree.is_descendant_of(tool, tree.workspace())
                && !held;
            if !free || !alive || player.hands_rest > 0.0 || tree.parent(part) != Some(model) {
                return None;
            }
            let empty = player.bin.is_none() && held_tools(tree, player.id).is_empty();
            let place = if empty {
                model
            } else {
                holder(tree, player.id)?
            };
            Some((tool, place))
        })
    };
    match found {
        Some((tool, place)) => script::set_parent(lua, state, tool, Some(place)),
        None => Ok(()),
    }
}

/// Drops the tool in the player's hand on the ground ahead of them.
pub fn drop_held(lua: &Lua, state: &Shared, physics: &Physics) -> Result<()> {
    let (tools, workspace, spot) = {
        let s = &mut *state.borrow_mut();
        let Some(player) = &mut s.player else {
            return Ok(());
        };
        let tree = &s.tree;
        let torso =
            player::character(tree, player.id).and_then(|model| tree.find_child(model, "Torso"));
        let Some(torso) = torso.and_then(|t| tree.part(t)) else {
            return Ok(());
        };
        let ahead = torso.rotation * Vec3::NEG_Z;
        let ahead = Vec3::new(ahead.x, 0.0, ahead.z).normalize_or_zero();
        let body = player::body(tree, player.id);
        // Not through a wall.
        let room = physics.clear_distance(torso.position, ahead, DROP_DISTANCE + 1.0, &body) - 1.0;
        let spot = torso.position + ahead * room.max(0.0);
        let tools: Vec<Id> = held_tools(tree, player.id)
            .into_iter()
            .filter(|&t| tree.flag(t, "CanBeDropped", true))
            .collect();
        if !tools.is_empty() {
            player.hands_rest = DROP_REST;
        }
        (tools, tree.workspace(), spot)
    };
    for tool in tools {
        script::set_parent(lua, state, tool, Some(workspace))?;
        drop_mouse(state, tool);
        let tree = &mut state.borrow_mut().tree;
        // Scripts may have put it somewhere else.
        if tree.parent(tool) != Some(workspace) {
            continue;
        }
        let handle = tree.find_child(tool, "Handle");
        let Some(from) = handle.and_then(|h| tree.part(h)).map(|p| p.position) else {
            continue;
        };
        for id in tree.descendants(tool) {
            if let Some(part) = tree.part_mut(id) {
                part.position += spot - from;
            }
        }
    }
    Ok(())
}

const GRIP: &str = "RightGrip";

/// Joins a tool's handle to the right hand.
fn grip(tree: &mut Tree, character: Option<Id>, tool: Id) -> Option<()> {
    let arm = tree.find_child(character?, "Right Arm")?;
    let handle = tree
        .find_child(tool, "Handle")
        .filter(|&h| tree.part(h).is_some())?;
    let hand = CFrame {
        position: Vec3::NEG_Y,
        rotation: Mat3::from_rotation_x(-std::f32::consts::FRAC_PI_2),
    };
    let held_at = tree.prop(tool, "Grip").cloned();
    let weld = tree.adopt("Weld", arm);
    tree.set_name(weld, GRIP.into());
    tree.set_prop(weld, "C0", Some(Prop::Value(Variant::CFrame(hand.into()))));
    tree.set_prop(weld, "C1", held_at);
    tree.set_prop(weld, "Part0", Some(Prop::Instance(arm)));
    tree.set_prop(weld, "Part1", Some(Prop::Instance(handle)));
    // The hand decides where it goes now.
    if let Some(part) = tree.part_mut(handle) {
        part.anchored = false;
    }
    Some(())
}

/// Points the mouse along a ray from the camera.
pub fn point(
    lua: &Lua,
    state: &Shared,
    physics: &Physics,
    (from, way): (Vec3, Vec3),
    cursor: Vec2,
) -> Result<()> {
    let (mice, moved) = {
        let s = &mut *state.borrow_mut();
        let screen = s.screen;
        let Some(player) = &mut s.player else {
            return Ok(());
        };
        let tree = &mut s.tree;
        let mut ignored = player::body(tree, player.id);
        ignored.extend(player.drag.map(|d| d.part));
        for &(_, mouse) in &player.mice {
            if let Some(&Prop::Instance(filter)) = tree.prop(mouse, "TargetFilter") {
                ignored.extend(tree.descendants(filter));
                ignored.insert(filter);
            }
        }
        let hit = physics.pick(from, way, REACH, &ignored);
        let spot = from + way * hit.map_or(REACH, |h| h.distance);
        player.target = hit.map(|h| (h.part, spot, h.normal));
        let surface = hit.and_then(|h| Some(side(tree.part(h.part)?.rotation, h.normal)));

        let look = Quat::from_rotation_arc(Vec3::NEG_Z, way);
        let frame = SavedFrame::from(CFrame::from_parts(spot, look));
        for &(_, mouse) in &player.mice {
            let mut set = |name, value| tree.set_prop(mouse, name, value);
            set("Hit", Some(Prop::Value(Variant::CFrame(frame))));
            set("Target", hit.map(|h| Prop::Instance(h.part)));
            set(
                "TargetSurface",
                surface.map(|s| Prop::Value(Enum::from_u32(s).into())),
            );
            set("ViewSizeX", Some(Prop::Value((screen.x as i32).into())));
            set("ViewSizeY", Some(Prop::Value((screen.y as i32).into())));
            set("X", Some(Prop::Value((cursor.x as i32).into())));
            set("Y", Some(Prop::Value((cursor.y as i32).into())));
        }
        if let Some(humanoid) = player::humanoid(tree, player.id) {
            let spot = SavedVector::new(spot.x, spot.y, spot.z);
            tree.set_prop(humanoid, "TargetPoint", Some(Prop::Value(spot.into())));
        }
        if let (Some(drag), Some(hit)) = (player.drag, hit) {
            slide(tree, drag, spot, hit.normal);
        }
        let moved = player.cursor != cursor;
        player.cursor = cursor;
        (player.mice.clone(), moved)
    };
    let event = if moved { Event::Move } else { Event::Idle };
    for (_, mouse) in mice {
        script::fire(lua, state, mouse, event, Arg::Value(Value::Nil))?;
    }
    Ok(())
}

/// Which side of a part faces this way, as a `NormalId`.
fn side(rotation: Quat, normal: Vec3) -> u32 {
    let n = rotation.inverse() * normal;
    let axis = n.abs().max_position();
    axis as u32 + if n[axis] < 0.0 { 3 } else { 0 }
}

/// The nearest rotation that lines a part up with the world.
fn straightened(rotation: Quat) -> Quat {
    let m = Mat3::from_quat(rotation);
    let snap = |v: Vec3| {
        let axis = v.abs().max_position();
        let mut out = Vec3::ZERO;
        out[axis] = v[axis].signum();
        out
    };
    let up = snap(m.y_axis);
    // What's left once it can't point up or down the same way.
    let across = snap(m.x_axis * (Vec3::ONE - up.abs()));
    Quat::from_mat3(&Mat3::from_cols(across, up, across.cross(up)))
}

/// Rests a dragged part on the surface at `spot`.
fn slide(tree: &mut Tree, drag: Drag, spot: Vec3, normal: Vec3) {
    let Some(part) = tree.part_mut(drag.part) else {
        return;
    };
    let half = player::extents(part);
    let mut place = spot + normal * half.dot(normal.abs());
    for axis in 0..3 {
        // Line up its edges, except where it touches the surface.
        if normal[axis].abs() < 0.9 {
            let edge = place[axis] - half[axis];
            place[axis] = (edge / GRID).round() * GRID + half[axis];
        }
    }
    part.position = place;
    part.velocity = Vec3::ZERO;
}

/// Presses or releases the left mouse button.
pub fn click(lua: &Lua, state: &Shared, down: bool, screen: Vec2) -> Result<()> {
    let (button, player) = {
        let s = state.borrow();
        let Some(player) = &s.player else {
            return Ok(());
        };
        (
            gui::button_at(&s.tree, player.id, screen, player.cursor),
            player.clone(),
        )
    };
    if button.is_none() && gui::is_chat(screen, player.cursor) {
        if down && let Some(player) = &mut state.borrow_mut().player {
            player.typing.get_or_insert_default();
        }
        return Ok(());
    }
    if button.is_none()
        && let Some(slot) = gui::slot_at(&player, screen, player.cursor)
    {
        return if down {
            select(lua, state, slot)
        } else {
            Ok(())
        };
    }
    let nothing = || Arg::Value(Value::Nil);
    if let Some(button) = button {
        let events: &[Event] = if down {
            &[Event::MouseButton1Down]
        } else {
            &[Event::MouseButton1Up, Event::MouseButton1Click]
        };
        for &event in events {
            script::fire(lua, state, button, event, nothing())?;
        }
        return Ok(());
    }
    let event = if down {
        Event::Button1Down
    } else {
        Event::Button1Up
    };
    for (_, mouse) in player.mice {
        script::fire(lua, state, mouse, event, nothing())?;
    }

    let (tools, detector) = {
        let tree = &state.borrow().tree;
        let mut tools = held_tools(tree, player.id);
        tools.retain(|&t| {
            tree.flag(t, "Enabled", true)
                && (!tree.flag(t, "RequiresHandle", true) || tree.find_child(t, "Handle").is_some())
        });
        let detector = player
            .target
            .and_then(|t| tree.child_of_class(t.0, "ClickDetector"));
        (tools, detector.filter(|_| down))
    };
    let event = if down {
        Event::Activated
    } else {
        Event::Deactivated
    };
    for tool in tools {
        script::fire(lua, state, tool, event, nothing())?;
    }
    if let Some(detector) = detector {
        script::fire(
            lua,
            state,
            detector,
            Event::MouseClick,
            Arg::Instance(player.id),
        )?;
    }
    build(lua, state, down)
}

/// Does what the classic building tools do.
fn build(lua: &Lua, state: &Shared, down: bool) -> Result<()> {
    let action = {
        let s = &mut *state.borrow_mut();
        let Some(player) = &mut s.player else {
            return Ok(());
        };
        if let Some(drag) = player.drag.take() {
            if let Some(part) = s.tree.part_mut(drag.part) {
                part.velocity = Vec3::ZERO;
            }
            joints::make(&mut s.tree, &[drag.part]);
            return Ok(());
        }
        let kind = player
            .bin
            .and_then(|bin| match s.tree.prop(bin, "BinType") {
                Some(Prop::Value(Variant::Enum(kind))) => Some(kind.to_u32()),
                _ => None,
            });
        let (Some((part, spot, normal)), true) = (player.target, down) else {
            return Ok(());
        };
        // Loose things can be moved about with empty hands, too.
        let empty = player.bin.is_none() && held_tools(&s.tree, player.id).is_empty();
        let loose = s.tree.part(part).is_some_and(|p| !p.anchored);
        let Some(kind) = kind.or((empty && loose).then_some(MOVE[0])) else {
            return Ok(());
        };
        // Locked parts are fixed, and so are other characters.
        let alive = s
            .tree
            .parent(part)
            .is_some_and(|m| s.tree.child_of_class(m, "Humanoid").is_some());
        if s.tree.flag(part, "Locked", false) || alive {
            return Ok(());
        }
        if MOVE.contains(&kind) {
            joints::break_all(&mut s.tree, &[part]);
            if let Some(part) = s.tree.part_mut(part) {
                part.rotation = straightened(part.rotation);
            }
            player.drag = Some(Drag { part });
            return Ok(());
        }
        (kind, part, spot, normal)
    };
    match action {
        (DELETE, part, ..) => script::set_parent(lua, state, part, None),
        (COPY, part, spot, normal) => {
            let (copy, parent) = {
                let tree = &mut state.borrow_mut().tree;
                let parent = tree.parent(part);
                let copy = tree.duplicate(part);
                slide(tree, Drag { part: copy }, spot, normal);
                (copy, parent)
            };
            script::set_parent(lua, state, copy, parent)?;
            joints::make(&mut state.borrow_mut().tree, &[copy]);
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Tells scripts about a key.
pub fn key(lua: &Lua, state: &Shared, key: &str, down: bool) -> Result<()> {
    let mice = {
        let s = &mut *state.borrow_mut();
        let Some(player) = &s.player else {
            return Ok(());
        };
        // Turn what's being dragged.
        let turn = match key {
            "r" => Some(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2)),
            "t" => Some(Quat::from_rotation_x(std::f32::consts::FRAC_PI_2)),
            _ => None,
        };
        if let (Some(drag), Some(turn), true) = (player.drag, turn, down)
            && let Some(part) = s.tree.part_mut(drag.part)
        {
            part.rotation = (turn * part.rotation).normalize();
        }
        player.mice.clone()
    };
    let event = if down { Event::KeyDown } else { Event::KeyUp };
    for (_, mouse) in mice {
        let key = Value::String(lua.create_string(key)?);
        script::fire(lua, state, mouse, event, Arg::Value(key))?;
    }
    Ok(())
}
