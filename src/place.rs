//! Reads place and model files (`.rbxl`, `.rbxlx`, `.rbxm`, `.rbxmx`) into
//! the tree. The file formats are handled by the open-source rbx-dom crates.

use std::collections::{BTreeMap, HashMap};
use std::error::Error;
use std::fmt;

use glam::Vec3;
use rbx_dom_weak::types::{Ref, Variant};
use rbx_dom_weak::{Instance, WeakDom};

use crate::brick_color::BrickColor;
use crate::cframe::CFrame;
use crate::joints;
use crate::reflect::{self, Prop};
use crate::tree::{Id, MIN_SIZE, Part, Tree};

/// Whether this looks like a place or model file.
pub fn is_place(bytes: &[u8]) -> bool {
    bytes.trim_ascii_start().starts_with(b"<roblox") || bytes.starts_with(b"<?xml")
}

/// What a file contained.
#[derive(Debug, Default)]
pub struct Summary {
    pub parts: usize,
    pub unanchored: usize,
    /// Scripts that should run, in file order.
    pub scripts: Vec<Id>,
    /// Scripts that only run once a player has them.
    pub local_scripts: usize,
    /// Classes the engine doesn't know, and how many of each. They're kept in
    /// the tree so names and paths still work, but do nothing.
    pub unknown: BTreeMap<String, usize>,
}

impl fmt::Display for Summary {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(
            f,
            "Loaded {} parts ({} unanchored) and {} scripts",
            self.parts,
            self.unanchored,
            self.scripts.len()
        )?;
        if self.local_scripts > 0 {
            write!(
                f,
                "\nPlus {} LocalScripts, which run when a player has them",
                self.local_scripts
            )?;
        }
        if !self.unknown.is_empty() {
            let mut list: Vec<_> = self.unknown.iter().collect();
            list.sort_by_key(|&(_, &count)| std::cmp::Reverse(count));
            let list: Vec<_> = list
                .iter()
                .map(|(name, count)| format!("{name} x{count}"))
                .collect();
            write!(f, "\nNot supported yet: {}", list.join(", "))?;
        }
        Ok(())
    }
}

pub fn load(tree: &mut Tree, bytes: &[u8]) -> Result<Summary, Box<dyn Error>> {
    // The binary format marks itself with a "!" right after "<roblox".
    let dom = if bytes.starts_with(b"<roblox!") {
        rbx_binary::from_reader(bytes)?
    } else {
        // The reader drops this older name for how fast a sound plays.
        let text = String::from_utf8_lossy(bytes);
        let text = text.replace("<float name=\"Pitch\">", "<float name=\"PlaybackSpeed\">");
        rbx_xml::from_reader_default(without_externals(&text).as_bytes())?
    };
    Ok(import(tree, &dom))
}

/// Leaves out the notes old files have about things they refer to but don't
/// contain. The reader only allows them at the top.
fn without_externals(text: &str) -> String {
    const START: &str = "<External>";
    const END: &str = "</External>";
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(START) {
        let inside = &rest[start + START.len()..];
        let Some(end) = inside.find(END) else { break };
        out.push_str(&rest[..start]);
        // Anything longer than a name isn't one of these notes.
        if inside[..end].contains('<') {
            out.push_str(START);
            rest = inside;
        } else {
            rest = &inside[end + END.len()..];
        }
    }
    out + rest
}

fn import(tree: &mut Tree, dom: &WeakDom) -> Summary {
    let mut summary = Summary::default();
    let roots = dom.root().children();
    let class_of = |&r: &Ref| dom.get_by_ref(r).map(|i| i.class.as_str());
    // A place has services at the top; a model goes into the workspace.
    let is_place = roots.iter().any(|r| class_of(r) == Some("Workspace"));
    let top = if is_place {
        tree.root()
    } else {
        tree.workspace()
    };

    let mut ids: HashMap<Ref, Id> = HashMap::new();
    // Last in, first out, so push in reverse to keep the file's order.
    let mut pending: Vec<(Ref, Id)> = roots.iter().rev().map(|&r| (r, top)).collect();
    while let Some((referent, parent)) = pending.pop() {
        let Some(source) = dom.get_by_ref(referent) else {
            continue;
        };
        // Some places were saved with everything in each service grouped into
        // a model named after it. Scripts expect it to be where it was.
        if is_place
            && source.class == "Model"
            && tree.parent(parent) == Some(tree.root())
            && source.name == tree.class(parent)
        {
            ids.insert(referent, parent);
            let children = source.children().iter().rev();
            pending.extend(children.map(|&child| (child, parent)));
            continue;
        }
        let service = (parent == tree.root())
            .then(|| tree.find_service(&source.class))
            .flatten();
        let id = service.unwrap_or_else(|| {
            let id = tree.adopt(&source.class, parent);
            tree.set_name(id, source.name.clone());
            id
        });
        ids.insert(referent, id);
        fill(tree, id, source, &mut summary);
        // Services the engine lacks are in every file, so aren't worth listing.
        if parent != tree.root() && !Tree::knows(&source.class) {
            *summary.unknown.entry(source.class.to_string()).or_default() += 1;
        }
        pending.extend(source.children().iter().rev().map(|&child| (child, id)));
    }
    // Properties can point at instances that come later in the file.
    for (referent, &id) in &ids {
        let Some(source) = dom.get_by_ref(*referent) else {
            continue;
        };
        for (name, value) in &source.properties {
            if let (Variant::Ref(target), Some(property)) =
                (value, reflect::property(&source.class, name))
                && let Some(&target) = ids.get(target)
            {
                tree.set_prop(id, property.name, Some(Prop::Instance(target)));
            }
        }
    }
    for (_, model) in tree.humanoids() {
        joints::complete_character(tree, model);
    }
    // Files don't list the joints between bricks; they form on loading.
    let parts: Vec<Id> = tree
        .workspace_parts()
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    joints::make(tree, &parts);
    summary
}

fn fill(tree: &mut Tree, id: Id, source: &Instance, summary: &mut Summary) {
    if let Some(part) = tree.part_mut(id) {
        read_part(part, source);
        summary.parts += 1;
        summary.unanchored += usize::from(!part.anchored);
        for (name, value) in &source.properties {
            // Shapes, surfaces and locks, and which team a spawn pad is for.
            let kept = matches!(value, Variant::Enum(_))
                || source.class == "SpawnLocation"
                || name.as_str() == "Locked";
            if let (true, Some(property)) = (kept, reflect::property(&source.class, name)) {
                tree.set_prop(id, property.name, Some(Prop::Value(value.clone())));
            }
        }
    } else if let Some(script) = tree.script_mut(id) {
        if let Some(Variant::String(text)) = property(source, &["Source"]) {
            script.source = text.clone();
        }
        script.disabled = matches!(property(source, &["Disabled"]), Some(Variant::Bool(true)));
        let disabled = script.disabled;
        match source.class.as_str() {
            "Script" if !disabled && tree.runs_scripts(id) => summary.scripts.push(id),
            "LocalScript" => summary.local_scripts += 1,
            _ => {}
        }
    } else {
        if let (true, Some(Variant::String(time))) =
            (source.class == "Lighting", property(source, &["TimeOfDay"]))
            && let Some(minutes) = parse_time(time)
        {
            tree.minutes = minutes;
        }
        for (name, value) in &source.properties {
            // Reading the file gives this its newer name, which scripts from
            // the time don't know.
            if let ("AudioContent", Variant::Content(content)) = (name.as_str(), value) {
                let address = content.as_uri().unwrap_or_default().to_string();
                tree.set_prop(id, "SoundId", Some(Prop::Value(Variant::String(address))));
            } else if let Some(property) = reflect::property(&source.class, name) {
                tree.set_prop(id, property.name, Some(Prop::Value(value.clone())));
            }
        }
    }
}

/// Minutes after midnight from "14", "14:30" or "14:30:00".
pub fn parse_time(text: &str) -> Option<f64> {
    let mut minutes = 0.0;
    for (part, scale) in text.split(':').zip([60.0, 1.0, 1.0 / 60.0]) {
        minutes += part.trim().parse::<u32>().ok().map(f64::from)? * scale;
    }
    Some(minutes % (24.0 * 60.0))
}

/// The first of these properties that's present. Names have changed over the
/// years, and old files keep the old ones.
fn property<'a>(source: &'a Instance, names: &[&str]) -> Option<&'a Variant> {
    names
        .iter()
        .find_map(|&name| source.properties.get(&name.into()))
}

fn read_part(part: &mut Part, source: &Instance) {
    let vector = |names: &[&str]| match property(source, names) {
        Some(Variant::Vector3(v)) => Some(Vec3::new(v.x, v.y, v.z)).filter(|v| v.is_finite()),
        _ => None,
    };
    let flag = |name: &str, default| match property(source, &[name]) {
        Some(&Variant::Bool(b)) => b,
        _ => default,
    };

    if let Some(size) = vector(&["Size", "size"]) {
        part.size = size.max(Vec3::splat(MIN_SIZE));
    }
    if let Some(velocity) = vector(&["Velocity", "AssemblyLinearVelocity"]) {
        part.velocity = velocity;
    }
    if let Some(Variant::CFrame(c)) = property(source, &["CFrame"]) {
        let cframe = CFrame::from(*c);
        if cframe.position.is_finite() {
            part.position = cframe.position;
        }
        if let Some(rotation) = cframe.quat().filter(|q| q.is_finite()) {
            part.rotation = rotation;
        }
    }
    match property(
        source,
        &["Color", "Color3uint8", "BrickColor", "brickColor"],
    ) {
        Some(Variant::Color3(c)) => part.set_color(Vec3::new(c.r, c.g, c.b)),
        Some(Variant::Color3uint8(c)) => {
            part.set_color(Vec3::new(c.r.into(), c.g.into(), c.b.into()) / 255.0);
        }
        Some(&Variant::BrickColor(c)) => part.set_brick_color(c.into()),
        Some(&Variant::Int32(n)) => part.set_brick_color(BrickColor::from_number(n.into())),
        _ => {}
    }
    if let Some(&Variant::Float32(t)) = property(source, &["Transparency"]) {
        part.set_transparency(t);
    }
    part.anchored = flag("Anchored", part.anchored);
    part.can_collide = flag("CanCollide", part.can_collide);
}
