//! Making and breaking joints: brick surfaces that stick together, and the
//! standard ones that hold a character's body.

use std::collections::HashSet;

use glam::{Mat3, Vec3};
use rbx_dom_weak::types::{self, Variant};

use crate::cframe::CFrame;
use crate::reflect::Prop;
use crate::shapes::Shape;
use crate::tree::{Id, Part, Tree};

/// How far apart two faces can be and still count as touching.
const GAP: f32 = 0.05;

/// The name, first part and second part of each joint in a character.
const BODY: &[(&str, &str, &str)] = &[
    ("Neck", "Torso", "Head"),
    ("Left Shoulder", "Torso", "Left Arm"),
    ("Right Shoulder", "Torso", "Right Arm"),
    ("Left Hip", "Torso", "Left Leg"),
    ("Right Hip", "Torso", "Right Leg"),
];

/// Joins these parts to everything they touch, where the surfaces allow it.
pub fn make(tree: &mut Tree, ids: &[Id]) {
    let chosen: HashSet<Id> = ids.iter().copied().collect();
    // Characters are held together by their own joints instead.
    let mut parts: Vec<(Id, Part, f32)> = tree
        .workspace_parts()
        .into_iter()
        .filter(|&(id, _)| !in_character(tree, id))
        .map(|(id, p)| (id, p, reach(&p)))
        .collect();
    let joined: HashSet<(Id, Id)> = tree
        .joints()
        .into_iter()
        .flat_map(|j| [(j.part0, j.part1), (j.part1, j.part0)])
        .collect();
    // Sorted along X, so each part is only compared with nearby ones.
    parts.sort_by(|a, b| (a.1.position.x - a.2).total_cmp(&(b.1.position.x - b.2)));
    let mut found = Vec::new();
    for (i, (a, part_a, reach_a)) in parts.iter().enumerate() {
        let end = part_a.position.x + reach_a + GAP;
        for (b, part_b, reach_b) in &parts[i + 1..] {
            if part_b.position.x - reach_b > end {
                break;
            }
            let wanted = chosen.contains(a) || chosen.contains(b);
            if wanted
                && !(part_a.anchored && part_b.anchored)
                && !joined.contains(&(*a, *b))
                && sticks(tree, (*a, part_a), (*b, part_b))
            {
                found.push((*a, *b, part_a, part_b));
            }
        }
    }
    let home = tree.service("JointsService");
    let new: Vec<_> = found
        .into_iter()
        .map(|(a, b, pa, pb)| (a, b, between(pa, pb)))
        .collect();
    for (a, b, offset) in new {
        let joint = tree.adopt("Snap", home);
        tree.set_prop(joint, "Part0", Some(Prop::Instance(a)));
        tree.set_prop(joint, "Part1", Some(Prop::Instance(b)));
        tree.set_prop(joint, "C0", Some(Prop::Value(Variant::CFrame(offset))));
    }
}

/// Fills in a character's joints where the file left out what they connect.
pub fn complete_character(tree: &mut Tree, model: Id) {
    let Some(torso) = tree.find_child(model, "Torso") else {
        return;
    };
    for (name, first, second) in BODY {
        let Some(joint) = tree.find_child(torso, name) else {
            continue;
        };
        if !tree.is_joint(joint) {
            continue;
        }
        for (slot, part) in [("Part0", first), ("Part1", second)] {
            if !matches!(tree.prop(joint, slot), Some(Prop::Instance(_)))
                && let Some(part) = tree.find_child(model, part)
            {
                tree.set_prop(joint, slot, Some(Prop::Instance(part)));
            }
        }
    }
}

/// Removes every joint attached to these parts.
pub fn break_all(tree: &mut Tree, ids: &[Id]) {
    let chosen: HashSet<Id> = ids.iter().copied().collect();
    for joint in tree.joints() {
        if chosen.contains(&joint.part0) || chosen.contains(&joint.part1) {
            // Only fails for locked instances, which joints never are.
            let _ = tree.set_parent(joint.id, None);
        }
    }
}

/// The parts at and below an instance.
pub fn parts_of(tree: &Tree, id: Id) -> Vec<Id> {
    let mut all = tree.descendants(id);
    all.push(id);
    all.retain(|&id| tree.part(id).is_some());
    all
}

fn in_character(tree: &Tree, id: Id) -> bool {
    tree.parent(id)
        .is_some_and(|model| tree.child_of_class(model, "Humanoid").is_some())
}

/// The most a part can extend along any axis.
fn reach(part: &Part) -> f32 {
    part.size.length() / 2.0
}

fn between(a: &Part, b: &Part) -> types::CFrame {
    let turn = a.rotation.inverse();
    CFrame::from_parts(turn * (b.position - a.position), turn * b.rotation).into()
}

/// A wheel turned about its axle to line up with another part, if the two
/// can line up at all. Files save wheels however far they had turned.
fn upright(tree: &Tree, (id, wheel): (Id, &Part), other: &Part) -> Part {
    let mut out = *wheel;
    if !is_wheel(wheel) {
        return out;
    }
    // The axle goes through the side that turns.
    let Some(axis) = (0..6)
        .find(|&n| TURNING.contains(&side(tree, id, n)))
        .map(|n| n % 3)
        .or((wheel.shape == Shape::Cylinder).then_some(0))
    else {
        return out;
    };
    let axle = Mat3::from_quat(wheel.rotation).col(axis);
    let m = Mat3::from_quat(other.rotation);
    let sides = [m.x_axis, m.y_axis, m.z_axis];
    if let Some(along) = sides.iter().find(|s| s.dot(axle).abs() > 0.995)
        && let Some(up) = sides.iter().find(|s| s.dot(axle).abs() < 0.1)
    {
        let along = *along * along.dot(axle).signum();
        let mut turned = Mat3::ZERO;
        *turned.col_mut(axis) = along;
        *turned.col_mut((axis + 1) % 3) = *up;
        *turned.col_mut((axis + 2) % 3) = along.cross(*up);
        out.rotation = glam::Quat::from_mat3(&turned);
    }
    out
}

fn is_wheel(part: &Part) -> bool {
    matches!(part.shape, Shape::Cylinder | Shape::Ball)
}

/// Whether two parts touch face to face with surfaces that hold.
fn sticks(tree: &Tree, (a, part_a): (Id, &Part), (b, part_b): (Id, &Part)) -> bool {
    let straight_a = upright(tree, (a, part_a), part_b);
    let straight_b = upright(tree, (b, part_b), part_a);
    let (part_a, part_b) = (&straight_a, &straight_b);
    let turn = part_a.rotation.inverse();
    let offset = turn * (part_b.position - part_a.position);
    if offset.length() > reach(part_a) + reach(part_b) + GAP {
        return false;
    }
    // Only parts whose sides line up can touch along a whole face.
    let m = Mat3::from_quat(turn * part_b.rotation);
    let lined_up = m
        .to_cols_array()
        .iter()
        .all(|v| v.abs() < 0.01 || v.abs() > 0.99);
    if !lined_up {
        return false;
    }
    let half_a = part_a.size / 2.0;
    let half_b =
        Mat3::from_cols(m.x_axis.abs(), m.y_axis.abs(), m.z_axis.abs()) * part_b.size / 2.0;
    let gap = offset.abs() - half_a - half_b;
    (0..3).any(|axis| {
        let touching = gap[axis].abs() < GAP;
        let overlapping = (0..3).all(|other| other == axis || gap[other] < -GAP);
        if !touching || !overlapping {
            return false;
        }
        let mut direction = Vec3::ZERO;
        direction[axis] = offset[axis].signum();
        let face_b = m.transpose() * -direction;
        let (on_a, on_b) = (surface(tree, a, direction), surface(tree, b, face_b));
        // Wheels are held on, but don't turn. Hinges on anything else, such
        // as doors, would only get stuck.
        let wheel = |part: &Part, side| TURNING.contains(&side) && is_wheel(part);
        holds(on_a, on_b) || wheel(part_a, on_a) || wheel(part_b, on_b)
    })
}

const GLUE: u32 = 1;
const WELD: u32 = 2;
const STUDS: u32 = 3;
const INLET: u32 = 4;
const UNIVERSAL: u32 = 5;
/// Hinge, motor and stepping motor.
const TURNING: [u32; 3] = [6, 7, 8];

fn holds(a: u32, b: u32) -> bool {
    let sticky = |s| s == GLUE || s == WELD;
    let fits = |a, b| matches!((a, b), (STUDS, INLET | UNIVERSAL) | (INLET, UNIVERSAL));
    sticky(a) || sticky(b) || fits(a, b) || fits(b, a) || (a == UNIVERSAL && b == UNIVERSAL)
}

/// The sides of a part, in the order files number them, and what's usually on
/// each. Classic parts have studs on top and inlets underneath.
const SIDES: [(&str, u32); 6] = [
    ("RightSurface", 0),
    ("TopSurface", STUDS),
    ("BackSurface", 0),
    ("LeftSurface", 0),
    ("BottomSurface", INLET),
    ("FrontSurface", 0),
];

/// `surfaces` for a part where nothing has been changed.
pub const USUAL_SURFACES: u32 = (STUDS << 4) | (INLET << 16);

/// The kind of surface on the side facing `direction`.
fn surface(tree: &Tree, id: Id, direction: Vec3) -> u32 {
    let axis = direction.abs().max_position();
    side(tree, id, axis + if direction[axis] < 0.0 { 3 } else { 0 })
}

fn side(tree: &Tree, id: Id, number: usize) -> u32 {
    let (name, usual) = SIDES[number];
    match tree.prop(id, name) {
        Some(Prop::Value(Variant::Enum(e))) => e.to_u32(),
        _ => usual,
    }
}

/// The kind of surface on every side, four bits each, from the right.
pub fn surfaces(tree: &Tree, id: Id) -> u32 {
    (0..6).fold(0, |all, n| all | (side(tree, id, n).min(15) << (n * 4)))
}
