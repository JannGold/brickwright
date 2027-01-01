//! The instance tree. Plain Rust: it knows nothing about Lua or events.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::sync::Mutex;

use glam::{Quat, Vec3};
use rbx_dom_weak::types::{self, Variant};

use crate::brick_color::BrickColor;
use crate::cframe::CFrame;
use crate::player;
use crate::reflect::{self, Prop};
use crate::shapes::Shape;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Id(pub(crate) usize);

struct Class {
    name: &'static str,
    base: Option<&'static str>,
    creatable: bool,
}

const fn class(name: &'static str, base: Option<&'static str>, creatable: bool) -> Class {
    Class {
        name,
        base,
        creatable,
    }
}

/// Every class the engine knows. Add new ones here.
const CLASSES: &[Class] = &[
    class("Instance", None, false),
    class("DataModel", Some("Instance"), false),
    class("Model", Some("Instance"), true),
    class("Workspace", Some("Model"), false),
    class("BasePart", Some("Instance"), false),
    class("Part", Some("BasePart"), true),
    // Drawn and simulated as plain blocks for now.
    class("WedgePart", Some("BasePart"), true),
    class("CornerWedgePart", Some("BasePart"), true),
    class("TrussPart", Some("BasePart"), true),
    class("SpawnLocation", Some("Part"), true),
    class("Seat", Some("Part"), true),
    class("VehicleSeat", Some("BasePart"), true),
    class("MeshPart", Some("BasePart"), false),
    class("UnionOperation", Some("BasePart"), false),
    class("Script", Some("Instance"), true),
    class("LocalScript", Some("Script"), true),
    class("ModuleScript", Some("Instance"), true),
    class("Configuration", Some("Instance"), true),
    class("Folder", Some("Instance"), true),
    class("Players", Some("Instance"), false),
    class("Lighting", Some("Instance"), false),
    class("ReplicatedStorage", Some("Instance"), false),
    class("ServerScriptService", Some("Instance"), false),
    class("ServerStorage", Some("Instance"), false),
    class("StarterGui", Some("Instance"), false),
    class("StarterPack", Some("Instance"), false),
];

/// Created with every world, next to the workspace.
const SERVICES: &[&str] = &[
    "Players",
    "Lighting",
    "ReplicatedStorage",
    "ServerScriptService",
    "ServerStorage",
    "StarterGui",
    "StarterPack",
];

/// Parts can't be thinner than this.
pub const MIN_SIZE: f32 = 0.05;

/// Class names that aren't in `CLASSES`, seen in loaded files. Each is kept
/// once for the life of the program.
static FOREIGN: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);

fn intern(name: &str) -> &'static str {
    if let Some(class) = find_class(name) {
        return class.name;
    }
    let mut foreign = FOREIGN.lock().unwrap();
    let names = foreign.get_or_insert_default();
    if let Some(&known) = names.get(name) {
        return known;
    }
    let leaked: &'static str = Box::leak(name.into());
    names.insert(leaked);
    leaked
}

/// The code inside a `Script`, `LocalScript` or `ModuleScript`.
#[derive(Debug, Clone, Default)]
pub struct Script {
    pub source: String,
    pub disabled: bool,
}

fn find_class(name: &str) -> Option<&'static Class> {
    CLASSES.iter().find(|c| c.name == name)
}

/// The properties of a `BasePart`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Part {
    /// The centre.
    pub position: Vec3,
    pub rotation: Quat,
    pub size: Vec3,
    /// Red, green and blue from 0 to 1.
    pub color: Vec3,
    /// The palette entry for `color`, or the closest one.
    pub brick_color: BrickColor,
    /// From 0, solid, to 1, invisible.
    pub transparency: f32,
    /// Anchored parts never move by themselves.
    pub anchored: bool,
    /// Other parts pass through when this is off.
    pub can_collide: bool,
    pub velocity: Vec3,
    pub shape: Shape,
}

impl Part {
    pub fn set_color(&mut self, color: Vec3) {
        self.color = color.clamp(Vec3::ZERO, Vec3::ONE);
        self.brick_color = BrickColor::nearest(self.color);
    }

    pub fn set_brick_color(&mut self, color: BrickColor) {
        self.brick_color = color;
        self.color = color.color();
    }

    /// NaN counts as solid.
    #[allow(clippy::manual_clamp)] // clamp would keep NaN
    pub fn set_transparency(&mut self, transparency: f32) {
        self.transparency = transparency.max(0.0).min(1.0);
    }
}

impl Default for Part {
    fn default() -> Self {
        Part {
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            size: Vec3::new(4.0, 1.0, 2.0),
            color: BrickColor::default().color(),
            brick_color: BrickColor::default(),
            transparency: 0.0,
            anchored: false,
            can_collide: true,
            velocity: Vec3::ZERO,
            shape: Shape::Block,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum TreeError {
    NotCreatable(String),
    ParentLocked(String),
    Cycle { child: String, parent: String },
}

impl fmt::Display for TreeError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::NotCreatable(c) => write!(f, "cannot create an instance of class \"{c}\""),
            Self::ParentLocked(n) => write!(f, "the Parent of {n} is locked"),
            Self::Cycle { child, parent } => {
                write!(
                    f,
                    "cannot parent {child} to {parent}: that would make a loop"
                )
            }
        }
    }
}

impl std::error::Error for TreeError {}

/// A joint holds two parts together so that
/// `part0 * c0 == part1 * c1`.
#[derive(Debug, Clone, PartialEq)]
pub struct Joint {
    pub id: Id,
    pub part0: Id,
    pub part1: Id,
    pub c0: (Vec3, Quat),
    pub c1: (Vec3, Quat),
    pub is_motor: bool,
}

/// A part as it's drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub part: Part,
    pub face: bool,
    /// The kind of surface on each side, four bits each.
    pub surfaces: u32,
    /// What it's made of, and then which edges to draw lines along.
    pub finish: u32,
}

/// Stands for a `CylinderMesh`, which has no number of its own.
const PILLAR: u32 = 100;

/// The number of plastic, which parts are made of unless they say otherwise.
const PLASTIC: u32 = 256;

/// What the shader calls a material, given its number in the file format.
/// Zero is smooth.
fn finish(material: u32) -> u32 {
    match material {
        512 | 528 => 1,
        800 => 2,
        816 => 3,
        1040 => 4,
        1056 => 5,
        1072 | 1088 => 6,
        1280 => 7,
        1536 => 8,
        784 => 9,
        848 => 10,
        864 | 880 => 11,
        1296 => 12,
        832 => 13,
        1312 => 14,
        _ => 0,
    }
}

/// Adds thin blocks along every edge of a part.
fn outline(part: &Part, looks: &mut Vec<Look>) {
    const WIDTH: f32 = 0.08;
    for axis in 0..3 {
        for corner in 0..4 {
            let side = |bit: i32| if corner & bit == 0 { -0.5 } else { 0.5 };
            let mut offset = Vec3::ZERO;
            offset[(axis + 1) % 3] = side(1) * part.size[(axis + 1) % 3];
            offset[(axis + 2) % 3] = side(2) * part.size[(axis + 2) % 3];
            let mut size = Vec3::splat(WIDTH);
            size[axis] += part.size[axis];
            let part = Part {
                position: part.position + part.rotation * offset,
                rotation: part.rotation,
                size,
                color: Vec3::new(0.1, 0.55, 1.0),
                ..Part::default()
            };
            looks.push(Look {
                part,
                face: false,
                surfaces: 0,
                finish: 0,
            });
        }
    }
}

/// Where a character is walking to.
#[derive(Debug, Clone, Copy)]
pub struct Walk {
    pub target: Vec3,
    /// Gives up after this many seconds.
    pub time_left: f32,
}

struct Node {
    class: &'static str,
    name: String,
    parent: Option<Id>,
    children: Vec<Id>,
    locked: bool,
    part: Option<Part>,
    /// The kinds of surface on a part, kept ready because drawing needs them
    /// every frame.
    surfaces: u32,
    /// The number of its material, kept ready in the same way.
    material: u32,
    script: Option<Script>,
    /// Properties the engine stores but doesn't act on.
    props: BTreeMap<&'static str, Prop>,
}

/// Owns every instance. Ids are never reused, so a stale one can't refer to
/// the wrong instance. The cost is that nodes live as long as the tree.
pub struct Tree {
    nodes: Vec<Node>,
    root: Id,
    workspace: Id,
    revision: u64,
    /// The time of day, in minutes after midnight.
    pub minutes: f64,
    /// Bumped when parts are added, removed or joined differently.
    structure: u64,
    joints: Vec<Id>,
    humanoids: Vec<Id>,
    pub walks: HashMap<Id, Walk>,
    pub local_player: Option<Id>,
    /// Every message, body mover and selection box.
    notices: Vec<Id>,
    movers: Vec<Id>,
    boxes: Vec<Id>,
    decals: Vec<Id>,
}

impl Default for Tree {
    fn default() -> Self {
        Self::new()
    }
}

impl Tree {
    pub fn new() -> Self {
        let mut tree = Tree {
            nodes: Vec::new(),
            root: Id(0),
            workspace: Id(0),
            revision: 0,
            minutes: 14.0 * 60.0,
            structure: 0,
            joints: Vec::new(),
            humanoids: Vec::new(),
            walks: HashMap::new(),
            local_player: None,
            notices: Vec::new(),
            movers: Vec::new(),
            boxes: Vec::new(),
            decals: Vec::new(),
        };
        tree.root = tree.push("DataModel");
        tree.nodes[tree.root.0].name = "Game".into();
        tree.workspace = tree.push("Workspace");
        tree.nodes[tree.root.0].locked = true;
        tree.attach(tree.workspace, tree.root);
        tree.lock_parent(tree.workspace);
        for name in SERVICES {
            let service = tree.adopt(name, tree.root);
            tree.lock_parent(service);
        }
        tree
    }

    fn push(&mut self, class: &'static str) -> Id {
        self.nodes.push(Node {
            class,
            name: class.into(),
            parent: None,
            children: Vec::new(),
            locked: false,
            part: None,
            surfaces: crate::joints::USUAL_SURFACES,
            material: PLASTIC,
            script: None,
            props: BTreeMap::new(),
        });
        let id = Id(self.nodes.len() - 1);
        // Terrain is documented as a part, but isn't shaped like one.
        if class != "Terrain" && self.is_a(id, "BasePart") {
            let shape = if class == "WedgePart" {
                Shape::Wedge
            } else {
                Shape::Block
            };
            self.nodes[id.0].part = Some(Part {
                shape,
                ..Part::default()
            });
        }
        if matches!(class, "Script" | "LocalScript" | "ModuleScript") {
            self.nodes[id.0].script = Some(Script::default());
        }
        if reflect::is_a(class, "JointInstance") {
            self.joints.push(id);
        } else if class == "Humanoid" {
            self.humanoids.push(id);
        }
        match class {
            "Message" | "Hint" => self.notices.push(id),
            "BodyForce" | "BodyVelocity" => self.movers.push(id),
            "SelectionBox" => self.boxes.push(id),
            "Decal" => self.decals.push(id),
            _ => {}
        }
        id
    }

    /// Puts a parentless node under `parent`.
    fn attach(&mut self, id: Id, parent: Id) {
        self.nodes[id.0].parent = Some(parent);
        self.nodes[parent.0].children.push(id);
        self.note_move(id);
    }

    /// Records a change of parent, unless there are clearly no parts in it.
    fn note_move(&mut self, id: Id) {
        let node = &self.nodes[id.0];
        if node.part.is_some()
            || !node.children.is_empty()
            || self.is_joint(id)
            || node.class == "Humanoid"
        {
            self.revision += 1;
            self.structure += 1;
        }
    }

    /// Makes physics look again at how parts are grouped.
    pub fn restructure(&mut self) {
        self.revision += 1;
        self.structure += 1;
    }

    pub fn structure(&self) -> u64 {
        self.structure
    }

    pub fn is_joint(&self, id: Id) -> bool {
        self.joints.binary_search(&id).is_ok()
    }

    /// Joints that currently hold two parts together.
    pub fn joints(&self) -> Vec<Joint> {
        let home = self.find_service("JointsService");
        let is_live = |id| {
            self.is_descendant_of(id, self.workspace)
                || home.is_some_and(|home| self.parent(id) == Some(home))
        };
        let part = |id, name| match self.prop(id, name) {
            Some(&Prop::Instance(part)) if self.part(part).is_some() => Some(part),
            _ => None,
        };
        let place = |id, name| match self.prop(id, name) {
            Some(Prop::Value(Variant::CFrame(c))) => {
                let c = CFrame::from(*c);
                let rotation = c.quat().filter(|q| q.is_finite()).unwrap_or_default();
                let position = if c.position.is_finite() {
                    c.position
                } else {
                    Vec3::ZERO
                };
                (position, rotation)
            }
            _ => (Vec3::ZERO, Quat::IDENTITY),
        };
        let joints = self.joints.iter().filter_map(|&id| {
            let (part0, part1) = (part(id, "Part0")?, part(id, "Part1")?);
            is_live(id).then(|| Joint {
                id,
                part0,
                part1,
                c0: place(id, "C0"),
                c1: place(id, "C1"),
                is_motor: reflect::is_a(self.class(id), "Motor"),
            })
        });
        joints.collect()
    }

    /// Humanoids in the workspace, each with the model it belongs to.
    pub fn humanoids(&self) -> Vec<(Id, Id)> {
        let live = self
            .humanoids
            .iter()
            .filter(|&&h| self.is_descendant_of(h, self.workspace));
        live.filter_map(|&h| Some((h, self.parent(h)?))).collect()
    }

    pub fn child_of_class(&self, id: Id, class: &str) -> Option<Id> {
        self.children(id)
            .iter()
            .copied()
            .find(|&c| self.class(c) == class)
    }

    /// A true-or-false property's value, or `default` if it isn't set.
    pub fn flag(&self, id: Id, name: &str, default: bool) -> bool {
        match self.prop(id, name) {
            Some(Prop::Value(Variant::Bool(value))) => *value,
            _ => default,
        }
    }

    /// A `BrickColor` property's value, which files may store as a number.
    pub fn color(&self, id: Id, name: &str) -> Option<types::BrickColor> {
        match self.prop(id, name)? {
            Prop::Value(Variant::BrickColor(color)) => Some(*color),
            Prop::Value(Variant::Int32(n)) => {
                types::BrickColor::from_number(u16::try_from(*n).ok()?)
            }
            _ => None,
        }
    }

    pub fn health(&self, humanoid: Id) -> f32 {
        match self.prop(humanoid, "Health") {
            Some(Prop::Value(Variant::Float32(health))) => *health,
            _ => self.number(humanoid, "MaxHealth"),
        }
    }

    /// The body parts of every living character, and whether each is solid.
    /// This overrides `CanCollide`: a character floats at the height of its
    /// legs, so that swinging limbs don't catch on anything.
    pub fn living_bodies(&self) -> HashMap<Id, bool> {
        const LIMBS: [(&str, bool); 6] = [
            ("Head", true),
            ("Torso", true),
            ("Left Arm", false),
            ("Right Arm", false),
            ("Left Leg", false),
            ("Right Leg", false),
        ];
        let living: Vec<(Id, Id)> = self
            .humanoids()
            .into_iter()
            .filter(|&(h, _)| self.health(h) > 0.0)
            .collect();
        let tools = living.iter().flat_map(|&(_, model)| self.children(model));
        let held: Vec<(Id, bool)> = tools
            .filter(|&&t| self.class(t) == "Tool")
            .flat_map(|&t| self.descendants(t))
            .filter(|&id| self.part(id).is_some())
            .map(|id| (id, false))
            .collect();
        living
            .into_iter()
            .flat_map(|(_, model)| {
                LIMBS.map(|(name, solid)| Some((self.find_child(model, name)?, solid)))
            })
            .flatten()
            .filter(|&(id, _)| self.part(id).is_some())
            // Nor do things they hold.
            .chain(held)
            .collect()
    }

    /// A number property's value, whatever kind of number it's stored as, or
    /// its default.
    pub fn number(&self, id: Id, name: &str) -> f32 {
        let stored = match self.prop(id, name) {
            Some(Prop::Value(value)) => reflect::as_number(value),
            _ => None,
        };
        stored
            .filter(|n| n.is_finite())
            .or_else(|| reflect::default_number(self.class(id), name))
            .unwrap_or(0.0)
    }

    /// The service with this class, created if it's missing.
    pub fn service(&mut self, class: &str) -> Id {
        self.find_service(class).unwrap_or_else(|| {
            let id = self.adopt(class, self.root);
            self.lock_parent(id);
            id
        })
    }

    pub fn prop(&self, id: Id, name: &str) -> Option<&Prop> {
        self.nodes[id.0].props.get(name)
    }

    pub fn set_prop(&mut self, id: Id, name: &'static str, value: Option<Prop>) {
        if name == "Shape"
            && let Some(Prop::Value(Variant::Enum(kind))) = &value
            && let Some(part) = self.part_mut(id)
        {
            part.shape = match kind.to_u32() {
                0 => Shape::Ball,
                2 => Shape::Cylinder,
                3 => Shape::Wedge,
                _ => Shape::Block,
            };
        }
        if name == "Material" {
            self.nodes[id.0].material = match &value {
                Some(Prop::Value(Variant::Enum(kind))) => kind.to_u32(),
                _ => PLASTIC,
            };
            self.revision += 1;
        }
        let props = &mut self.nodes[id.0].props;
        match value {
            Some(value) => props.insert(name, value),
            None => props.remove(name),
        };
        if name.ends_with("Surface") {
            self.nodes[id.0].surfaces = crate::joints::surfaces(self, id);
            self.revision += 1;
        }
        if matches!(name, "Part0" | "Part1" | "C0" | "C1") {
            self.revision += 1;
            self.structure += 1;
        }
    }

    /// Creates an instance of any class, known or not. For loading files.
    pub fn adopt(&mut self, class: &str, parent: Id) -> Id {
        let id = self.push(intern(class));
        self.attach(id, parent);
        id
    }

    /// Whether the engine does anything with this class.
    pub fn knows(class: &str) -> bool {
        // Handled by class name, without needing anything in `CLASSES`.
        const OTHERS: &[&str] = &[
            "BlockMesh",
            "BodyForce",
            "BodyVelocity",
            "Camera",
            "ClickDetector",
            "CylinderMesh",
            "ForceField",
            "Frame",
            "GuiMain",
            "Hint",
            "HopperBin",
            "Humanoid",
            "ImageButton",
            "ImageLabel",
            "Message",
            "Motor",
            "Motor6D",
            "ScreenGui",
            "SelectionBox",
            "Snap",
            "Sound",
            "SpecialMesh",
            "Team",
            "TextBox",
            "TextButton",
            "TextLabel",
            "Tool",
            "Weld",
        ];
        find_class(class).is_some() || OTHERS.contains(&class) || reflect::is_a(class, "ValueBase")
    }

    /// The direct child of `game` with this class.
    pub fn find_service(&self, class: &str) -> Option<Id> {
        let services = self.children(self.root).iter().copied();
        services.into_iter().find(|&s| self.class(s) == class)
    }

    /// Copies an instance and everything below it. The copy has no parent.
    pub fn duplicate(&mut self, id: Id) -> Id {
        let copy = self.copy_node(id);
        let mut copies = HashMap::from([(id, copy)]);
        let mut pending = vec![(id, copy)];
        while let Some((from, to)) = pending.pop() {
            for child in self.children(from).to_vec() {
                let child_copy = self.copy_node(child);
                copies.insert(child, child_copy);
                self.attach(child_copy, to);
                pending.push((child, child_copy));
            }
        }
        // Joints and the like should connect the copies, not the originals.
        for &to in copies.values() {
            for prop in self.nodes[to.0].props.values_mut() {
                if let Prop::Instance(target) = prop
                    && let Some(&copied) = copies.get(target)
                {
                    *target = copied;
                }
            }
        }
        copy
    }

    fn copy_node(&mut self, id: Id) -> Id {
        let copy = self.push(self.class(id));
        let from = &self.nodes[id.0];
        let (name, part) = (from.name.clone(), from.part);
        let (surfaces, material) = (from.surfaces, from.material);
        let (script, props) = (from.script.clone(), from.props.clone());
        let to = &mut self.nodes[copy.0];
        (to.name, to.part, to.script, to.props) = (name, part, script, props);
        (to.surfaces, to.material) = (surfaces, material);
        copy
    }

    pub fn script(&self, id: Id) -> Option<&Script> {
        self.nodes[id.0].script.as_ref()
    }

    pub fn script_mut(&mut self, id: Id) -> Option<&mut Script> {
        self.nodes[id.0].script.as_mut()
    }

    /// Whether scripts run where this one is, instead of just being stored.
    pub fn runs_scripts(&self, id: Id) -> bool {
        let inside = |home: Option<Id>| home.is_some_and(|home| self.is_descendant_of(id, home));
        let player = self.local_player;
        if self.class(id) == "LocalScript" {
            // These belong to whoever is playing.
            return inside(player) || inside(player.and_then(|p| player::character(self, p)));
        }
        inside(Some(self.workspace))
            || inside(self.find_service("ServerScriptService"))
            || inside(player)
    }

    pub fn create(&mut self, class: &str) -> Result<Id, TreeError> {
        match find_class(class) {
            Some(c) if c.creatable => Ok(self.push(c.name)),
            None if reflect::is_creatable(class) => Ok(self.push(intern(class))),
            _ => Err(TreeError::NotCreatable(class.into())),
        }
    }

    pub fn root(&self) -> Id {
        self.root
    }

    pub fn workspace(&self) -> Id {
        self.workspace
    }

    pub fn class(&self, id: Id) -> &'static str {
        self.nodes[id.0].class
    }

    pub fn name(&self, id: Id) -> &str {
        &self.nodes[id.0].name
    }

    pub fn set_name(&mut self, id: Id, name: String) {
        self.nodes[id.0].name = name;
    }

    pub fn parent(&self, id: Id) -> Option<Id> {
        self.nodes[id.0].parent
    }

    pub fn children(&self, id: Id) -> &[Id] {
        &self.nodes[id.0].children
    }

    pub fn part(&self, id: Id) -> Option<&Part> {
        self.nodes[id.0].part.as_ref()
    }

    pub fn part_mut(&mut self, id: Id) -> Option<&mut Part> {
        let part = self.nodes[id.0].part.as_mut()?;
        self.revision += 1;
        Some(part)
    }

    /// Changes whenever a part or the tree's shape might have, except for
    /// movement by physics.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Applies movement from physics.
    pub fn move_part(&mut self, id: Id, moved: &Part) {
        if let Some(part) = &mut self.nodes[id.0].part {
            part.position = moved.position;
            part.rotation = moved.rotation;
            part.velocity = moved.velocity;
        }
    }

    pub fn workspace_parts(&self) -> Vec<(Id, Part)> {
        let all = self.descendants(self.workspace);
        all.into_iter()
            .filter_map(|id| Some((id, *self.part(id)?)))
            .collect()
    }

    /// Every part in the workspace, the way it looks, except `hidden` ones.
    pub fn visible_parts(&self, hidden: &HashSet<Id>) -> Vec<Look> {
        let parts = self
            .workspace_parts()
            .into_iter()
            .filter(|(id, _)| !hidden.contains(id));
        let mut looks: Vec<Look> = parts.map(|(id, part)| self.look(id, part)).collect();
        for &id in &self.boxes {
            let shown = self.is_descendant_of(id, self.workspace)
                || self
                    .local_player
                    .is_some_and(|p| self.is_descendant_of(id, p));
            if let Some(&Prop::Instance(target)) = self.prop(id, "Adornee")
                && let Some(part) = self.part(target)
                && (shown || self.parent(id).is_none())
                && self.is_descendant_of(target, self.workspace)
            {
                outline(part, &mut looks);
            }
        }
        looks
    }

    /// Meshes change how a part looks, but not how it behaves.
    fn look(&self, id: Id, part: Part) -> Look {
        let studded =
            matches!(part.shape, Shape::Block | Shape::Wedge) && self.class(id) != "TrussPart";
        let surfaces = if studded {
            self.nodes[id.0].surfaces
        } else {
            0
        };
        let mut look = Look {
            part,
            face: false,
            surfaces,
            finish: finish(self.nodes[id.0].material),
        };
        for &child in self.children(id) {
            let kind = match self.class(child) {
                "BlockMesh" => 6,
                "CylinderMesh" => PILLAR,
                "SpecialMesh" => match self.prop(child, "MeshType") {
                    Some(Prop::Value(Variant::Enum(kind))) => kind.to_u32(),
                    _ => 0,
                },
                _ => continue,
            };
            let vector = |name, default| match self.prop(child, name) {
                Some(Prop::Value(Variant::Vector3(v))) => Vec3::new(v.x, v.y, v.z),
                _ => default,
            };
            let mut scale = vector("Scale", Vec3::ONE);
            let size = part.size;
            look.part.shape = match kind {
                0 => {
                    // As wide as it is deep, whatever the part's width.
                    scale.x *= size.x.min(size.z) / size.x;
                    Shape::Head
                }
                2 => Shape::Wedge,
                3 => Shape::Ball,
                4 => Shape::Cylinder,
                // The scale is for the real mesh, which isn't available.
                5 => {
                    scale = Vec3::ONE;
                    Shape::Block
                }
                PILLAR => Shape::Pillar,
                _ => Shape::Block,
            };
            // Meshes cover up the part's own surfaces.
            look.surfaces = 0;
            look.part.size = (size * scale).abs().max(Vec3::splat(0.001));
            look.part.position += part.rotation * vector("Offset", Vec3::ZERO);
        }
        look.finish |= match look.part.shape {
            Shape::Block => 1 << 8,
            Shape::Wedge => 2 << 8,
            _ => 0,
        };
        look.face = look.part.shape == Shape::Head && self.child_of_class(id, "Decal").is_some();
        look
    }

    /// Messages and hints, the oldest first.
    pub fn notices(&self) -> &[Id] {
        &self.notices
    }

    /// Forces scripts put on parts, each with the part.
    pub fn movers(&self) -> impl Iterator<Item = (Id, Id)> {
        let live = self
            .movers
            .iter()
            .filter_map(|&id| Some((id, self.parent(id)?)));
        live.filter(|&(_, part)| self.is_descendant_of(part, self.workspace))
    }

    /// Pictures on parts in the world, with the part each is on.
    pub fn decals(&self) -> impl Iterator<Item = (Id, Id)> {
        let on = |&id: &Id| {
            let part = self.parent(id).filter(|&p| self.part(p).is_some())?;
            self.is_descendant_of(part, self.workspace)
                .then_some((id, part))
        };
        self.decals.iter().filter_map(on)
    }

    pub fn vector(&self, id: Id, name: &str) -> Option<Vec3> {
        match self.prop(id, name)? {
            Prop::Value(Variant::Vector3(v)) => {
                Some(Vec3::new(v.x, v.y, v.z)).filter(|v| v.is_finite())
            }
            _ => None,
        }
    }

    /// Creates an instance of any class, with no parent.
    pub fn adopt_loose(&mut self, class: &str) -> Id {
        self.push(intern(class))
    }

    pub fn is_a(&self, id: Id, class: &str) -> bool {
        let own = self.class(id);
        if class == "Instance" || class == own || reflect::is_a(own, class) {
            return true;
        }
        let mut current = find_class(self.class(id));
        while let Some(c) = current {
            if c.name == class {
                return true;
            }
            current = c.base.and_then(find_class);
        }
        false
    }

    pub fn is_descendant_of(&self, id: Id, ancestor: Id) -> bool {
        std::iter::successors(self.parent(id), |&p| self.parent(p)).any(|p| p == ancestor)
    }

    pub fn find_child(&self, id: Id, name: &str) -> Option<Id> {
        self.children(id)
            .iter()
            .copied()
            .find(|&c| self.name(c) == name)
    }

    /// All descendants, each parent before its children.
    pub fn descendants(&self, id: Id) -> Vec<Id> {
        let mut out = Vec::new();
        let mut stack: Vec<Id> = self.children(id).iter().rev().copied().collect();
        while let Some(next) = stack.pop() {
            out.push(next);
            stack.extend(self.children(next).iter().rev());
        }
        out
    }

    /// Dotted path from the top, leaving out the root.
    pub fn full_name(&self, id: Id) -> String {
        let mut names = vec![self.name(id)];
        let mut current = self.parent(id);
        while let Some(p) = current.filter(|&p| p != self.root) {
            names.push(self.name(p));
            current = self.parent(p);
        }
        names.reverse();
        names.join(".")
    }

    /// Moves `id` under `parent`. Returns the old parent, or `None` if
    /// nothing changed.
    pub fn set_parent(
        &mut self,
        id: Id,
        parent: Option<Id>,
    ) -> Result<Option<Option<Id>>, TreeError> {
        let old = self.parent(id);
        if self.nodes[id.0].locked {
            return Err(TreeError::ParentLocked(self.name(id).into()));
        }
        if old == parent {
            return Ok(None);
        }
        if let Some(p) = parent
            && (p == id || self.is_descendant_of(p, id))
        {
            return Err(TreeError::Cycle {
                child: self.name(id).into(),
                parent: self.name(p).into(),
            });
        }
        if let Some(o) = old {
            self.nodes[o.0].children.retain(|&c| c != id);
        }
        if let Some(p) = parent {
            self.nodes[p.0].children.push(id);
        }
        self.nodes[id.0].parent = parent;
        self.note_move(id);
        Ok(Some(old))
    }

    pub fn is_locked(&self, id: Id) -> bool {
        self.nodes[id.0].locked
    }

    /// Stops `id` from ever being parented again. Used by `Destroy`.
    pub fn lock_parent(&mut self, id: Id) {
        self.nodes[id.0].locked = true;
    }
}
