//! Moves unanchored parts, using rapier. The tree stays the source of truth:
//! changes made by scripts are copied in before each step and movement is
//! copied back out after it.
//!
//! Parts connected by joints form an assembly, which is one rigid body.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use glam::{Quat, Vec3};
use rapier3d::parry::query::ShapeCastOptions;
use rapier3d::prelude::*;

use crate::shapes::Shape;
use crate::tree::{Id, Joint, Part, Tree};

/// Studs per second squared.
const GRAVITY: f32 = 196.2;
/// Roughly how many studs make a metre, which tunes rapier's tolerances.
const STUDS_PER_METRE: f32 = 3.0;

/// How far below its feet a character still feels the ground.
const GROUND_SLACK: f32 = 0.3;
/// How deep feet go into the ground.
const FOOTING: f32 = 0.03;
/// How quickly a character rises or sinks to standing height.
const STANCE: f32 = 15.0;
/// Rising faster than this, a character has jumped.
const JUMPING: f32 = 30.0;

pub enum Touch {
    Started(Id, Id),
    Ended(Id, Id),
}

/// What a ray hit.
#[derive(Debug, Clone, Copy)]
pub struct Hit {
    pub part: Id,
    pub distance: f32,
    pub normal: Vec3,
}

struct Body {
    /// The root part of the assembly this belongs to.
    assembly: Id,
    collider: ColliderHandle,
    /// Where it sits within the assembly.
    offset: Pose,
    /// The part as physics last saw it, to notice changes made by scripts.
    seen: Part,
}

/// A joint seen from the root of its assembly.
#[derive(Clone, PartialEq)]
struct Link {
    joint: Joint,
    from: Id,
    to: Id,
}

struct Assembly {
    handle: RigidBodyHandle,
    /// The root comes first.
    members: Vec<Id>,
    /// Ordered so that `from` is always placed before `to`.
    links: Vec<Link>,
    /// Whether positions must be copied out even if it's at rest.
    moved: bool,
    upright: bool,
}

pub struct Physics {
    world: PhysicsWorld,
    bodies: HashMap<Id, Body>,
    assemblies: HashMap<Id, Assembly>,
    /// The current angle of each motor.
    angles: HashMap<Id, f32>,
    revision: Option<u64>,
    structure: Option<u64>,
    /// Bodies with forces on them from the last step.
    pushed: Vec<RigidBodyHandle>,
    /// Parts of living characters, and whether each is solid.
    living: HashMap<Id, bool>,
    /// Anchored parts with a velocity, which carry along what's on them.
    belts: HashMap<ColliderHandle, Vec3>,
    /// How fast moving bodies were going, one and two steps ago.
    speeds: HashMap<RigidBodyHandle, [Vec3; 2]>,
}

impl Default for Physics {
    fn default() -> Self {
        let mut world = PhysicsWorld {
            gravity: Vec3::new(0.0, -GRAVITY, 0.0),
            ..Default::default()
        };
        // Gravity is strong for the size of a part, so the default contacts
        // are too soft: stacks squash, and tall ones fall over.
        let settings = &mut world.integration_parameters;
        settings.length_unit = STUDS_PER_METRE;
        settings.contact_softness = SpringCoefficients::new(120.0, 10.0);
        settings.static_contact_softness = SpringCoefficients::new(240.0, 10.0);
        settings.num_solver_iterations = 12;
        Physics {
            world,
            bodies: HashMap::new(),
            assemblies: HashMap::new(),
            angles: HashMap::new(),
            revision: None,
            structure: None,
            pushed: Vec::new(),
            living: HashMap::new(),
            belts: HashMap::new(),
            speeds: HashMap::new(),
        }
    }
}

impl Physics {
    /// Whether anything is moving or has changed since the last step.
    pub fn is_active(&self, tree: &Tree) -> bool {
        if self.revision != Some(tree.revision()) {
            return true;
        }
        let mut awake = self.world.islands.active_bodies();
        awake.any(|h| self.world.bodies.get(h).is_some_and(|b| b.is_dynamic()))
    }

    /// Moves time forward by a short step and reports parts that started or
    /// stopped touching.
    pub fn step(&mut self, tree: &mut Tree, seconds: f32) -> Vec<Touch> {
        self.copy_in(tree);
        self.turn_motors(tree, seconds);
        self.push_movers(tree, seconds);
        self.world.integration_parameters.dt = seconds;
        let before = std::mem::take(&mut self.speeds);
        for (handle, rigid) in self.world.bodies.iter() {
            if rigid.is_dynamic() && !rigid.is_sleeping() {
                let now = rigid.linvel();
                let last = before.get(&handle).map_or(now, |b| b[0]);
                self.speeds.insert(handle, [now, last]);
            }
        }
        let (passed, stops) = self.look_ahead(seconds);
        for (handle, way) in stops {
            if let Some(rigid) = self.world.bodies.get_mut(handle) {
                rigid.set_translation(rigid.translation() + way, true);
            }
        }
        let events = Collector::default();
        // Things resting on a belt may have fallen asleep while it stood
        // still or while something blocked them.
        for &belt in self.belts.keys() {
            let pairs = self.world.narrow_phase.contact_pairs_with(belt);
            for collider in pairs.flat_map(|p| [p.collider1, p.collider2]) {
                let body = self.world.colliders.get(collider).and_then(|c| c.parent());
                if let Some(rigid) = body.and_then(|b| self.world.bodies.get_mut(b))
                    && rigid.is_dynamic()
                {
                    rigid.wake_up(true);
                }
            }
        }
        self.world.step_with_events(&Belts(&self.belts), &events);
        self.copy_out(tree);
        let events = events.0.into_inner().unwrap();
        let mut touches = Vec::new();
        for (a, b) in passed {
            // The engine notices some of these itself.
            let same = |t: &Touch| matches!(*t, Touch::Started(c, d) if (c, d) == (a, b) || (d, c) == (a, b));
            if !events.iter().any(same) {
                touches.extend([Touch::Started(a, b), Touch::Ended(a, b)]);
            }
        }
        touches.extend(events);
        touches
    }

    /// Looks along the way of fast parts for what they'd otherwise skip past
    /// between one step and the next. Returns the parts that aren't solid,
    /// such as legs, that each will go through, and how far to move bodies
    /// forward to meet something solid. The physics library only stops them
    /// at things that can't move.
    #[allow(clippy::type_complexity)]
    fn look_ahead(&self, seconds: f32) -> (Vec<(Id, Id)>, Vec<(RigidBodyHandle, Vec3)>) {
        /// How far to overlap, so that they count as touching.
        const OVERLAP: f32 = 0.02;
        const MOST: usize = 16;
        let (mut out, mut stops) = (Vec::new(), Vec::new());
        for assembly in self.assemblies.values() {
            let mut stop: Option<f32> = None;
            let Some(rigid) = self.world.bodies.get(assembly.handle) else {
                continue;
            };
            let way = rigid.linvel() * seconds;
            if !rigid.is_dynamic() || rigid.is_sleeping() || way.length() < 1.0 {
                continue;
            }
            for &id in &assembly.members {
                // Small steps can't skip anything.
                let Some(body) = self.bodies.get(&id) else {
                    continue;
                };
                if way.length() < body.seen.size.min_element() {
                    continue;
                }
                let Some(collider) = self.world.colliders.get(body.collider) else {
                    continue;
                };
                let found = RefCell::new(Vec::new());
                let fresh = |h: ColliderHandle, _: &Collider| !found.borrow().contains(&h);
                let filter = QueryFilter::default()
                    .exclude_rigid_body(assembly.handle)
                    .predicate(&fresh);
                let options = ShapeCastOptions {
                    max_time_of_impact: 1.0,
                    ..Default::default()
                };
                while found.borrow().len() < MOST {
                    let hit = self.world.cast_shape(
                        collider.position(),
                        way,
                        collider.shape(),
                        options,
                        filter,
                    );
                    let Some((handle, hit)) = hit else { break };
                    let Some(other) = self.world.colliders.get(handle) else {
                        break;
                    };
                    if !other.is_sensor() && !collider.is_sensor() {
                        let body = other.parent().and_then(|b| self.world.bodies.get(b));
                        if hit.time_of_impact > 0.0 && body.is_some_and(|b| b.is_dynamic()) {
                            let at = hit.time_of_impact;
                            stop = Some(stop.map_or(at, |s| s.min(at)));
                        }
                        break;
                    }
                    found.borrow_mut().push(handle);
                    // Already inside it, so that's not news.
                    if hit.time_of_impact > 0.0 {
                        out.push((id, Id(other.user_data as usize)));
                    }
                }
            }
            if let Some(at) = stop {
                let way = way * at + way.normalize() * OVERLAP;
                stops.push((assembly.handle, way));
            }
        }
        (out, stops)
    }

    /// How suddenly a part just changed speed, in studs per second. Zero for
    /// characters, and for anything that isn't solid or can't move.
    pub fn jolt(&self, id: Id) -> f32 {
        let Some(body) = self.bodies.get(&id) else {
            return 0.0;
        };
        if self.living.contains_key(&id) || !body.seen.can_collide {
            return 0.0;
        }
        let handle = self.assemblies.get(&body.assembly).map(|a| a.handle);
        let change = handle.and_then(|handle| {
            let now = self.world.bodies.get(handle)?.linvel();
            // The physics library starts slowing things just before they meet.
            Some(self.speeds.get(&handle)?[1].distance(now))
        });
        change.unwrap_or(0.0)
    }

    /// Whether this part stops others instead of letting them through.
    pub fn is_solid(&self, id: Id) -> bool {
        self.bodies.get(&id).is_some_and(|b| b.seen.can_collide)
    }

    /// Parts below this height.
    pub fn below(&self, height: f32) -> Vec<Id> {
        let bodies = self.bodies.iter();
        bodies
            .filter(|(_, b)| b.seen.position.y < height)
            .map(|(&id, _)| id)
            .collect()
    }

    /// Keeps the character with this torso upright, with its middle `height`
    /// above whatever is below, and moves it sideways at this velocity. A
    /// nonzero `jump` launches it, if it isn't in the air. It faces where
    /// it's going, unless `face` gives a yaw. Returns whether it's standing
    /// on something.
    pub fn walk(
        &mut self,
        torso: Id,
        height: f32,
        velocity: Vec3,
        jump: f32,
        face: Option<f32>,
    ) -> bool {
        let Some(body) = self.bodies.get(&torso) else {
            return false;
        };
        let Some(assembly) = self.assemblies.get_mut(&body.assembly) else {
            return false;
        };
        let Some(rigid) = self.world.bodies.get(assembly.handle) else {
            return false;
        };
        if !rigid.is_dynamic() {
            return false;
        }
        // Feet sink in a little, so that they touch what they stand on.
        let height = height - FOOTING;
        let offset = body.offset;
        let centre = *rigid.position() * offset;
        let mut now = rigid.linvel();
        let asleep = rigid.is_sleeping();

        // Feel for the ground under each corner of the torso.
        let half = body.seen.size / 2.0;
        // Other characters don't count, or crowds would climb up themselves.
        let is_ground = |_: ColliderHandle, collider: &Collider| {
            !self.living.contains_key(&Id(collider.user_data as usize))
        };
        let filter = QueryFilter::default()
            .exclude_sensors()
            .exclude_rigid_body(assembly.handle)
            .predicate(&is_ground);
        let query = self.world.query_pipeline_with_filter(filter);
        let reach = height + GROUND_SLACK;
        let feet = [
            (0.0, 0.0),
            (0.9, 0.9),
            (0.9, -0.9),
            (-0.9, 0.9),
            (-0.9, -0.9),
        ];
        let ground = feet
            .iter()
            .filter_map(|&(x, z)| {
                let from = centre * Vec3::new(half.x * x, 0.0, half.z * z);
                query.cast_ray(&Ray::new(from, -Vec3::Y), reach, true)
            })
            .reduce(|a, b| if b.1 < a.1 { b } else { a });
        let belt = ground.and_then(|(collider, _)| self.belts.get(&collider));
        let carried = belt.map_or(Vec3::ZERO, |v| v.with_y(0.0));
        let ground = ground.map(|(_, distance)| distance);
        // On the way up from a jump, the ground no longer matters.
        let ground = ground.filter(|_| now.y < JUMPING);

        let moving = velocity != Vec3::ZERO;
        let settled = ground.is_some_and(|d| (d - height).abs() < 0.02);
        let facing = if moving {
            velocity
        } else {
            centre.rotation * -Vec3::Z
        };
        let yaw = face.unwrap_or_else(|| (-facing.x).atan2(-facing.z));
        let turn = Quat::from_rotation_y(yaw);
        let turning = face.is_some() && centre.rotation.angle_between(turn) > 0.002;
        let still = !moving && carried == Vec3::ZERO;
        let settled = settled && still && !turning && jump == 0.0;
        if asleep && settled {
            return true;
        }
        // Turn about the torso rather than about the assembly's root.
        let pose = Pose::from_parts(centre.translation, turn) * offset.inverse();
        (now.x, now.z) = (velocity.x + carried.x, velocity.z + carried.z);
        if let Some(distance) = ground {
            now.y = if jump > 0.0 {
                jump
            } else {
                (height - distance) * STANCE
            };
        }

        let Some(rigid) = self.world.bodies.get_mut(assembly.handle) else {
            return false;
        };
        if !assembly.upright {
            assembly.upright = true;
            rigid.lock_rotations(true, true);
        }
        let held = if ground.is_some() && jump == 0.0 {
            0.0
        } else {
            1.0
        };
        if rigid.gravity_scale() != held {
            rigid.set_gravity_scale(held, true);
        }
        if settled {
            // Left alone, it falls asleep.
            if now.y.abs() > 0.01 || rigid.linvel().length() > 0.05 {
                rigid.set_linvel(Vec3::ZERO, false);
            }
            return true;
        }
        rigid.set_position(pose, true);
        rigid.set_linvel(now, true);
        ground.is_some() && jump == 0.0
    }

    /// Drives the vehicle this seat is part of, if it's on its wheels: at
    /// `speed` the way the seat faces, turning `turn` radians per second to
    /// the right.
    pub fn drive(&mut self, seat: Id, speed: f32, turn: f32, seconds: f32) {
        /// How quickly it speeds up and slows down.
        const PICKUP: f32 = 45.0;
        let Some(body) = self.bodies.get(&seat) else {
            return;
        };
        let Some(assembly) = self.assemblies.get(&body.assembly) else {
            return;
        };
        // The wheels don't turn, so they slide instead.
        for id in &assembly.members {
            let wheel = &self.bodies[id];
            if matches!(wheel.seen.shape, Shape::Cylinder | Shape::Ball)
                && let Some(collider) = self.world.colliders.get_mut(wheel.collider)
            {
                let (friction, rule) = grip(true);
                collider.set_friction(friction);
                collider.set_friction_combine_rule(rule);
            }
        }
        let Some(rigid) = self.world.bodies.get(assembly.handle) else {
            return;
        };
        let pose = *rigid.position() * body.offset;
        if !rigid.is_dynamic() || (pose.rotation * Vec3::Y).y < 0.4 {
            return;
        }
        let members = assembly.members.iter().map(|id| &self.bodies[id].seen);
        let bottom = members
            .filter(|p| p.can_collide)
            .map(|p| p.position.y - crate::player::extents(p).y)
            .fold(pose.translation.y, f32::min);
        let from = rigid.center_of_mass();
        let filter = QueryFilter::default()
            .exclude_sensors()
            .exclude_rigid_body(assembly.handle);
        let ray = Ray::new(from, -Vec3::Y);
        let reach = from.y - bottom + 1.5;
        if self.world.cast_ray(&ray, reach, true, filter).is_none() {
            return;
        }
        let ahead = (pose.rotation * -Vec3::Z).with_y(0.0).normalize_or_zero();
        let (now, spin) = (rigid.linvel(), rigid.angvel());
        let change = (ahead * speed - now.with_y(0.0)).clamp_length_max(PICKUP * seconds);
        if let Some(rigid) = self.world.bodies.get_mut(assembly.handle) {
            rigid.set_linvel(now + change, true);
            rigid.set_angvel(spin.with_y(-turn), true);
        }
    }

    /// How far a ray gets before hitting something solid, visible and fixed.
    pub fn clear_distance(&self, from: Vec3, way: Vec3, most: f32, ignored: &HashSet<Id>) -> f32 {
        let blocks = |_: ColliderHandle, collider: &Collider| {
            let id = Id(collider.user_data as usize);
            let see_through = self
                .bodies
                .get(&id)
                .is_some_and(|b| b.seen.transparency > 0.5);
            // Loose things, such as the pieces of someone who died, would
            // make the camera jump about.
            let loose = self.bodies.get(&id).is_some_and(|b| !b.seen.anchored);
            !loose && !see_through && !ignored.contains(&id)
        };
        let filter = QueryFilter::default().exclude_sensors().predicate(&blocks);
        let hit = self
            .world
            .cast_ray(&Ray::new(from, way), most, true, filter);
        hit.map_or(most, |(_, distance)| distance)
    }

    fn copy_in(&mut self, tree: &Tree) {
        if self.revision == Some(tree.revision()) {
            return;
        }
        self.revision = Some(tree.revision());
        let parts = tree.workspace_parts();
        if self.structure != Some(tree.structure()) {
            self.structure = Some(tree.structure());
            self.living = tree.living_bodies();
            self.regroup(tree, &parts);
            self.refresh_living();
        }
        for (id, part) in parts {
            if let Some(seen) = self.bodies.get(&id).map(|b| b.seen)
                && seen != part
            {
                self.update(id, seen, part);
            }
        }
        self.belts.clear();
        for body in self.bodies.values() {
            if body.seen.anchored && body.seen.velocity != Vec3::ZERO {
                self.belts.insert(body.collider, body.seen.velocity);
            }
        }
    }

    /// Brings colliders up to date with who's alive.
    fn refresh_living(&mut self) {
        for (id, body) in &self.bodies {
            let alive = self.living.get(id).copied();
            let Some(collider) = self.world.colliders.get_mut(body.collider) else {
                continue;
            };
            let sensor = !alive.unwrap_or(body.seen.can_collide);
            if collider.is_sensor() != sensor {
                collider.set_sensor(sensor);
            }
            // Walking sets the speed directly, so friction would only slow
            // it down and make characters stick to walls.
            let (friction, rule) = grip(alive.is_some());
            if collider.friction() != friction {
                collider.set_friction(friction);
                collider.set_friction_combine_rule(rule);
            }
        }
    }

    /// Works out which parts are joined, rebuilding only what changed.
    fn regroup(&mut self, tree: &Tree, parts: &[(Id, Part)]) {
        let by_id: HashMap<Id, Part> = parts.iter().copied().collect();
        let mut joints: HashMap<Id, Vec<Joint>> = HashMap::new();
        for joint in tree.joints() {
            let (Some(a), Some(b)) = (by_id.get(&joint.part0), by_id.get(&joint.part1)) else {
                continue;
            };
            // Two anchored parts stay where they are regardless.
            if joint.part0 != joint.part1 && !(a.anchored && b.anchored) {
                joints.entry(joint.part0).or_default().push(joint.clone());
                joints.entry(joint.part1).or_default().push(joint);
            }
        }

        let mut grouped = HashSet::new();
        let mut groups: Vec<(Vec<Id>, Vec<Link>)> = Vec::new();
        for &(id, _) in parts {
            if grouped.contains(&id) {
                continue;
            }
            let (all, _) = connected(id, &joints);
            // An anchored part holds everything else; otherwise the biggest.
            let weight = |id: &Id| {
                let part = &by_id[id];
                if part.anchored {
                    f32::INFINITY
                } else {
                    part.size.element_product()
                }
            };
            let root = all.iter().copied().reduce(|best, id| {
                if weight(&id) > weight(&best) {
                    id
                } else {
                    best
                }
            });
            let group = connected(root.unwrap_or(id), &joints);
            grouped.extend(group.0.iter().copied());
            groups.push(group);
        }

        let changed: Vec<_> = groups
            .iter()
            .filter(|(members, links)| {
                let old = self.assemblies.get(&members[0]);
                old.is_none_or(|old| old.members != *members || old.links != *links)
            })
            .collect();
        let keep: HashSet<Id> = groups.iter().map(|(members, _)| members[0]).collect();
        let rebuild: HashSet<Id> = changed.iter().map(|(members, _)| members[0]).collect();
        let stale = |root: &Id| !keep.contains(root) || rebuild.contains(root);
        let stale: Vec<Id> = self.assemblies.keys().copied().filter(stale).collect();
        for root in stale {
            self.remove(root);
        }
        for (members, links) in changed {
            self.insert(members, links, &by_id);
        }
    }

    fn insert(&mut self, members: &[Id], links: &[Link], parts: &HashMap<Id, Part>) {
        let root = members[0];
        let base = pose(&parts[&root]);
        let anchored = members.iter().any(|id| parts[id].anchored);
        let kind = if anchored {
            RigidBodyType::Fixed
        } else {
            RigidBodyType::Dynamic
        };
        let body = RigidBodyBuilder::new(kind)
            .pose(base)
            .linvel(parts[&root].velocity)
            // Stops fast parts from passing through thin ones.
            .ccd_enabled(true);
        let handle = self.world.bodies.insert(body);

        let mut offsets = HashMap::from([(root, Pose::IDENTITY)]);
        for link in links {
            let part = &parts[&link.to];
            let offset = if part.anchored {
                // Anchored parts don't move to suit a joint.
                base.inverse() * pose(part)
            } else {
                offsets[&link.from] * across(link, self.angles.get(&link.joint.id))
            };
            offsets.insert(link.to, offset);
        }
        for &id in members {
            let (part, offset) = (parts[&id], offsets[&id]);
            let collider = ColliderBuilder::new(solid(&part))
                .position(offset)
                .sensor(!part.can_collide)
                .friction(grip(false).0)
                .active_events(ActiveEvents::COLLISION_EVENTS)
                .active_hooks(ActiveHooks::MODIFY_SOLVER_CONTACTS)
                .user_data(id.0 as u128);
            let world = &mut self.world;
            let collider = world
                .colliders
                .insert_with_parent(collider, handle, &mut world.bodies);
            self.bodies.insert(
                id,
                Body {
                    assembly: root,
                    collider,
                    offset,
                    seen: part,
                },
            );
        }
        let assembly = Assembly {
            handle,
            members: members.to_vec(),
            links: links.to_vec(),
            moved: members.len() > 1,
            upright: false,
        };
        self.assemblies.insert(root, assembly);
    }

    fn remove(&mut self, root: Id) {
        let Some(assembly) = self.assemblies.remove(&root) else {
            return;
        };
        for id in assembly.members {
            // It may already belong to a newer assembly.
            if self.bodies.get(&id).is_some_and(|b| b.assembly == root)
                && let Some(body) = self.bodies.remove(&id)
            {
                self.wake_neighbours(body.collider);
            }
        }
        let w = &mut self.world;
        w.bodies.remove(
            assembly.handle,
            &mut w.islands,
            &mut w.colliders,
            &mut w.impulse_joints,
            &mut w.multibody_joints,
            &mut w.soft_bodies,
            true,
        );
    }

    fn update(&mut self, id: Id, old: Part, new: Part) {
        let Some(body) = self.bodies.get_mut(&id) else {
            return;
        };
        body.seen = new;
        let (root, collider, offset) = (body.assembly, body.collider, body.offset);
        // Repainting a part shouldn't disturb a pile of sleeping ones.
        let repainted = Part {
            color: old.color,
            brick_color: old.brick_color,
            transparency: old.transparency,
            ..new
        };
        if repainted == old {
            return;
        }
        self.wake_neighbours(collider);
        let Some(assembly) = self.assemblies.get_mut(&root) else {
            return;
        };
        if let Some(rigid) = self.world.bodies.get_mut(assembly.handle) {
            if new.anchored != old.anchored {
                let anchored = assembly
                    .members
                    .iter()
                    .any(|id| self.bodies[id].seen.anchored);
                let kind = if anchored {
                    RigidBodyType::Fixed
                } else {
                    RigidBodyType::Dynamic
                };
                rigid.set_body_type(kind, true);
            }
            if new.position != old.position || new.rotation != old.rotation {
                // Moving one part brings everything joined to it along. When
                // a script moves several, the rest are often in place already.
                let (wanted, now) = (pose(&new), *rigid.position() * offset);
                let near = wanted.translation.distance(now.translation) < 1e-3
                    && wanted.rotation.dot(now.rotation).abs() > 0.999_999;
                if !near || assembly.members.len() == 1 {
                    rigid.set_position(wanted * offset.inverse(), true);
                    assembly.moved = true;
                }
            }
            if new.velocity != old.velocity {
                rigid.set_linvel(new.velocity, true);
            }
            rigid.wake_up(true);
        }
        if let Some(collider) = self.world.colliders.get_mut(collider) {
            if new.size != old.size || new.shape != old.shape {
                collider.set_shape(solid(&new));
            }
            if new.can_collide != old.can_collide {
                collider.set_sensor(!self.living.get(&id).copied().unwrap_or(new.can_collide));
            }
        }
    }

    /// Turns motors towards their `DesiredAngle`.
    fn turn_motors(&mut self, tree: &Tree, seconds: f32) {
        for assembly in self.assemblies.values_mut() {
            let mut turned = false;
            for link in assembly.links.iter().filter(|l| l.joint.is_motor) {
                let angle = self.angles.entry(link.joint.id).or_default();
                let wanted = tree.number(link.joint.id, "DesiredAngle");
                // The limit is in radians per sixtieth of a second.
                let most = tree.number(link.joint.id, "MaxVelocity").abs() * seconds * 60.0;
                let change = (wanted - *angle).clamp(-most, most);
                if change.abs() > 1e-5 {
                    *angle += change;
                    turned = true;
                }
            }
            if !turned {
                continue;
            }
            for link in &assembly.links {
                let from = self.bodies[&link.from].offset;
                let Some(body) = self.bodies.get_mut(&link.to) else {
                    continue;
                };
                if body.seen.anchored {
                    continue;
                }
                body.offset = from * across(link, self.angles.get(&link.joint.id));
                if let Some(collider) = self.world.colliders.get_mut(body.collider) {
                    collider.set_position_wrt_parent(body.offset);
                }
            }
            assembly.moved = true;
        }
    }

    /// Applies `BodyForce` and `BodyVelocity`.
    fn push_movers(&mut self, tree: &Tree, seconds: f32) {
        let live: Vec<(Id, Id)> = tree.movers().collect();
        for handle in self.pushed.drain(..) {
            if let Some(rigid) = self.world.bodies.get_mut(handle) {
                rigid.reset_forces(false);
            }
        }
        for (id, part) in live {
            let Some(body) = self.bodies.get(&part) else {
                continue;
            };
            let Some(assembly) = self.assemblies.get(&body.assembly) else {
                continue;
            };
            let Some(rigid) = self.world.bodies.get_mut(assembly.handle) else {
                continue;
            };
            // Scripts expect a part's mass to be its volume.
            let mass: f32 = assembly
                .members
                .iter()
                .map(|m| self.bodies[m].seen.size.element_product())
                .sum();
            if !rigid.is_dynamic() || mass <= 0.0 {
                continue;
            }
            // Spread over the step, the same way gravity is.
            let mut push = Vec3::ZERO;
            if tree.class(id) == "BodyForce" {
                push = tree.vector(id, "Force").unwrap_or(Vec3::ZERO) / mass;
            } else {
                let most = tree
                    .vector(id, "MaxForce")
                    .unwrap_or(Vec3::splat(4000.0))
                    .abs()
                    / mass;
                let now = rigid.linvel();
                let away = tree.vector(id, "Velocity").unwrap_or(Vec3::Y * 2.0) - now;
                let pull = (away * tree.number(id, "P").abs() / mass).clamp(-most, most) * seconds;
                // Never past the speed it's aiming for.
                rigid.set_linvel(now + pull.clamp(-away.abs(), away.abs()), true);
                push.y = most.y.min(GRAVITY * rigid.gravity_scale());
            }
            rigid.add_force(push * rigid.mass(), true);
            self.pushed.push(assembly.handle);
        }
    }

    /// The first part a ray hits, whether solid or not.
    pub fn pick(&self, from: Vec3, way: Vec3, most: f32, ignored: &HashSet<Id>) -> Option<Hit> {
        // Whatever the ray starts inside doesn't count.
        let wanted = |_: ColliderHandle, collider: &Collider| {
            !ignored.contains(&Id(collider.user_data as usize))
                && !collider.shape().contains_point(collider.position(), from)
        };
        let filter = QueryFilter::default().predicate(&wanted);
        let ray = Ray::new(from, way);
        let (collider, hit) = self
            .world
            .cast_ray_and_get_normal(&ray, most, true, filter)?;
        let part = Id(self.world.colliders.get(collider)?.user_data as usize);
        Some(Hit {
            part,
            distance: hit.time_of_impact,
            normal: hit.normal,
        })
    }

    /// Wakes whatever rests on a part that's about to change, so it can fall.
    fn wake_neighbours(&mut self, collider: ColliderHandle) {
        let w = &mut self.world;
        for pair in w.narrow_phase.contact_pairs_with(collider) {
            for other in [pair.collider1, pair.collider2] {
                let parent = w.colliders.get(other).and_then(|c| c.parent());
                if let Some(body) = parent.and_then(|h| w.bodies.get_mut(h)) {
                    body.wake_up(true);
                }
            }
        }
    }

    fn copy_out(&mut self, tree: &mut Tree) {
        for assembly in self.assemblies.values_mut() {
            let Some(rigid) = self.world.bodies.get(assembly.handle) else {
                continue;
            };
            let moving = rigid.is_dynamic() && !rigid.is_sleeping();
            if !moving && !assembly.moved {
                continue;
            }
            assembly.moved = false;
            for id in &assembly.members {
                let Some(body) = self.bodies.get_mut(id) else {
                    continue;
                };
                let pose = *rigid.position() * body.offset;
                body.seen.position = pose.translation;
                body.seen.rotation = pose.rotation;
                if rigid.is_dynamic() {
                    body.seen.velocity = rigid.linvel();
                }
                tree.move_part(*id, &body.seen);
            }
        }
    }
}

/// Everything joined to `start`, directly or through other parts.
fn connected(start: Id, joints: &HashMap<Id, Vec<Joint>>) -> (Vec<Id>, Vec<Link>) {
    let (mut members, mut links) = (vec![start], Vec::new());
    let mut seen = HashSet::from([start]);
    let mut next = 0;
    while let Some(&from) = members.get(next) {
        next += 1;
        for joint in joints.get(&from).into_iter().flatten() {
            let to = if joint.part0 == from {
                joint.part1
            } else {
                joint.part0
            };
            if seen.insert(to) {
                members.push(to);
                links.push(Link {
                    joint: joint.clone(),
                    from,
                    to,
                });
            }
        }
    }
    (members, links)
}

/// The step from one part of a joint to the other.
fn across(link: &Link, angle: Option<&f32>) -> Pose {
    let joint = &link.joint;
    let place = |(position, rotation)| Pose::from_parts(position, rotation);
    let turn = Quat::from_rotation_z(angle.copied().unwrap_or(0.0));
    let forward = place(joint.c0) * Pose::from_parts(Vec3::ZERO, turn) * place(joint.c1).inverse();
    if link.from == joint.part0 {
        forward
    } else {
        forward.inverse()
    }
}

fn solid(part: &Part) -> SharedShape {
    let half = part.size / 2.0;
    match part.shape {
        Shape::Ball => SharedShape::ball(half.min_element()),
        Shape::Cylinder => {
            // Rapier's cylinders stand up.
            let lying = Pose::from_rotation(Quat::from_rotation_z(std::f32::consts::FRAC_PI_2));
            let round = SharedShape::cylinder(half.x, half.y.min(half.z));
            SharedShape::compound(vec![(lying, round)])
        }
        Shape::Wedge => {
            let corners = [(-1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)];
            let points: Vec<Vec3> = [-1.0, 1.0]
                .into_iter()
                .flat_map(|x| corners.map(|(y, z)| Vec3::new(x, y, z) * half))
                .collect();
            SharedShape::convex_hull(&points)
                .unwrap_or_else(|| SharedShape::cuboid(half.x, half.y, half.z))
        }
        _ => SharedShape::cuboid(half.x, half.y, half.z),
    }
}

fn grip(alive: bool) -> (f32, CoefficientCombineRule) {
    if alive {
        (0.0, CoefficientCombineRule::Min)
    } else {
        (0.6, CoefficientCombineRule::Average)
    }
}

fn pose(part: &Part) -> Pose {
    Pose::from_parts(part.position, part.rotation)
}

/// Whether this is something sliding over where two level parts meet, which
/// would otherwise catch on the side of the second one.
fn over_seam(context: &ContactModificationContext) -> bool {
    /// The highest step that doesn't count.
    const STEP: f32 = 0.06;
    let ModifiableContacts::Rigid(manifold) = &context.contacts else {
        return false;
    };
    if manifold.normal.y.abs() > 0.5 {
        return false;
    }
    let fixed = |body: Option<RigidBodyHandle>| {
        body.and_then(|b| context.bodies.get(b))
            .is_none_or(|b| !b.is_dynamic())
    };
    let (ground, mover) = match (fixed(context.rigid_body1), fixed(context.rigid_body2)) {
        (true, false) => (context.collider1, context.collider2),
        (false, true) => (context.collider2, context.collider1),
        _ => return false,
    };
    let bounds = |c| context.colliders.get(c).map(|c| c.compute_aabb());
    let (Some(ground), Some(mover)) = (bounds(ground), bounds(mover)) else {
        return false;
    };
    ground.maxs.y - mover.mins.y < STEP
}

struct Belts<'a>(&'a HashMap<ColliderHandle, Vec3>);

impl PhysicsHooks for Belts<'_> {
    fn modify_solver_contacts(&self, context: &mut ContactModificationContext) {
        if over_seam(context)
            && let ModifiableContacts::Rigid(manifold) = &mut context.contacts
        {
            manifold.solver_contacts.clear();
            return;
        }
        let speed = |c| self.0.get(c).copied().unwrap_or(Vec3::ZERO);
        let push = speed(&context.collider1) - speed(&context.collider2);
        if push != Vec3::ZERO
            && let ModifiableContacts::Rigid(manifold) = &mut context.contacts
        {
            for contact in manifold.solver_contacts.iter_mut() {
                contact.tangent_velocity = push;
            }
        }
    }
}

#[derive(Default)]
struct Collector(Mutex<Vec<Touch>>);

impl EventHandler for Collector {
    fn handle_collision_event(
        &self,
        _: &RigidBodySet,
        colliders: &ColliderSet,
        event: CollisionEvent,
        _: Option<&ContactPair>,
    ) {
        let id = |h| colliders.get(h).map(|c| Id(c.user_data as usize));
        // A removed collider can no longer be looked up, and its part has
        // left the world, so there's nobody to tell.
        let (Some(a), Some(b)) = (id(event.collider1()), id(event.collider2())) else {
            return;
        };
        let touch = if event.started() {
            Touch::Started(a, b)
        } else {
            Touch::Ended(a, b)
        };
        self.0.lock().unwrap().push(touch);
    }

    fn handle_contact_force_event(
        &self,
        _: Real,
        _: &RigidBodySet,
        _: &ColliderSet,
        _: &ContactPair,
        _: Real,
    ) {
    }

    fn handle_soft_body_tear_event(&self, _: &SoftBodySet, _: &SoftBodyTearEvent) {}
}
