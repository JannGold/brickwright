//! Sitting down, getting up, and driving.

use glam::Vec3;
use rbx_dom_weak::types::Variant;

use crate::cframe::CFrame;
use crate::player::{self, Player};
use crate::reflect::Prop;
use crate::tree::{Id, Tree};

/// From the middle of a seat up to the middle of whoever sits in it.
const SITTING: f32 = 2.0;
/// Seconds after getting up before sitting down again.
const REST: f32 = 3.0;

/// Where the player sits, and what holds them there.
#[derive(Debug, Clone, Copy)]
pub struct Seated {
    pub seat: Id,
    weld: Id,
}

/// Sits the player down if a part of them touched a free seat.
pub fn touched(tree: &mut Tree, player: &mut Player, part: Id, seat: Id) {
    if player.seat.is_some()
        || player.seat_rest > 0.0
        || !matches!(tree.class(seat), "Seat" | "VehicleSeat")
        || tree.flag(seat, "Disabled", false)
        || tree.find_child(seat, WELD).is_some()
    {
        return;
    }
    let Some(model) = player::character(tree, player.id) else {
        return;
    };
    let alive = player::humanoid(tree, player.id).filter(|&h| tree.health(h) > 0.0);
    let torso = tree.find_child(model, "Torso");
    let (Some(humanoid), Some(torso)) = (alive, torso) else {
        return;
    };
    if tree.parent(part) != Some(model) {
        return;
    }
    let weld = tree.adopt("Weld", seat);
    tree.set_name(weld, WELD.into());
    let up = CFrame {
        position: Vec3::Y * SITTING,
        ..CFrame::from_parts(Vec3::ZERO, glam::Quat::IDENTITY)
    };
    tree.set_prop(weld, "C0", Some(Prop::Value(Variant::CFrame(up.into()))));
    tree.set_prop(weld, "Part0", Some(Prop::Instance(seat)));
    tree.set_prop(weld, "Part1", Some(Prop::Instance(torso)));
    tree.set_prop(humanoid, "Sit", Some(Prop::Value(true.into())));
    tree.walks.remove(&humanoid);
    player.seat = Some(Seated { seat, weld });
}

const WELD: &str = "SeatWeld";

/// Gets the player out of their seat, upwards if they're still alive.
pub fn leave(tree: &mut Tree, player: &mut Player) {
    let Some(seated) = player.seat.take() else {
        return;
    };
    player.seat_rest = REST;
    // Only fails for locked instances, which joints never are.
    let _ = tree.set_parent(seated.weld, None);
    let speed = tree.part(seated.seat).map_or(Vec3::ZERO, |p| p.velocity);
    let Some(humanoid) = player::humanoid(tree, player.id) else {
        return;
    };
    tree.set_prop(humanoid, "Sit", None);
    let model = tree.parent(humanoid);
    let torso = model.and_then(|m| tree.find_child(m, "Torso"));
    if tree.health(humanoid) > 0.0
        && let Some(torso) = torso
    {
        let up = Vec3::Y * 2.0;
        for id in tree.descendants(model.unwrap_or(torso)) {
            if let Some(part) = tree.part_mut(id) {
                part.position += up;
                part.velocity = speed + Vec3::Y * 25.0;
            }
        }
    }
}

/// Notices a seat that's been taken away, and counts down the rest.
pub fn step(tree: &mut Tree, player: &mut Player, seconds: f32) {
    player.seat_rest -= seconds;
    player.hands_rest -= seconds;
    if let Some(seated) = player.seat {
        let live = tree.is_descendant_of(seated.seat, tree.workspace())
            && tree.parent(seated.weld) == Some(seated.seat);
        if !live {
            leave(tree, player);
        }
    }
}
