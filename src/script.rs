//! Lua bindings for the instance tree.
//!
//! Never hold a borrow of `State` while calling into Lua: event handlers can
//! change the tree themselves.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

use glam::{Mat3, Quat, Vec2, Vec3};
use mlua::{
    AnyUserData, Error, FromLua, Function, IntoLua, IntoLuaMulti, Lua, LuaOptions, MetaMethod,
    ObjectLike, Result, StdLib, Table, UserData, UserDataFields, UserDataMethods, Value,
};

use mlua::chunk::ChunkMode;
use rbx_dom_weak::types::{Variant, VariantType};

use crate::brick_color::{self, BrickColor};
use crate::camera::Camera;
use crate::cframe::{self, CFrame};
use crate::gui::{self, Rect};
use crate::joints;
use crate::physics::{Physics, Touch};
use crate::place::{self, Summary};
use crate::player::{self, Player, extents};
use crate::reflect::{self, Prop};
use crate::schedule;
use crate::seats;
use crate::sound::{self, Mixer, SoundBoard};
use crate::tools;
use crate::tree::{Id, Look, MIN_SIZE, Part, Tree, Walk};
use crate::values::{self, Color3, Vector2, Vector3};

/// Parts that fall below this height are destroyed.
const VOID: f32 = -500.0;
/// How fast a jump starts, in studs per second.
const JUMP_SPEED: f32 = 50.0;
/// How long a character tries to reach somewhere, in seconds.
const WALK_TIME: f32 = 8.0;
/// The longest single physics step, in seconds.
const PHYSICS_STEP: f64 = 1.0 / 60.0;

const HANDLES: &str = "brickwright.handles";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Event {
    ChildAdded,
    ChildRemoved,
    Touched,
    TouchEnded,
    Changed,
    Stepped,
    Heartbeat,
    Died,
    HealthChanged,
    Running,
    PlayerAdded,
    CharacterAdded,
    Chatted,
    Selected,
    Deselected,
    Equipped,
    Unequipped,
    Activated,
    Deactivated,
    MouseClick,
    Button1Down,
    Button1Up,
    Move,
    Idle,
    KeyDown,
    KeyUp,
    MouseButton1Down,
    MouseButton1Up,
    MouseButton1Click,
    /// Accepts handlers, but nothing in the engine causes it yet.
    Never(&'static str),
}

/// Events by the class that has them.
const EVENTS: &[(&str, &str, Event)] = &[
    ("Instance", "ChildAdded", Event::ChildAdded),
    ("Instance", "ChildRemoved", Event::ChildRemoved),
    ("Instance", "Changed", Event::Changed),
    (
        "Instance",
        "AncestryChanged",
        Event::Never("AncestryChanged"),
    ),
    (
        "Instance",
        "DescendantAdded",
        Event::Never("DescendantAdded"),
    ),
    (
        "Instance",
        "DescendantRemoving",
        Event::Never("DescendantRemoving"),
    ),
    ("BasePart", "Touched", Event::Touched),
    ("BasePart", "TouchEnded", Event::TouchEnded),
    ("Players", "PlayerAdded", Event::PlayerAdded),
    ("Players", "PlayerRemoving", Event::Never("PlayerRemoving")),
    ("Player", "CharacterAdded", Event::CharacterAdded),
    ("Player", "Chatted", Event::Chatted),
    ("RunService", "Stepped", Event::Stepped),
    ("RunService", "Heartbeat", Event::Heartbeat),
    ("Humanoid", "Died", Event::Died),
    ("Humanoid", "HealthChanged", Event::HealthChanged),
    ("Humanoid", "Running", Event::Running),
    ("Humanoid", "Jumping", Event::Never("Jumping")),
    ("Humanoid", "Climbing", Event::Never("Climbing")),
    ("Humanoid", "GettingUp", Event::Never("GettingUp")),
    ("Humanoid", "FreeFalling", Event::Never("FreeFalling")),
    ("Humanoid", "FallingDown", Event::Never("FallingDown")),
    ("Humanoid", "Seated", Event::Never("Seated")),
    ("HopperBin", "Selected", Event::Selected),
    ("HopperBin", "Deselected", Event::Deselected),
    ("ClickDetector", "MouseClick", Event::MouseClick),
    ("Tool", "Equipped", Event::Equipped),
    ("Tool", "Unequipped", Event::Unequipped),
    ("Tool", "Activated", Event::Activated),
    ("Tool", "Deactivated", Event::Deactivated),
    ("Mouse", "Button1Down", Event::Button1Down),
    ("Mouse", "Button1Up", Event::Button1Up),
    ("Mouse", "Move", Event::Move),
    ("Mouse", "Idle", Event::Idle),
    ("Mouse", "KeyDown", Event::KeyDown),
    ("Mouse", "KeyUp", Event::KeyUp),
    ("Mouse", "Button2Down", Event::Never("Button2Down")),
    ("Mouse", "Button2Up", Event::Never("Button2Up")),
    ("Mouse", "WheelForward", Event::Never("WheelForward")),
    ("Mouse", "WheelBackward", Event::Never("WheelBackward")),
    ("GuiButton", "MouseButton1Down", Event::MouseButton1Down),
    ("GuiButton", "MouseButton1Up", Event::MouseButton1Up),
    ("GuiButton", "MouseButton1Click", Event::MouseButton1Click),
    ("GuiObject", "MouseEnter", Event::Never("MouseEnter")),
    ("GuiObject", "MouseLeave", Event::Never("MouseLeave")),
    ("GuiObject", "MouseMoved", Event::Never("MouseMoved")),
];

/// What an event passes to its handlers.
pub(crate) enum Arg {
    Instance(Id),
    Value(Value),
    Numbers(f64, f64),
}

struct Handler {
    key: u64,
    callback: Function,
}

#[derive(Default)]
pub(crate) struct State {
    pub(crate) tree: Tree,
    pub(crate) player: Option<Player>,
    handlers: HashMap<(Id, Event), Vec<Handler>>,
    next_key: u64,
    /// Classes scripts have been told do nothing yet.
    noted: HashSet<&'static str>,
    /// Scripts that have run, so moving one doesn't run it again.
    started: HashSet<Id>,
    /// Scripts that arrived in the world and start on the next step.
    arrived: Vec<Id>,
    /// Humanoids that are walking right now.
    walking: HashSet<Id>,
    /// The size of the picture, in pixels.
    pub(crate) screen: Vec2,
    pub(crate) sounds: SoundBoard,
}

impl State {
    /// Forgets who was listening to these.
    pub(crate) fn forget_handlers(&mut self, gone: &HashSet<Id>) {
        self.handlers
            .retain(|(source, _), _| !gone.contains(source));
    }
}

pub(crate) type Shared = Rc<RefCell<State>>;

/// A world plus the Lua VM that scripts it.
pub struct Engine {
    lua: Lua,
    state: Shared,
    physics: RefCell<Physics>,
}

impl Engine {
    pub fn new() -> Result<Self> {
        // No io, os, package or debug: place scripts shouldn't reach the host.
        let lua = Lua::new_with(
            StdLib::TABLE | StdLib::STRING | StdLib::MATH,
            LuaOptions::default(),
        )?;
        let globals = lua.globals();
        // These read files or accept bytecode, which Lua 5.1 can't verify.
        for name in ["dofile", "loadfile", "load", "loadstring"] {
            globals.set(name, Value::Nil)?;
        }

        // One userdata per instance, so `==` and table keys work. Weak, so
        // Lua can drop handles nobody is using.
        let handles = lua.create_table()?;
        let meta = lua.create_table()?;
        meta.set("__mode", "v")?;
        handles.set_metatable(Some(meta))?;
        lua.set_named_registry_value(HANDLES, handles)?;

        let state = Shared::default();
        state.borrow_mut().screen = Vec2::new(1280.0, 720.0);
        let (root, workspace) = {
            let s = state.borrow();
            (s.tree.root(), s.tree.workspace())
        };
        for name in ["game", "Game"] {
            globals.set(name, handle(&lua, &state, root)?)?;
        }
        for name in ["workspace", "Workspace"] {
            globals.set(name, handle(&lua, &state, workspace)?)?;
        }

        values::install(&lua)?;
        cframe::install(&lua)?;
        brick_color::install(&lua)?;
        reflect::install(&lua)?;
        schedule::install(&lua)?;
        // Places for scripts to share things. Lua's own `_G` is the table of
        // built-in functions, which one script could break for the rest.
        for name in ["_G", "shared"] {
            globals.set(name, lua.create_table()?)?;
        }

        let kept = state.clone();
        let instance = lua.create_table()?;
        instance.set(
            "new",
            lua.create_function(move |lua, (class, parent): (String, Option<AnyUserData>)| {
                let id = state
                    .borrow_mut()
                    .tree
                    .create(&class)
                    .map_err(Error::external)?;
                note_unsupported(&state, id);
                if let Some(p) = parent {
                    let p = p.borrow::<Instance>()?.id;
                    set_parent(lua, &state, id, Some(p))?;
                }
                handle(lua, &state, id)
            })?,
        )?;
        globals.set("Instance", instance)?;
        Ok(Engine {
            lua,
            state: kept,
            physics: RefCell::default(),
        })
    }

    /// The parts currently in the workspace.
    pub fn parts(&self) -> Vec<Part> {
        let state = self.state.borrow();
        state
            .tree
            .workspace_parts()
            .into_iter()
            .map(|(_, p)| p)
            .collect()
    }

    /// How light it is, from 0 at night to 1 in the day.
    pub fn daylight(&self) -> f32 {
        let turn = self.state.borrow().tree.minutes / (24.0 * 60.0) * std::f64::consts::TAU;
        let sun_height = -turn.cos();
        let t = ((sun_height + 0.15) / 0.4).clamp(0.0, 1.0);
        (t * t * (3.0 - 2.0 * t)) as f32
    }

    /// Runs a script until it finishes or first waits. `name` appears in its
    /// error messages.
    pub fn run(&self, name: &str, source: &str) -> Result<()> {
        schedule::reset_time_limit(&self.lua);
        let main = self
            .lua
            .load(source)
            .set_name(format!("@{name}"))
            .set_mode(ChunkMode::Text)
            .into_function()?;
        schedule::start(&self.lua, main, ())
    }

    /// Adds the contents of a place or model file. Its scripts don't start
    /// until `start_scripts`.
    pub fn load_place(
        &self,
        bytes: &[u8],
    ) -> std::result::Result<Summary, Box<dyn std::error::Error>> {
        place::load(&mut self.state.borrow_mut().tree, bytes)
    }

    /// Starts scripts from a loaded file. One failing doesn't stop the rest.
    pub fn start_scripts(&self, scripts: &[Id]) {
        for &id in scripts {
            schedule::reset_time_limit(&self.lua);
            self.report(self.start_script(id));
        }
    }

    fn start_script(&self, id: Id) -> Result<()> {
        if !self.state.borrow_mut().started.insert(id) {
            return Ok(());
        }
        let (name, source) = {
            let tree = &self.state.borrow().tree;
            // An earlier script may have removed this one.
            if !tree.runs_scripts(id) {
                return Ok(());
            }
            let Some(script) = tree.script(id) else {
                return Ok(());
            };
            (tree.full_name(id), script.source.clone())
        };
        // Each script gets its own globals, on top of the shared ones.
        let env = self.lua.create_table()?;
        let meta = self.lua.create_table()?;
        meta.set("__index", self.lua.globals())?;
        env.set_metatable(Some(meta))?;
        env.set("script", handle(&self.lua, &self.state, id)?)?;
        let main = self
            .lua
            .load(source)
            .set_name(format!("={name}"))
            .set_mode(ChunkMode::Text)
            .set_environment(env)
            .into_function()?;
        schedule::start(&self.lua, main, ())
    }

    /// Anchors every part, to look at a place without it moving.
    pub fn freeze(&self) {
        let tree = &mut self.state.borrow_mut().tree;
        for (id, _) in tree.workspace_parts() {
            if let Some(part) = tree.part_mut(id) {
                part.anchored = true;
            }
        }
    }

    /// Moves time forward: continues scripts whose waits are over, then moves
    /// parts.
    pub fn step(&self, seconds: f64) {
        let arrived = std::mem::take(&mut self.state.borrow_mut().arrived);
        self.start_scripts(&arrived);
        schedule::step(&self.lua, seconds);
        self.fire_frame(Event::Stepped, seconds);
        schedule::reset_time_limit(&self.lua);
        self.report(player::step(&self.lua, &self.state, seconds as f32));
        // Split evenly instead of using a fixed step, so motion looks smooth
        // at any refresh rate.
        let steps = (seconds / PHYSICS_STEP - 1e-3).ceil().max(0.0) as u32;
        for _ in 0..steps {
            let seconds = (seconds / f64::from(steps)) as f32;
            self.step_humanoids(seconds);
            self.step_physics(seconds);
        }
        self.fire_frame(Event::Heartbeat, seconds);
        let s = &mut *self.state.borrow_mut();
        let ear = view(&s.tree);
        s.sounds.step(&s.tree, ear.as_ref(), seconds as f32);
    }

    /// Starts mixing sounds, for something to play them.
    pub fn mixer(&self) -> Mixer {
        self.state.borrow_mut().sounds.mixer()
    }

    /// Looks here for recordings, before making sounds up.
    pub fn set_sound_folder(&self, folder: PathBuf) {
        self.state.borrow_mut().sounds.folder = Some(folder);
    }

    /// Fires one of the `RunService` events.
    fn fire_frame(&self, event: Event, seconds: f64) {
        let service = self.state.borrow().tree.find_service("RunService");
        if let Some(service) = service {
            schedule::reset_time_limit(&self.lua);
            let arg = match event {
                // Stepped also says how long the game has been running.
                Event::Stepped => Arg::Numbers(schedule::now(&self.lua), seconds),
                _ => Arg::Value(Value::Number(seconds)),
            };
            self.report(fire(&self.lua, &self.state, service, event, arg));
        }
    }

    /// Adds someone to play. Scripts should already have started, so that
    /// they notice.
    pub fn join(&self) {
        schedule::reset_time_limit(&self.lua);
        self.report(player::join(&self.lua, &self.state));
    }

    /// Moves the player's character: which way to go across the ground, at
    /// most 1 long, and whether to jump.
    pub fn control(&self, direction: Vec3, jumping: bool) {
        if let Some(player) = &mut self.state.borrow_mut().player {
            let flat = Vec3::new(direction.x, 0.0, direction.z);
            player.direction = flat.clamp_length_max(1.0);
            player.jumping = jumping;
        }
    }

    /// Steers whatever the player is driving: to the right and forwards, each
    /// from -1 to 1.
    pub fn drive(&self, steering: Vec2) {
        if let Some(player) = &mut self.state.borrow_mut().player {
            player.drive = steering.clamp(Vec2::NEG_ONE, Vec2::ONE);
        }
    }

    /// Whether the player sits in something that can be driven.
    pub fn is_driving(&self) -> bool {
        let s = self.state.borrow();
        let seat = s.player.as_ref().and_then(|p| p.seat);
        seat.is_some_and(|at| s.tree.class(at.seat) == "VehicleSeat")
    }

    /// Keeps the player's character facing this yaw, or lets it face where
    /// it's going.
    pub fn face(&self, yaw: Option<f32>) {
        if let Some(player) = &mut self.state.borrow_mut().player {
            player.facing = yaw;
        }
    }

    /// The player's head position, and the camera yaw that looks where the
    /// character faces.
    pub fn player_head(&self) -> Option<(Vec3, f32)> {
        let s = self.state.borrow();
        let model = player::character(&s.tree, s.player.as_ref()?.id)?;
        let part = |name| s.tree.part(s.tree.find_child(model, name)?);
        let head = part("Head")?;
        let torso = part("Torso").unwrap_or(head);
        Some((head.position, player::yaw(torso.rotation)))
    }

    /// The player's health and its maximum.
    pub fn player_health(&self) -> Option<(f32, f32)> {
        let s = self.state.borrow();
        let model = player::character(&s.tree, s.player.as_ref()?.id)?;
        let humanoid = s.tree.child_of_class(model, "Humanoid")?;
        Some((
            s.tree.health(humanoid),
            s.tree.number(humanoid, "MaxHealth"),
        ))
    }

    /// Where a camera looking at `focus` fits, up to `distance` behind it,
    /// without going through anything solid.
    pub fn room_behind(&self, focus: Vec3, back: Vec3, distance: f32) -> f32 {
        let s = self.state.borrow();
        let ignored = s
            .player
            .as_ref()
            .map(|p| player::body(&s.tree, p.id))
            .unwrap_or_default();
        self.physics
            .borrow()
            .clear_distance(focus, back, distance, &ignored)
    }

    /// What to draw, without the player's own body in first person. What
    /// they're holding stays.
    pub fn looks(&self, first_person: bool) -> Vec<Look> {
        let s = self.state.borrow();
        let hidden = match &s.player {
            Some(p) if first_person => player::in_the_way(&s.tree, p.id),
            _ => HashSet::new(),
        };
        s.tree.visible_parts(&hidden)
    }

    /// What to draw flat on a screen of this size.
    pub fn hud(&self, screen: Vec2) -> Vec<Rect> {
        let s = &mut *self.state.borrow_mut();
        if let Some(player) = &mut s.player {
            tools::refresh_slots(&s.tree, player);
        }
        s.screen = screen;
        let mut out = self.captions(s, screen);
        out.extend(self.name_tags(s, screen));
        out.extend(gui::draw(&s.tree, s.player.as_ref(), screen));
        out
    }

    /// What the pictures on nearby parts are called, as the pictures
    /// themselves aren't available.
    fn captions(&self, s: &State, screen: Vec2) -> Vec<Rect> {
        const NEAR: f32 = 70.0;
        let mut out = Vec::new();
        let Some(camera) = view(&s.tree) else {
            return out;
        };
        let matrix = camera.matrix(screen.x / screen.y);
        let eye = camera.position;
        // Several can share a side, such as what's on a pizza.
        let mut sides: Vec<((Id, u32), Vec<String>)> = Vec::new();
        for (id, part) in s.tree.decals() {
            let words = caption_words(s.tree.name(id));
            let side = gui::choice(&s.tree, id, "Face").unwrap_or(5);
            let near = s
                .tree
                .part(part)
                .is_some_and(|p| p.position.distance(eye) < NEAR);
            if words.is_empty() || side > 5 || !near {
                continue;
            }
            match sides.iter_mut().find(|(at, _)| *at == (part, side)) {
                Some((_, all)) if all.contains(&words) => {}
                Some((_, all)) => all.push(words),
                None => sides.push(((part, side), vec![words])),
            }
        }
        let physics = self.physics.borrow();
        for ((id, side), words) in sides {
            let Some(part) = s.tree.part(id) else {
                continue;
            };
            let mut normal = Vec3::ZERO;
            let axis = side as usize % 3;
            normal[axis] = if side < 3 { 1.0 } else { -1.0 };
            let spot = part.position + part.rotation * (normal * part.size / 2.0);
            let (way, far) = ((spot - eye).normalize_or_zero(), spot.distance(eye));
            if (part.rotation * normal).dot(-way) < 0.15 {
                continue;
            }
            let pixels = |spot: Vec3| {
                let clip = matrix * spot.extend(1.0);
                let at = (Vec2::new(clip.x, -clip.y) / clip.w + 1.0) / 2.0 * screen;
                (clip.w > 0.1).then_some(at)
            };
            // How big the side looks, from where its edges end up.
            let (mut low, mut high) = (Vec2::INFINITY, Vec2::NEG_INFINITY);
            let middle = pixels(spot);
            for other in (0..3).filter(|&o| o != axis) {
                for end in [-0.5, 0.5] {
                    let mut edge = Vec3::ZERO;
                    edge[other] = part.size[other] * end;
                    if let Some(at) = pixels(spot + part.rotation * edge) {
                        (low, high) = (low.min(at), high.max(at));
                    }
                }
            }
            let Some(at) = middle.filter(|at| at.cmpge(Vec2::ZERO).all() && at.cmplt(screen).all())
            else {
                continue;
            };
            let hidden = HashSet::from([id]);
            if physics.clear_distance(eye, way, far, &hidden) < far - 0.05 {
                continue;
            }
            // Loose things can be in front, too.
            let front = physics.pick(eye, way, far - 0.05, &hidden);
            let see_through = |p: &Part| p.transparency > 0.5;
            if front.is_some_and(|h| !s.tree.part(h.part).is_some_and(see_through)) {
                continue;
            }
            gui::caption(&mut out, at, high - low, &words);
        }
        out
    }

    /// The names that can be seen from the camera.
    fn name_tags(&self, s: &State, screen: Vec2) -> Vec<Rect> {
        let mut out = Vec::new();
        let Some(camera) = view(&s.tree) else {
            return out;
        };
        let matrix = camera.matrix(screen.x / screen.y);
        let physics = self.physics.borrow();
        let eye = camera.position;
        let mut names = gui::names(&s.tree, s.player.as_ref(), eye);
        // The nearest go on top.
        names.sort_by(|a, b| b.1.distance(eye).total_cmp(&a.1.distance(eye)));
        for (name, spot, health) in names {
            let clip = matrix * spot.extend(1.0);
            if clip.w <= 0.1 || clip.x.abs() > clip.w * 1.1 || clip.y.abs() > clip.w * 1.1 {
                continue;
            }
            let (way, far) = ((spot - eye).normalize_or_zero(), spot.distance(eye));
            if physics.clear_distance(eye, way, far, &HashSet::new()) < far - 0.01 {
                continue;
            }
            let at = (Vec2::new(clip.x, -clip.y) / clip.w + 1.0) / 2.0 * screen;
            gui::name_tag(&mut out, at, &name, health);
        }
        out
    }

    /// Runs something the player did, which can set off scripts.
    fn act(&self, action: impl FnOnce(&Lua, &Shared) -> Result<()>) {
        schedule::reset_time_limit(&self.lua);
        self.report(action(&self.lua, &self.state));
    }

    /// Points the mouse, given a ray from the camera and where the cursor is
    /// in pixels.
    pub fn point(&self, from: Vec3, way: Vec3, cursor: Vec2) {
        let physics = self.physics.borrow();
        self.act(|lua, state| tools::point(lua, state, &physics, (from, way), cursor));
    }

    /// Whether the player is typing a message, so keys shouldn't do anything
    /// else.
    pub fn is_typing(&self) -> bool {
        let s = self.state.borrow();
        s.player.as_ref().is_some_and(|p| p.typing.is_some())
    }

    /// Starts a message, or adds to it. Empty text only starts one.
    pub fn type_text(&self, text: &str) {
        const LONGEST: usize = 128;
        if let Some(player) = &mut self.state.borrow_mut().player {
            let typing = player.typing.get_or_insert_default();
            let room = LONGEST.saturating_sub(typing.chars().count());
            typing.extend(text.chars().filter(|c| !c.is_control()).take(room));
        }
    }

    /// Takes back the last letter typed.
    pub fn erase(&self) {
        if let Some(player) = &mut self.state.borrow_mut().player
            && let Some(typing) = &mut player.typing
        {
            typing.pop();
        }
    }

    /// Finishes typing, and says the message unless it's given up.
    pub fn finish_typing(&self, say: bool) {
        let said = {
            let s = &mut *self.state.borrow_mut();
            let Some(player) = &mut s.player else { return };
            let words = player.typing.take().unwrap_or_default();
            if !say || words.trim().is_empty() {
                return;
            }
            let name = s.tree.name(player.id).to_string();
            player.said.push((name, words.clone()));
            let extra = player.said.len().saturating_sub(gui::CHAT_LINES);
            player.said.drain(..extra);
            (player.id, words)
        };
        self.act(|lua, state| {
            let words = Value::String(lua.create_string(&said.1)?);
            fire(lua, state, said.0, Event::Chatted, Arg::Value(words))
        });
    }

    /// Whether the mouse should look like a crosshair.
    pub fn is_aiming(&self) -> bool {
        let s = self.state.borrow();
        s.player.as_ref().is_some_and(|p| p.aims(&s.tree))
    }

    /// Presses or releases the left mouse button.
    pub fn click(&self, down: bool, screen: Vec2) {
        self.act(|lua, state| tools::click(lua, state, down, screen));
    }

    /// Presses or releases a key, named by what it types.
    pub fn key(&self, key: &str, down: bool) {
        self.act(|lua, state| tools::key(lua, state, key, down));
    }

    /// Drops what the player is holding.
    pub fn drop_held(&self) {
        let physics = self.physics.borrow();
        self.act(|lua, state| tools::drop_held(lua, state, &physics));
    }

    /// Takes out what's in a hotbar slot, counting from zero, or puts it away.
    pub fn select(&self, slot: usize) {
        if let State {
            tree,
            player: Some(player),
            ..
        } = &mut *self.state.borrow_mut()
        {
            tools::refresh_slots(tree, player);
        }
        self.act(|lua, state| tools::select(lua, state, slot));
    }

    /// Tells scripts where the camera is.
    pub fn set_camera(&self, camera: &Camera) {
        let tree = &mut self.state.borrow_mut().tree;
        let workspace = tree.workspace();
        let id = tree
            .child_of_class(workspace, "Camera")
            .unwrap_or_else(|| tree.adopt("Camera", workspace));
        let turn = Quat::from_rotation_y(camera.yaw) * Quat::from_rotation_x(camera.pitch);
        let frame = CFrame::from_parts(camera.position, turn);
        tree.set_prop(
            id,
            "CFrame",
            Some(Prop::Value(Variant::CFrame(frame.into()))),
        );
        tree.set_prop(workspace, "CurrentCamera", Some(Prop::Instance(id)));
    }

    /// Walks characters towards wherever they were told to go.
    fn step_humanoids(&self, seconds: f32) {
        let humanoids = self.state.borrow().tree.humanoids();
        for (id, model) in humanoids {
            let started_or_stopped = {
                let state = &mut *self.state.borrow_mut();
                let tree = &mut state.tree;
                let Some(torso) = tree.find_child(model, "Torso") else {
                    continue;
                };
                let Some(part) = tree.part(torso).copied() else {
                    continue;
                };
                if tree.health(id) <= 0.0 {
                    continue;
                }
                let speed = tree.number(id, "WalkSpeed");
                let mut velocity = Vec3::ZERO;
                if let Some(walk) = tree.walks.get_mut(&id) {
                    walk.time_left -= seconds;
                    let way = (walk.target - part.position) * Vec3::new(1.0, 0.0, 1.0);
                    if way.length() < 1.0 || walk.time_left <= 0.0 {
                        tree.walks.remove(&id);
                    } else {
                        velocity = way.normalize() * speed;
                    }
                }
                let jump = matches!(
                    tree.prop(id, "Jump"),
                    Some(Prop::Value(Variant::Bool(true)))
                );
                if jump {
                    tree.set_prop(id, "Jump", None);
                }
                let player = state
                    .player
                    .as_ref()
                    .filter(|p| player::character(tree, p.id) == Some(model));
                if let Some(player) = player
                    && player.direction != Vec3::ZERO
                {
                    tree.walks.remove(&id);
                    velocity = player.direction * speed;
                }
                let jump = jump || player.is_some_and(|p| p.jumping);
                if let Some(player) = state
                    .player
                    .as_mut()
                    .filter(|p| player::character(tree, p.id) == Some(model))
                {
                    seats::step(tree, player, seconds);
                    if player.seat.is_some() {
                        if !jump {
                            let time = schedule::now(&self.lua);
                            player::animate(tree, player.id, time, false, true, true);
                            state.sounds.character(false, true, false, seconds);
                            continue;
                        }
                        seats::leave(tree, player);
                        continue;
                    }
                }
                let player = state
                    .player
                    .as_ref()
                    .filter(|p| player::character(tree, p.id) == Some(model));
                // Scripts can sit someone down on the ground. Jumping gets up.
                let mut sitting = tree.flag(id, "Sit", false);
                if sitting && jump {
                    tree.set_prop(id, "Sit", None);
                    sitting = false;
                }
                if sitting {
                    velocity = Vec3::ZERO;
                }
                let jump = if jump { JUMP_SPEED } else { 0.0 };
                let leg = ["Left Leg", "Right Leg"]
                    .iter()
                    .find_map(|name| tree.part(tree.find_child(model, name)?));
                let height = part.size.y / 2.0
                    + leg.map_or(0.0, |leg| {
                        if sitting {
                            leg.size.z / 2.0
                        } else {
                            leg.size.y
                        }
                    });
                let grounded = self.physics.borrow_mut().walk(
                    torso,
                    height,
                    velocity,
                    jump,
                    player.and_then(|p| p.facing),
                );
                let moving = velocity != Vec3::ZERO;
                if let Some(player) = player {
                    let time = schedule::now(&self.lua);
                    player::animate(tree, player.id, time, moving, grounded, sitting);
                    let sounds = &mut state.sounds;
                    sounds.character(moving, grounded, jump > 0.0, seconds);
                }
                let changed = if moving {
                    state.walking.insert(id)
                } else {
                    state.walking.remove(&id)
                };
                changed.then_some(if moving { speed } else { 0.0 })
            };
            if let Some(speed) = started_or_stopped {
                schedule::reset_time_limit(&self.lua);
                let arg = Arg::Value(Value::Number(speed.into()));
                self.report(fire(&self.lua, &self.state, id, Event::Running, arg));
            }
        }
    }

    /// Where to start looking from: the view saved in the file if it shows
    /// something, or else one that fits everything in.
    pub fn camera(&self) -> Camera {
        let parts = self.parts();
        let saved = {
            let tree = &self.state.borrow().tree;
            view(tree)
        };
        saved
            .filter(|c| c.sees_any(&parts))
            .unwrap_or_else(|| Camera::framing(&parts))
    }

    /// Makes a noise if two parts hit each other hard enough.
    fn bump(&self, a: Id, b: Id) {
        let physics = self.physics.borrow();
        if !physics.is_solid(a) || !physics.is_solid(b) {
            return;
        }
        let (mover, force) =
            [a, b]
                .map(|id| (id, physics.jolt(id)))
                .into_iter()
                .fold(
                    (a, 0.0),
                    |most, now| if now.1 > most.1 { now } else { most },
                );
        let s = &mut *self.state.borrow_mut();
        if let Some(part) = s.tree.part(mover) {
            let kinds = (sound::material(&s.tree, a), sound::material(&s.tree, b));
            s.sounds.bump(kinds, part.position, force);
        }
    }

    fn step_physics(&self, seconds: f32) {
        let touches = {
            let s = &mut *self.state.borrow_mut();
            let mut physics = self.physics.borrow_mut();
            if let Some(player) = &s.player
                && let Some(at) = player.seat
                && s.tree.class(at.seat) == "VehicleSeat"
            {
                let speed = s.tree.number(at.seat, "MaxSpeed") * player.drive.y;
                let turn = (0.9 + 0.1 * s.tree.number(at.seat, "TurnSpeed")).clamp(0.0, 1.6);
                physics.drive(at.seat, speed, turn * player.drive.x, seconds);
            }
            physics.step(&mut s.tree, seconds)
        };
        for touch in touches {
            let (event, a, b) = match touch {
                Touch::Started(a, b) => (Event::Touched, a, b),
                Touch::Ended(a, b) => (Event::TouchEnded, a, b),
            };
            if let Touch::Started(..) = touch {
                self.bump(a, b);
            }
            for (part, other) in [(a, b), (b, a)] {
                let mut joined = None;
                if let State {
                    tree,
                    player: Some(p),
                    ..
                } = &mut *self.state.borrow_mut()
                {
                    joined = player::touch_pad(tree, p.id, part, other).then_some(p.id);
                    if matches!(event, Event::Touched) {
                        seats::touched(tree, p, part, other);
                    }
                }
                if let Some(player) = joined {
                    // Maps hand out a team's gear when this changes.
                    self.act(|lua, state| {
                        let name = Arg::Value("TeamColor".into_lua(lua)?);
                        fire(lua, state, player, Event::Changed, name)
                    });
                }
                if matches!(event, Event::Touched) {
                    self.act(|lua, state| tools::touched(lua, state, part, other));
                }
                // An earlier handler may have taken either part away.
                let gone = |id| self.state.borrow().tree.parent(id).is_none();
                if gone(part) || gone(other) {
                    continue;
                }
                schedule::reset_time_limit(&self.lua);
                self.report(fire(
                    &self.lua,
                    &self.state,
                    part,
                    event,
                    Arg::Instance(other),
                ));
            }
        }
        let fallen = self.physics.borrow().below(VOID);
        for id in fallen {
            schedule::reset_time_limit(&self.lua);
            self.report(destroy(&self.lua, &self.state, id));
        }
    }

    fn report(&self, result: Result<()>) {
        if let Err(e) = result {
            crate::problems::report(format!("script error: {e}"));
        }
    }

    /// Whether a script is waiting to continue or a part is moving.
    pub fn is_busy(&self) -> bool {
        let state = self.state.borrow();
        let every_frame =
            |(_, event): &(Id, Event)| matches!(event, Event::Stepped | Event::Heartbeat);
        let listening = state
            .handlers
            .iter()
            .any(|(k, list)| every_frame(k) && !list.is_empty());
        listening
            || !state.arrived.is_empty()
            || state.sounds.is_busy()
            || state.player.is_some()
            || !state.tree.walks.is_empty()
            || schedule::is_busy(&self.lua)
            || self.physics.borrow().is_active(&state.tree)
    }
}

#[derive(Clone)]
struct Instance {
    id: Id,
    state: Shared,
}

struct Signal {
    source: Id,
    event: Event,
    state: Shared,
}

struct Connection {
    source: Id,
    event: Event,
    key: u64,
    state: Shared,
}

fn handle(lua: &Lua, state: &Shared, id: Id) -> Result<AnyUserData> {
    let handles: Table = lua.named_registry_value(HANDLES)?;
    let slot = id.0 + 1;
    if let Some(existing) = handles.raw_get::<Option<AnyUserData>>(slot)? {
        return Ok(existing);
    }
    let created = lua.create_userdata(Instance {
        id,
        state: state.clone(),
    })?;
    handles.raw_set(slot, &created)?;
    Ok(created)
}

fn handles(lua: &Lua, state: &Shared, ids: Vec<Id>) -> Result<Vec<AnyUserData>> {
    ids.into_iter().map(|id| handle(lua, state, id)).collect()
}

pub(crate) fn fire(lua: &Lua, state: &Shared, source: Id, event: Event, arg: Arg) -> Result<()> {
    let slot = (source, event);
    let pending: Vec<(u64, Function)> = match state.borrow().handlers.get(&slot) {
        Some(list) => list.iter().map(|h| (h.key, h.callback.clone())).collect(),
        None => return Ok(()),
    };
    let arg = match arg {
        Arg::Instance(id) => handle(lua, state, id)?.into_lua_multi(lua)?,
        Arg::Value(value) => value.into_lua_multi(lua)?,
        Arg::Numbers(a, b) => (a, b).into_lua_multi(lua)?,
    };
    for (key, callback) in pending {
        // An earlier handler may have disconnected this one.
        if !is_connected(state, slot, key) {
            continue;
        }
        // One broken handler shouldn't stop the others or the script that
        // triggered the event.
        if let Err(e) = schedule::start(lua, callback, arg.clone()) {
            crate::problems::report(format!("error in {event:?} handler: {e}"));
            // Unless time is up, which has to stop everything.
            schedule::check_time(lua)?;
        }
    }
    Ok(())
}

fn is_connected(state: &Shared, slot: (Id, Event), key: u64) -> bool {
    let s = state.borrow();
    s.handlers
        .get(&slot)
        .is_some_and(|list| list.iter().any(|h| h.key == key))
}

/// Says, once per class, when a script makes something that has no effect.
fn note_unsupported(state: &Shared, id: Id) {
    let mut s = state.borrow_mut();
    let class = s.tree.class(id);
    if !Tree::knows(class) && s.noted.insert(class) {
        eprintln!("note: {class} is stored but has no effect yet");
    }
}

/// Queues scripts that have just come into the world.
fn note_arrivals(state: &Shared, id: Id) {
    let s = &mut *state.borrow_mut();
    let mut all = s.tree.descendants(id);
    all.insert(0, id);
    for id in all {
        let ready = s.tree.runs_scripts(id)
            && s.tree
                .script(id)
                .is_some_and(|c| !c.disabled && !c.source.is_empty());
        if ready && !s.started.contains(&id) && !s.arrived.contains(&id) {
            s.arrived.push(id);
        }
    }
}

pub(crate) fn set_health(lua: &Lua, state: &Shared, id: Id, wanted: f32) -> Result<()> {
    let (before, after) = {
        let tree = &mut state.borrow_mut().tree;
        let before = tree.health(id);
        // Nothing brings the dead back but a new character.
        if before <= 0.0 {
            return Ok(());
        }
        // NaN counts as no health.
        let after = wanted.max(0.0).min(tree.number(id, "MaxHealth"));
        tree.set_prop(id, "Health", Some(Prop::Value(Variant::Float32(after))));
        if before > 0.0 && after <= 0.0 {
            tree.walks.remove(&id);
            tree.restructure();
            if let Some(model) = tree.parent(id) {
                let parts = joints::parts_of(tree, model);
                joints::break_all(tree, &parts);
            }
        }
        (before, after)
    };
    if before != after {
        let arg = Arg::Value(Value::Number(after.into()));
        fire(lua, state, id, Event::HealthChanged, arg)?;
    }
    if before > 0.0 && after <= 0.0 {
        fire(lua, state, id, Event::Died, Arg::Value(Value::Nil))?;
    }
    Ok(())
}

/// Moves a model so its primary part, or else its middle, is at `target`.
fn move_model(tree: &mut Tree, model: Id, target: Vec3) {
    let ids = joints::parts_of(tree, model);
    let primary = match tree.prop(model, "PrimaryPart") {
        Some(Prop::Instance(id)) => tree.part(*id).map(|p| p.position),
        _ => None,
    };
    let places = || {
        ids.iter()
            .filter_map(|&id| tree.part(id))
            .map(|p| p.position)
    };
    let middle = places()
        .reduce(Vec3::min)
        .zip(places().reduce(Vec3::max))
        .map(|(low, high)| (low + high) / 2.0);
    let Some(from) = primary.or(middle) else {
        return;
    };
    for id in ids {
        if let Some(part) = tree.part_mut(id) {
            part.position += target - from;
        }
    }
    lift(tree, &joints::parts_of(tree, model));
}

/// Raises parts that were put inside something solid until they're on top
/// of it, which scripts count on when they bring things into the world.
fn lift(tree: &mut Tree, ids: &[Id]) {
    const SLACK: f32 = 0.1;
    /// Further than this would put it on a roof, so it's left where it is.
    const MOST: f32 = 10.0;
    let world = tree.workspace();
    let moving: HashSet<Id> = ids.iter().copied().collect();
    let Some(&first) = ids.first() else { return };
    let alive = |id| {
        tree.parent(id)
            .is_some_and(|m| tree.child_of_class(m, "Humanoid").is_some())
    };
    if !tree.is_descendant_of(first, world) || (ids.len() == 1 && alive(first)) {
        return;
    }
    let bounds = |p: &Part| (p.position - extents(p), p.position + extents(p));
    let mine: Vec<(Vec3, Vec3)> = ids
        .iter()
        .filter_map(|&id| tree.part(id))
        .map(bounds)
        .collect();
    // Anything off to the side can't get in the way.
    let low = mine.iter().map(|b| b.0).fold(Vec3::INFINITY, Vec3::min);
    let high = mine.iter().map(|b| b.1).fold(Vec3::NEG_INFINITY, Vec3::max);
    let others: Vec<(Vec3, Vec3)> = tree
        .workspace_parts()
        .iter()
        .filter(|(id, p)| p.can_collide && !moving.contains(id) && !alive(*id))
        // Pieces of one model are often meant to overlap.
        .filter(|(id, _)| tree.parent(*id) == Some(world) || tree.parent(*id) != tree.parent(first))
        .map(|(_, p)| bounds(p))
        .filter(|b| b.0.x < high.x && b.1.x > low.x && b.0.z < high.z && b.1.z > low.z)
        .collect();
    let mut up = 0.0_f32;
    for _ in 0..50 {
        let mut more = 0.0_f32;
        for (low, high) in &mine {
            let (low, high) = (*low + Vec3::Y * up, *high + Vec3::Y * up);
            for (other_low, other_high) in &others {
                let shared = high.min(*other_high) - low.max(*other_low);
                if shared.min_element() > SLACK {
                    more = more.max(other_high.y - low.y);
                }
            }
        }
        if more == 0.0 {
            break;
        }
        up += more;
    }
    if up > 0.0 && up <= MOST {
        for &id in ids {
            if let Some(part) = tree.part_mut(id) {
                part.position.y += up;
            }
        }
    }
}

/// A picture's name as words, or nothing if it doesn't say what it shows.
fn caption_words(name: &str) -> String {
    const PLAIN: [&str; 5] = ["decal", "face", "texture", "image", "picture"];
    let plain = name.to_lowercase();
    if PLAIN.iter().any(|p| plain.starts_with(p)) {
        return String::new();
    }
    let mut out = String::new();
    for letter in name.trim().chars() {
        if letter.is_uppercase() && out.ends_with(char::is_lowercase) {
            out.push(' ');
        }
        out.push(letter);
    }
    out
}

pub(crate) fn set_parent(lua: &Lua, state: &Shared, id: Id, parent: Option<Id>) -> Result<()> {
    let moved = state
        .borrow_mut()
        .tree
        .set_parent(id, parent)
        .map_err(Error::external)?;
    let Some(old) = moved else { return Ok(()) };
    if parent.is_some() {
        note_arrivals(state, id);
    }
    if let Some(old) = old {
        fire(lua, state, old, Event::ChildRemoved, Arg::Instance(id))?;
    }
    // A ChildRemoved handler may have moved it somewhere else already.
    let current = state.borrow().tree.parent(id);
    if let Some(new) = parent.filter(|_| current == parent) {
        fire(lua, state, new, Event::ChildAdded, Arg::Instance(id))?;
    }
    if state.borrow().tree.parent(id) == parent {
        tools::moved(lua, state, id, old, parent)?;
    }
    Ok(())
}

pub(crate) fn destroy(lua: &Lua, state: &Shared, id: Id) -> Result<()> {
    {
        let mut s = state.borrow_mut();
        if s.tree.is_locked(id) {
            // Destroying twice is harmless; destroying game or workspace isn't.
            if s.tree.parent(id).is_none() && id != s.tree.root() {
                return Ok(());
            }
            return Err(Error::runtime(format!(
                "{} cannot be destroyed",
                s.tree.name(id)
            )));
        }
        s.tree.set_parent(id, None).map_err(Error::external)?
    }
    .flatten()
    .map_or(Ok(()), |old| {
        fire(lua, state, old, Event::ChildRemoved, Arg::Instance(id))
    })?;

    // A handler may have re-parented it, so detach again quietly, then lock.
    let mut s = state.borrow_mut();
    if !s.tree.is_locked(id) {
        s.tree.set_parent(id, None).map_err(Error::external)?;
    }
    let mut doomed = s.tree.descendants(id);
    doomed.push(id);
    for &d in &doomed {
        if !s.tree.is_locked(d) {
            s.tree.set_parent(d, None).map_err(Error::external)?;
            s.tree.lock_parent(d);
        }
    }
    if !s.handlers.is_empty() {
        let doomed: HashSet<Id> = doomed.into_iter().collect();
        s.handlers.retain(|(source, _), _| !doomed.contains(source));
    }
    Ok(())
}

impl UserData for Instance {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("Name", |_, this| {
            Ok(this.state.borrow().tree.name(this.id).to_owned())
        });
        for name in ["ClassName", "className"] {
            fields
                .add_field_method_get(name, |_, this| Ok(this.state.borrow().tree.class(this.id)));
        }
        fields.add_field_method_get("Parent", |lua, this| {
            let parent = this.state.borrow().tree.parent(this.id);
            parent.map(|p| handle(lua, &this.state, p)).transpose()
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        // Most methods have older spellings that old scripts still use.
        for name in ["GetChildren", "getChildren", "children"] {
            methods.add_method(name, |lua, this, ()| {
                let ids = this.state.borrow().tree.children(this.id).to_vec();
                handles(lua, &this.state, ids)
            });
        }
        for name in ["GetService", "getService", "service"] {
            methods.add_method(name, |lua, this, class: String| {
                let found = {
                    let tree = &mut this.state.borrow_mut().tree;
                    if this.id != tree.root() {
                        None
                    } else if reflect::is_service(&class) {
                        Some(tree.service(&class))
                    } else {
                        tree.find_service(&class)
                    }
                };
                match found {
                    Some(id) => handle(lua, &this.state, id),
                    None => Err(Error::runtime(format!(
                        "there is no service called {class}"
                    ))),
                }
            });
        }
        // Pictures aren't available, so there's nothing to fetch early.
        methods.add_method("Preload", |_, _, _: String| Ok(()));
        for name in ["GetMass", "getMass"] {
            methods.add_method(name, move |_, this, ()| {
                let tree = &this.state.borrow().tree;
                let part = tree.part(this.id);
                part.map(|p| p.size.element_product()).ok_or_else(|| {
                    Error::runtime(format!(
                        "{name} is not a valid member of {}",
                        tree.class(this.id)
                    ))
                })
            });
        }
        for name in ["MakeJoints", "makeJoints"] {
            methods.add_method(name, |_, this, ()| {
                let tree = &mut this.state.borrow_mut().tree;
                let parts = joints::parts_of(tree, this.id);
                joints::make(tree, &parts);
                // A character's joints belong to the model around its parts.
                for model in [Some(this.id), tree.parent(this.id)].into_iter().flatten() {
                    if tree.child_of_class(model, "Humanoid").is_some() {
                        joints::complete_character(tree, model);
                    }
                }
                Ok(())
            });
        }
        for name in ["BreakJoints", "breakJoints"] {
            methods.add_method(name, |lua, this, ()| {
                let humanoid = {
                    let tree = &mut this.state.borrow_mut().tree;
                    let parts = joints::parts_of(tree, this.id);
                    joints::break_all(tree, &parts);
                    tree.child_of_class(this.id, "Humanoid")
                };
                // A character can't live in pieces.
                match humanoid {
                    Some(id) => set_health(lua, &this.state, id, 0.0),
                    None => Ok(()),
                }
            });
        }
        for name in ["MoveTo", "moveTo"] {
            methods.add_method(name, |_, this, (to, _): (Vector3, Option<AnyUserData>)| {
                let target = finite("position", to.0)?;
                let tree = &mut this.state.borrow_mut().tree;
                if tree.class(this.id) == "Humanoid" {
                    tree.walks.insert(
                        this.id,
                        Walk {
                            target,
                            time_left: WALK_TIME,
                        },
                    );
                } else if tree.is_a(this.id, "Model") {
                    move_model(tree, this.id, target);
                } else {
                    return Err(Error::runtime("only models and humanoids have MoveTo"));
                }
                Ok(())
            });
        }
        for name in ["TakeDamage", "takeDamage"] {
            methods.add_method(name, |lua, this, amount: f32| {
                expect_class(this, name, "Humanoid")?;
                let now = this.state.borrow().tree.health(this.id);
                // Protects new arrivals.
                let shielded = {
                    let tree = &this.state.borrow().tree;
                    let model = tree.parent(this.id);
                    model.is_some_and(|m| tree.child_of_class(m, "ForceField").is_some())
                };
                if shielded {
                    return Ok(());
                }
                set_health(lua, &this.state, this.id, now - amount)
            });
        }
        for name in [
            "GetPlayerFromCharacter",
            "getPlayerFromCharacter",
            "playerFromCharacter",
        ] {
            methods.add_method(name, |lua, this, model: Option<AnyUserData>| {
                expect_class(this, name, "Players")?;
                let Some(model) = model else { return Ok(None) };
                let model = model.borrow::<Instance>()?.id;
                let found = {
                    let tree = &this.state.borrow().tree;
                    let mut players = tree.children(this.id).iter().copied();
                    players.find(|&p| player::character(tree, p) == Some(model))
                };
                found.map(|id| handle(lua, &this.state, id)).transpose()
            });
        }
        for name in ["GetMouse", "getMouse"] {
            methods.add_method(name, |lua, this, ()| {
                expect_class(this, name, "Player")?;
                let mouse = tools::mouse(&this.state);
                mouse.map(|id| handle(lua, &this.state, id)).transpose()
            });
        }
        for name in ["LoadCharacter", "loadCharacter"] {
            methods.add_method(name, |lua, this, ()| {
                expect_class(this, name, "Player")?;
                player::load_character(lua, &this.state)
            });
        }
        for name in ["Play", "play", "Stop", "stop", "Pause", "pause"] {
            methods.add_method(name, move |_, this, ()| {
                expect_class(this, name, "Sound")?;
                let s = &mut *this.state.borrow_mut();
                match name {
                    "Play" | "play" => s.sounds.play(&s.tree, this.id),
                    "Stop" | "stop" => s.sounds.stop(this.id),
                    _ => s.sounds.pause(this.id),
                }
                Ok(())
            });
        }
        for name in ["AddItem", "addItem"] {
            methods.add_method(
                name,
                |lua, this, (item, life): (AnyUserData, Option<f64>)| {
                    expect_class(this, name, "Debris")?;
                    let remove = lua.create_function(move |lua, _: Value| {
                        let item = item.borrow::<Instance>()?.clone();
                        destroy(lua, &item.state, item.id)
                    })?;
                    lua.globals()
                        .get::<Function>("delay")?
                        .call::<()>((life.unwrap_or(10.0), remove))
                },
            );
        }
        for name in ["GetPlayers", "getPlayers"] {
            methods.add_method(name, |lua, this, ()| {
                expect_class(this, name, "Players")?;
                let ids = {
                    let tree = &this.state.borrow().tree;
                    let children = tree.children(this.id).iter().copied();
                    children.filter(|&c| tree.is_a(c, "Player")).collect()
                };
                handles(lua, &this.state, ids)
            });
        }
        // There's nowhere to keep badges, so nobody gets or has any.
        for name in ["AwardBadge", "awardBadge", "UserHasBadge", "userHasBadge"] {
            methods.add_method(name, |_, this, _: (Value, Value)| {
                expect_class(this, name, "BadgeService")?;
                Ok(false)
            });
        }
        for name in ["GetMinutesAfterMidnight", "getMinutesAfterMidnight"] {
            methods.add_method(name, |_, this, ()| {
                expect_class(this, name, "Lighting")?;
                Ok(this.state.borrow().tree.minutes)
            });
        }
        for name in ["SetMinutesAfterMidnight", "setMinutesAfterMidnight"] {
            methods.add_method(name, |_, this, minutes: f64| {
                expect_class(this, name, "Lighting")?;
                set_minutes(this, minutes)
            });
        }
        for name in ["Clone", "clone"] {
            methods.add_method(name, |lua, this, ()| {
                let copy = {
                    let tree = &mut this.state.borrow_mut().tree;
                    if this.id == tree.root() || tree.parent(this.id) == Some(tree.root()) {
                        return Err(Error::runtime("game and its services can't be cloned"));
                    }
                    tree.duplicate(this.id)
                };
                handle(lua, &this.state, copy)
            });
        }
        // Unlike Destroy, this leaves the instance usable.
        for name in ["Remove", "remove"] {
            methods.add_method(name, |lua, this, ()| {
                set_parent(lua, &this.state, this.id, None)
            });
        }
        for name in ["FindFirstChild", "findFirstChild"] {
            methods.add_method(
                name,
                |lua, this, (name, recursive): (String, Option<bool>)| {
                    let found = {
                        let tree = &this.state.borrow().tree;
                        if recursive.unwrap_or(false) {
                            let mut all = tree.descendants(this.id).into_iter();
                            all.find(|&d| tree.name(d) == name)
                        } else {
                            tree.find_child(this.id, &name)
                        }
                    };
                    found.map(|id| handle(lua, &this.state, id)).transpose()
                },
            );
        }
        for name in ["IsA", "isA"] {
            methods.add_method(name, |_, this, class: String| {
                Ok(this.state.borrow().tree.is_a(this.id, &class))
            });
        }
        methods.add_method("IsDescendantOf", |_, this, other: AnyUserData| {
            let other = other.borrow::<Instance>()?.id;
            Ok(this.state.borrow().tree.is_descendant_of(this.id, other))
        });
        methods.add_method("GetFullName", |_, this, ()| {
            Ok(this.state.borrow().tree.full_name(this.id))
        });
        for name in ["Destroy", "destroy"] {
            methods.add_method(name, |lua, this, ()| destroy(lua, &this.state, this.id));
        }

        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(this.state.borrow().tree.name(this.id).to_owned())
        });
        // Reached only when no field or method above matched: try part
        // properties, then child names.
        methods.add_meta_method(MetaMethod::Index, |lua, this, key: String| {
            let (part, child) = {
                let tree = &this.state.borrow().tree;
                (tree.part(this.id).copied(), tree.find_child(this.id, &key))
            };
            if let Some(part) = part {
                match key.as_str() {
                    "Position" => return Vector3(part.position).into_lua(lua),
                    "Size" => return Vector3(part.size).into_lua(lua),
                    "Color" => return Color3(part.color).into_lua(lua),
                    "BrickColor" => return part.brick_color.into_lua(lua),
                    "CFrame" => {
                        return CFrame::from_parts(part.position, part.rotation).into_lua(lua);
                    }
                    "Rotation" => {
                        let angles = cframe::angles_xyz(&Mat3::from_quat(part.rotation));
                        return Vector3(angles.map(f32::to_degrees)).into_lua(lua);
                    }
                    "Transparency" => return part.transparency.into_lua(lua),
                    "Velocity" => return Vector3(part.velocity).into_lua(lua),
                    "Anchored" => return part.anchored.into_lua(lua),
                    "CanCollide" => return part.can_collide.into_lua(lua),
                    _ => {}
                }
            }
            if key == "IsPlaying" || key == "isPlaying" || key == "IsPaused" {
                let s = this.state.borrow();
                if s.tree.class(this.id) == "Sound" {
                    let playing = s.sounds.is_playing(this.id);
                    return (playing != (key == "IsPaused")).into_lua(lua);
                }
            }
            if key == "AbsoluteSize" || key == "AbsolutePosition" {
                let s = this.state.borrow();
                if s.tree.is_a(this.id, "GuiBase2d") {
                    let (at, size) = gui::placed(&s.tree, this.id, s.screen);
                    let found = if key == "AbsoluteSize" { size } else { at };
                    return Vector2(found).into_lua(lua);
                }
            }
            let class = this.state.borrow().tree.class(this.id);
            if let Some(event) = find_event(this, &key) {
                let (source, state) = (this.id, this.state.clone());
                return Signal {
                    source,
                    event,
                    state,
                }
                .into_lua(lua);
            }
            // Nothing is saved between games, so there's nothing to wait for.
            if class == "Player" && key == "DataReady" {
                return true.into_lua(lua);
            }
            if class == "Humanoid" && key == "Health" {
                return this.state.borrow().tree.health(this.id).into_lua(lua);
            }
            if key == "Disabled"
                && let Some(script) = this.state.borrow().tree.script(this.id)
            {
                return script.disabled.into_lua(lua);
            }
            if class == "Lighting" {
                let minutes = this.state.borrow().tree.minutes;
                match key.as_str() {
                    "ClockTime" => return (minutes / 60.0).into_lua(lua),
                    "TimeOfDay" => {
                        let s = (minutes * 60.0).round() as u32 % (24 * 3600);
                        let time = format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60);
                        return time.into_lua(lua);
                    }
                    _ => {}
                }
            }
            if let Some(property) = reflect::property(class, &key) {
                let stored = this
                    .state
                    .borrow()
                    .tree
                    .prop(this.id, property.name)
                    .cloned();
                return match stored {
                    Some(Prop::Value(value)) => reflect::to_lua(lua, property, &value),
                    Some(Prop::Instance(id)) => handle(lua, &this.state, id)?.into_lua(lua),
                    // A child wins over a property nobody has set.
                    None => match child {
                        Some(id) => handle(lua, &this.state, id)?.into_lua(lua),
                        None => reflect::default(lua, class, property),
                    },
                };
            }
            match child {
                Some(id) => handle(lua, &this.state, id)?.into_lua(lua),
                None => Err(no_member(this, &key)),
            }
        });
        methods.add_meta_method(
            MetaMethod::NewIndex,
            |lua, this, (key, value): (String, Value)| {
                set_property(lua, this, &key, value)?;
                changed(lua, this, &key)
            },
        );
    }
}

fn set_property(lua: &Lua, this: &Instance, key: &str, value: Value) -> Result<()> {
    if matches!(key, "ClassName" | "className") || find_event(this, key).is_some() {
        return Err(Error::runtime(format!("{key} is read-only")));
    }
    let mut state = this.state.borrow_mut();
    if let Some(part) = state.tree.part_mut(this.id) {
        match key {
            "Position" => {
                part.position = finite(key, Vector3::from_lua(value, lua)?.0)?;
                if !part.anchored && part.can_collide {
                    lift(&mut state.tree, &[this.id]);
                }
                return Ok(());
            }
            "Size" => {
                let size = finite(key, Vector3::from_lua(value, lua)?.0)?;
                part.size = size.max(Vec3::splat(MIN_SIZE));
                return Ok(());
            }
            "Velocity" => {
                part.velocity = finite(key, Vector3::from_lua(value, lua)?.0)?;
                return Ok(());
            }
            "Anchored" => {
                part.anchored = boolean(key, &value)?;
                return Ok(());
            }
            "CanCollide" => {
                part.can_collide = boolean(key, &value)?;
                return Ok(());
            }
            "Touched" | "TouchEnded" => {
                return Err(Error::runtime(format!("{key} is read-only")));
            }
            "Color" => {
                let color = finite(key, Color3::from_lua(value, lua)?.0)?;
                part.set_color(color);
                return Ok(());
            }
            "BrickColor" => {
                part.set_brick_color(BrickColor::from_lua(value, lua)?);
                return Ok(());
            }
            "CFrame" => {
                let cframe = CFrame::from_lua(value, lua)?;
                let position = finite(key, cframe.position)?;
                part.rotation = cframe.quat().ok_or_else(|| {
                    Error::runtime("that CFrame doesn't contain a valid rotation")
                })?;
                part.position = position;
                return Ok(());
            }
            "Transparency" => {
                part.set_transparency(f32::from_lua(value, lua)?);
                return Ok(());
            }
            "Rotation" => {
                let degrees = finite(key, Vector3::from_lua(value, lua)?.0)?;
                let radians = degrees.map(f32::to_radians);
                part.rotation = Quat::from_mat3(&cframe::rotation_xyz(radians));
                return Ok(());
            }
            _ => {}
        }
    }
    drop(state);
    let class = this.state.borrow().tree.class(this.id);
    match (class, key) {
        // These aren't field setters, because mlua doesn't let one of those
        // run again from inside a handler it set off.
        (_, "Name") => {
            let name = String::from_lua(value, lua)?;
            this.state.borrow_mut().tree.set_name(this.id, name);
            return Ok(());
        }
        (_, "Parent" | "parent") => {
            let parent = Option::<AnyUserData>::from_lua(value, lua)?;
            let parent = parent
                .map(|p| Ok::<_, Error>(p.borrow::<Instance>()?.id))
                .transpose()?;
            return set_parent(lua, &this.state, this.id, parent);
        }
        ("Humanoid", "Health") => {
            return set_health(lua, &this.state, this.id, f32::from_lua(value, lua)?);
        }
        ("Script" | "LocalScript", "Disabled") => {
            let disabled = boolean(key, &value)?;
            if let Some(script) = this.state.borrow_mut().tree.script_mut(this.id) {
                script.disabled = disabled;
            }
            note_arrivals(&this.state, this.id);
            return Ok(());
        }
        ("Lighting", "ClockTime") => return set_minutes(this, f64::from_lua(value, lua)? * 60.0),
        ("Lighting", "TimeOfDay") => {
            let minutes = place::parse_time(&String::from_lua(value, lua)?);
            let minutes =
                minutes.ok_or_else(|| Error::runtime("TimeOfDay must look like 14:00:00"))?;
            return set_minutes(this, minutes);
        }
        _ => {}
    }
    let property = reflect::property(class, key).ok_or_else(|| no_member(this, key))?;
    if reflect::is_read_only(property) {
        return Err(Error::runtime(format!("{key} is read-only")));
    }
    let stored = match &value {
        Value::Nil => None,
        Value::UserData(data) if data.is::<Instance>() => {
            if property.data_type.ty() != VariantType::Ref {
                return Err(Error::runtime(format!("{key} can't be set to an instance")));
            }
            Some(Prop::Instance(data.borrow::<Instance>()?.id))
        }
        _ => Some(Prop::Value(reflect::from_lua(lua, property, value)?)),
    };
    // There's no on-screen text yet, so show messages in the terminal.
    if let ("Message" | "Hint", "Text", Some(Prop::Value(Variant::String(text)))) =
        (class, key, &stored)
    {
        println!("[{class}] {text}");
    }
    this.state
        .borrow_mut()
        .tree
        .set_prop(this.id, property.name, stored);
    Ok(())
}

/// Fires `Changed`: with the new value for value objects such as `IntValue`,
/// and with the property's name for everything else.
fn changed(lua: &Lua, this: &Instance, key: &str) -> Result<()> {
    if !this
        .state
        .borrow()
        .handlers
        .contains_key(&(this.id, Event::Changed))
    {
        return Ok(());
    }
    let is_value = this.state.borrow().tree.is_a(this.id, "ValueBase");
    let arg = if is_value && key == "Value" {
        handle(lua, &this.state, this.id)?.get("Value")?
    } else {
        key.into_lua(lua)?
    };
    fire(lua, &this.state, this.id, Event::Changed, Arg::Value(arg))
}

fn find_event(this: &Instance, name: &str) -> Option<Event> {
    let (class, _, event) = EVENTS.iter().find(|(_, n, _)| *n == name)?;
    this.state
        .borrow()
        .tree
        .is_a(this.id, class)
        .then_some(*event)
}

/// What the world's camera sees.
fn view(tree: &Tree) -> Option<Camera> {
    let camera = tree.child_of_class(tree.workspace(), "Camera")?;
    match tree.prop(camera, "CFrame")? {
        Prop::Value(Variant::CFrame(c)) => Camera::from_cframe(&(*c).into()),
        _ => None,
    }
}

fn expect_class(this: &Instance, method: &str, class: &str) -> Result<()> {
    if this.state.borrow().tree.class(this.id) == class {
        Ok(())
    } else {
        Err(no_member(this, method))
    }
}

fn set_minutes(this: &Instance, minutes: f64) -> Result<()> {
    if !minutes.is_finite() {
        return Err(Error::runtime("the time must be a finite number"));
    }
    this.state.borrow_mut().tree.minutes = minutes.rem_euclid(24.0 * 60.0);
    Ok(())
}

fn boolean(key: &str, value: &Value) -> Result<bool> {
    value
        .as_boolean()
        .ok_or_else(|| Error::runtime(format!("{key} must be true or false")))
}

/// Rejects NaN and infinity, which would break drawing and later physics.
fn finite(key: &str, value: Vec3) -> Result<Vec3> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(Error::runtime(format!(
            "{key} must be a finite number on every axis"
        )))
    }
}

fn no_member(this: &Instance, key: &str) -> Error {
    let class = this.state.borrow().tree.class(this.id);
    Error::runtime(format!("{key} is not a valid member of {class}"))
}

impl UserData for Signal {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        for name in ["wait", "Wait"] {
            fields.add_field_method_get(name, |lua, _| {
                lua.named_registry_value::<Function>(schedule::WAIT_FOR)
            });
        }
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        // Older scripts use the lowercase spelling.
        for name in ["connect", "Connect"] {
            methods.add_method(name, |_, this, callback: Option<Function>| {
                let mut s = this.state.borrow_mut();
                let key = s.next_key;
                s.next_key += 1;
                let slot = (this.source, this.event);
                match callback {
                    Some(callback) => {
                        let list = s.handlers.entry(slot).or_default();
                        list.push(Handler { key, callback });
                    }
                    // Old scripts misspell or forget functions, and count
                    // on the rest of the script still running.
                    None => {
                        let name = match this.event {
                            Event::Never(name) => name.to_string(),
                            event => format!("{event:?}"),
                        };
                        eprintln!("warning: {name} was connected to nil");
                    }
                }
                Ok(Connection {
                    source: this.source,
                    event: this.event,
                    key,
                    state: this.state.clone(),
                })
            });
        }
    }
}

impl UserData for Connection {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        for name in ["connected", "Connected"] {
            fields.add_field_method_get(name, |_, this| {
                Ok(is_connected(
                    &this.state,
                    (this.source, this.event),
                    this.key,
                ))
            });
        }
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        for name in ["disconnect", "Disconnect"] {
            methods.add_method(name, |_, this, ()| {
                let mut s = this.state.borrow_mut();
                if let Some(list) = s.handlers.get_mut(&(this.source, this.event)) {
                    list.retain(|h| h.key != this.key);
                }
                Ok(())
            });
        }
    }
}
